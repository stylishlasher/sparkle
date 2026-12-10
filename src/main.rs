use crate::config::luau::{load_config, default_config_luau, execute_autostart};
use crate::state::SparkleState;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::calloop::{EventLoop, timer::{Timer, TimeoutAction}};
use smithay::utils::{Rectangle, Transform};
use smithay::desktop::space::render_output;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{error, info, Level};
use tracing_subscriber::FmtSubscriber;

mod config;
mod grabs;
mod handlers;
mod ipc;
mod layout;
mod protocols;
mod state;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize logging
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::INFO)
        .finish();
    tracing::subscriber::set_global_default(subscriber)?;

    info!("Starting Sparkle Wayland Compositor");

    // Load or create config
    let config = load_config().unwrap_or_else(|e| {
        error!("Failed to load config: {}, using defaults", e);
        create_default_config();
        crate::config::luau::Config::default()
    });

    info!("Config loaded: layout_mode={:?}", config.layout_mode);

    // Determine backend: winit if running in a Wayland/X11 session, otherwise udev/drm
    let use_winit = env::var("WAYLAND_DISPLAY").is_ok() || env::var("DISPLAY").is_ok();

    if use_winit {
        info!("Using winit backend (nested mode)");
        run_winit_backend(config)?;
    } else {
        info!("Using udev/drm backend (TTY mode) - not yet implemented");
        Err("TTY mode not yet implemented")?;
    }

    Ok(())
}

fn create_default_config() {
    let config_dir = get_config_dir();
    if let Err(e) = fs::create_dir_all(&config_dir) {
        error!("Failed to create config directory: {}", e);
        return;
    }

    let config_path = config_dir.join("config.luau");
    if let Err(e) = fs::write(&config_path, default_config_luau()) {
        error!("Failed to write default config: {}", e);
    } else {
        info!("Created default config at: {:?}", config_path);
    }
}

fn get_config_dir() -> PathBuf {
    if let Ok(config_dir) = env::var("XDG_CONFIG_HOME") {
        PathBuf::from(config_dir).join("sparkle")
    } else if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".config").join("sparkle")
    } else {
        PathBuf::from("/etc/sparkle")
    }
}

fn run_winit_backend(config: crate::config::luau::Config) -> Result<(), Box<dyn std::error::Error>> {
    // Create calloop event loop
    let mut event_loop: EventLoop<SparkleState> = EventLoop::try_new()?;

    // Create wayland display
    let display: smithay::reexports::wayland_server::Display<SparkleState> = 
        smithay::reexports::wayland_server::Display::new()?;

    // Initialize winit backend first to get renderer
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;

    // Create compositor state
    let mut state = SparkleState::new(config.clone(), &mut event_loop, display)?;

    // Execute autostart commands
    execute_autostart(&config);

    // Set WAYLAND_DISPLAY to our socket name, so child processes connect to Sparkle
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };

    // Create output
    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };

    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Smithay".into(),
            model: "Winit".into(),
            serial_number: "Unknown".into(),
        },
    );
    let _global = output.create_global::<SparkleState>(&state.display_handle);
    output.change_current_state(Some(mode), Some(Transform::Flipped180), None, Some((0, 0).into()));
    output.set_preferred(mode);

    state.space.map_output(&output, (0, 0));
    state.outputs.insert("winit-1".to_string(), output.clone());

    // Initialize damage tracker from output
    let mut damage_tracker = smithay::backend::renderer::damage::OutputDamageTracker::from_output(&output);
    state.damage_tracker = damage_tracker;

    // Spawn a test client
    spawn_client();

    // Initial layout arrangement
    state.arrange_current_workspace();
    state.apply_layout_to_windows();

    // Track known window IDs to detect new windows
    let mut known_window_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Insert winit event source
    event_loop.handle().insert_source(winit, move |event, _, state| {
        match event {
            WinitEvent::Resized { size, .. } => {
                output.change_current_state(
                    Some(Mode {
                        size,
                        refresh: 60_000,
                    }),
                    None,
                    None,
                    None,
                );
                state.arrange_current_workspace();
                state.apply_layout_to_windows();
            }
            WinitEvent::Input(event) => state.process_input_event(event),
            WinitEvent::Redraw => {
                let size = backend.window_size();
                let damage = Rectangle::from_size(size);

                // Tick animation
                state.tick_animation();

                // Register new toplevels for foreign toplevel list
                let windows: Vec<_> = state.space.elements().cloned().collect();
                for window in windows {
                    let window_id = state.get_window_id(&window);
                    if !known_window_ids.contains(&window_id) {
                        known_window_ids.insert(window_id.clone());
                        state.register_toplevel(&window);
                    }
                }

                {
                    let (renderer, mut framebuffer) = backend.bind().unwrap();
                    render_output::<
                        _,
                        WaylandSurfaceRenderElement<GlesRenderer>,
                        _,
                        _,
                    >(
                        &output,
                        renderer,
                        &mut framebuffer,
                        1.0,
                        0,
                        [&state.space],
                        &[],
                        &mut state.damage_tracker,
                        [0.1, 0.1, 0.1, 1.0],
                    )
                    .unwrap();
                }
                backend.submit(Some(&[damage])).unwrap();

                state.space.elements().for_each(|window| {
                    window.send_frame(
                        &output,
                        state.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    )
                });

                state.space.refresh();
                state.popups.cleanup();
                let _ = state.display_handle.flush_clients();

                // Ask for redraw to schedule new frame.
                backend.window().request_redraw();
            }
            WinitEvent::CloseRequested => {
                state.loop_signal.stop();
            }
            _ => (),
        };
    })?;

    // Add a timer for animation tick (60fps)
    event_loop.handle().insert_source(
        Timer::from_duration(Duration::from_millis(16)),
        move |_, _, state| {
            state.tick_animation();
            TimeoutAction::ToDuration(Duration::from_millis(16))
        },
    )?;

    info!("Entering main event loop");
    event_loop.run(None, &mut state, move |_| {})?;

    Ok(())
}

fn spawn_client() {
    let mut args = std::env::args().skip(1);
    let flag = args.next();
    let arg = args.next();

    match (flag.as_deref(), arg) {
        (Some("-c") | Some("--command"), Some(command)) => {
            std::process::Command::new(command).spawn().ok();
        }
        _ => {
            std::process::Command::new("weston-terminal").spawn().ok();
        }
    }
}