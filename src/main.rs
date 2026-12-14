use crate::config::luau::{load_config, default_config_luau, execute_autostart};
use crate::ipc::{send_command, get_socket_path, IpcRequest};
use crate::state::SparkleState;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::calloop::{EventLoop, timer::{Timer, TimeoutAction}};
use smithay::utils::{Physical, Rectangle, Size, Transform};
use smithay::desktop::space::render_output;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{error, info, Level};
use tracing_subscriber::FmtSubscriber;

#[cfg(feature = "udev")]
use crate::backends::udev::run_udev_backend;

#[cfg(feature = "udev")]
mod backends;
mod config;
mod cursor;
mod grabs;
mod handlers;
mod ipc;
mod layout;
mod protocols;
mod state;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Check for CLI msg subcommand
    let args: Vec<String> = env::args().collect();
    if args.len() >= 2 && args[1] == "msg" {
        return handle_msg_command(&args[2..]);
    }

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

    // Create event loop and leak it to get 'static lifetime
    let mut event_loop: EventLoop<SparkleState> = EventLoop::try_new()?;
    let event_loop = Box::leak(Box::new(event_loop));

    info!("Config loaded: layout_mode={:?}", config.layout_mode);

    // Determine backend from command line argument or auto-detect
    let (exit_after, args) = extract_exit_after(env::args().collect())?;
    let backend = args.get(1).map(|s| s.as_str());

    match backend {
        Some("--winit") => {
            info!("Using winit backend (nested mode)");
            run_winit_backend(config, event_loop, exit_after)?;
        }
        #[cfg(feature = "udev")]
        Some("--tty") | Some("--udev") => {
            info!("Using udev/drm backend (TTY mode)");
            run_udev_backend(config, event_loop, exit_after)?;
        }
        #[cfg(not(feature = "udev"))]
        Some("--tty") | Some("--udev") => {
            error!("udev backend not compiled. Enable with --features udev");
            Err("udev backend not available")?;
        }
        None => {
            // Auto-detect: if we're in a TTY without existing display, use udev
            let is_tty = env::var("WAYLAND_DISPLAY").is_err() 
                && env::var("DISPLAY").is_err() 
                && env::var("XDG_VTNR").is_ok();
            
            #[cfg(feature = "udev")]
            {
                if is_tty {
                    info!("Auto-detected TTY, using udev/drm backend");
                    run_udev_backend(config, event_loop, exit_after)?;
                } else {
                    info!("Auto-detected existing display, using winit backend");
                    run_winit_backend(config, event_loop, exit_after)?;
                }
            }
            #[cfg(not(feature = "udev"))]
            {
                if is_tty {
                    error!("Auto-detected TTY but udev backend not compiled. Enable with --features udev");
                    Err("udev backend not available")?;
                } else {
                    info!("Auto-detected existing display, using winit backend");
                    run_winit_backend(config, event_loop, exit_after)?;
                }
            }
        }
        Some(other) => {
            error!("Unknown backend: {}", other);
            print_usage();
            Err("Invalid backend")?;
        }
    }

    Ok(())
}

fn print_usage() {
    eprintln!("Usage: sparkle [--winit|--tty|--udev] [--exit-after <seconds>]");
    eprintln!("  --winit    Run nested in existing Wayland/X11 session");
    eprintln!("  --tty      Run on bare metal TTY (udev/drm/libseat)");
    eprintln!("  --udev     Same as --tty");
    eprintln!("  (no args)  Auto-detect backend");
    eprintln!("  --exit-after <seconds>  Stop the compositor after a timeout (testing)");
    eprintln!();
    eprintln!("CLI commands:");
    eprintln!("  sparkle msg <command>  Send IPC command to running compositor");
}

/// Extract `--exit-after <seconds>` from the process arguments.
///
/// Returns the parsed timeout and the remaining arguments with the flag and
/// its value removed, so backend detection is unaffected by placement.
fn extract_exit_after(
    input: Vec<String>,
) -> Result<(Option<u64>, Vec<String>), Box<dyn std::error::Error>> {
    let mut args = input;
    let mut exit_after = None;
    let mut index = 0;

    while index < args.len() {
        if args[index] == "--exit-after" {
            let Some(value) = args.get(index + 1) else {
                return Err("--exit-after requires a positive number of seconds".into());
            };
            let seconds = value.parse::<u64>().map_err(|err| {
                format!("invalid --exit-after value {:?}: {}", value, err)
            })?;

            exit_after = Some(seconds);
            args.drain(index..=index + 1);
            continue;
        }

        index += 1;
    }

    Ok((exit_after, args))
}

pub(crate) fn schedule_exit_timeout(
    event_loop: &EventLoop<SparkleState>,
    exit_after: Option<u64>,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(seconds) = exit_after {
        info!("Compositor will exit after {} seconds", seconds);

        event_loop
            .handle()
            .insert_source(Timer::from_duration(Duration::from_secs(seconds)), move |_, _, state| {
                state.request_exit();
                TimeoutAction::Drop
            })?;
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

/// Smithay's winit backend can report a zero-sized window before the first
/// `WinitEvent::Resized` event. Rendering with a zero-sized surface is not
/// valid, so we fall back to a sane default for the initial output mode.
fn window_size_with_fallback(size: Size<i32, Physical>) -> Size<i32, Physical> {
    if size.w > 0 && size.h > 0 {
        size
    } else {
        (1280, 720).into()
    }
}

fn run_winit_backend(
    config: crate::config::luau::Config,
    event_loop: &'static mut EventLoop<SparkleState>,
    exit_after: Option<u64>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Create wayland display
    let display: smithay::reexports::wayland_server::Display<SparkleState> = 
        smithay::reexports::wayland_server::Display::new()?;

    // Initialize winit backend first to get renderer
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;

    // Create compositor state - this creates the Wayland listener and socket
    let mut state = SparkleState::new(config.clone(), event_loop, display)?;

    // Set WAYLAND_DISPLAY to our socket name, so child processes connect to Sparkle
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };

    // Start IPC server integrated with calloop. The event loop data itself is
    // SparkleState, so IPC handlers receive direct access without copying or
    // taking the state out of an Option.
    let socket_path = crate::ipc::start_ipc_server(event_loop)?;
    info!("IPC socket: {:?}", socket_path);

    // Execute autostart commands
    execute_autostart(&config);

    // Create output with a non-zero mode even if the window backend reports a
    // zero-sized window before its first resize notification.
    let mode = Mode {
        size: window_size_with_fallback(backend.window_size()),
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

    // Track known window IDs to detect new windows
    let mut known_window_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Insert winit event source. Calloop gives us direct access to the event
    // loop data, which is SparkleState; keeping the state in the loop is also
    // what Smithay's Smallvil/Anvil examples do.
    event_loop.handle().insert_source(winit, move |event, _, state| {
        match event {
            WinitEvent::Resized { size, .. } => {
                let size = window_size_with_fallback(size);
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
            WinitEvent::Input(event) => {
                let _pointer_moved = state.process_input_event(event);
            }
            WinitEvent::Redraw => {
                let size = backend.window_size();
                if size.w <= 0 || size.h <= 0 {
                    // The window backend has no drawable surface yet.
                    // Ask for another frame instead of rendering a zero-sized
                    // output or panicking on an invalid framebuffer.
                    backend.window().request_redraw();
                    return;
                }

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

                let render_bound = if let Ok((renderer, mut framebuffer)) = backend.bind() {
                    if let Err(err) = render_output::<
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
                    ) {
                        error!("Failed to render output: {:?}", err);
                    }

                    true
                } else {
                    error!("Failed to bind winit renderer");
                    false
                };

                if render_bound
                    && let Err(err) = backend.submit(Some(&[damage]))
                {
                    error!("Failed to submit winit frame: {:?}", err);
                }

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

    // The event loop data is SparkleState, so request_exit() stops both the
    // nested compositor and the event loop.
    crate::schedule_exit_timeout(event_loop, exit_after)?;

    event_loop.run(None, &mut state, move |_| {})?;

    // Skip libc exit handlers: EGL debug logging can run after tracing's
    // thread-local storage is destroyed and panic during shutdown.
    unsafe {
        libc::_exit(0);
    }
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

/// Handle `sparkle msg` CLI command
fn handle_msg_command(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.is_empty() {
        print_msg_help();
        return Ok(());
    }

    let socket_path = get_socket_path();
    if !socket_path.exists() {
        eprintln!("Error: IPC socket not found at {:?}. Is Sparkle running?", socket_path);
        std::process::exit(1);
    }

    let request = parse_msg_args(args)?;
    let response = send_command(&socket_path, request)?;
    
    // Pretty print JSON response
    let json = serde_json::to_string_pretty(&response)?;
    println!("{}", json);
    
    Ok(())
}

fn parse_msg_args(args: &[String]) -> Result<IpcRequest, Box<dyn std::error::Error>> {
    match args[0].as_str() {
        "workspaces" => Ok(IpcRequest::GetWorkspaces),
        "layout" => Ok(IpcRequest::GetActiveLayout),
        "cycle-layout" => Ok(IpcRequest::CycleLayout),
        "set-layout" => {
            if args.len() < 2 {
                Err("set-layout requires a mode argument (Tiling/Scrolling/Infinite)".into())
            } else {
                Ok(IpcRequest::SetLayout { mode: args[1].clone() })
            }
        }
        "windows" => Ok(IpcRequest::GetWindows),
        "focus-workspace" => {
            if args.len() < 2 {
                Err("focus-workspace requires an index".into())
            } else {
                Ok(IpcRequest::FocusWorkspace { index: args[1].parse()? })
            }
        }
        "focus-window" => {
            if args.len() < 2 {
                Err("focus-window requires a window ID".into())
            } else {
                Ok(IpcRequest::FocusWindow { id: args[1].clone() })
            }
        }
        "close-window" => {
            if args.len() < 2 {
                Err("close-window requires a window ID".into())
            } else {
                Ok(IpcRequest::CloseWindow { id: args[1].clone() })
            }
        }
        "camera" => {
            if args.len() < 2 {
                Err("camera requires an action (pan/zoom-in/zoom-out/reset)".into())
            } else {
                let action = match args[1].as_str() {
                    "pan" => {
                        let dx = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
                        let dy = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
                        crate::ipc::CameraAction::Pan { dx, dy }
                    }
                    "zoom-in" => crate::ipc::CameraAction::ZoomIn,
                    "zoom-out" => crate::ipc::CameraAction::ZoomOut,
                    "reset" => crate::ipc::CameraAction::Reset,
                    _ => return Err("Unknown camera action".into()),
                };
                Ok(IpcRequest::CameraControl { action })
            }
        }
        "reload-config" => Ok(IpcRequest::ReloadConfig),
        "subscribe" => Ok(IpcRequest::Subscribe { events: true }),
        _ => {
            // Try to parse as raw JSON
            let json = args.join(" ");
            serde_json::from_str(&json).map_err(|e| format!("Invalid command or JSON: {}", e).into())
        }
    }
}

fn print_msg_help() {
    println!(r#"sparkle msg - IPC command client for Sparkle Wayland Compositor

Usage: sparkle msg <command> [args...]

Commands:
  workspaces          List all workspaces
  layout              Get current layout mode
  cycle-layout        Cycle to next layout mode
  set-layout <mode>   Set layout mode (Tiling/Scrolling/Infinite)
  windows             List all windows
  focus-workspace <i> Focus workspace by index
  focus-window <id>   Focus window by ID
  close-window <id>   Close window by ID
  camera <action>     Control camera (pan/zoom-in/zoom-out/reset)
  reload-config       Reload configuration
  subscribe           Subscribe to event stream

Examples:
  sparkle msg workspaces
  sparkle msg layout
  sparkle msg cycle-layout
  sparkle msg set-layout Scrolling
  sparkle msg windows
  sparkle msg focus-workspace 2
  sparkle msg '{{"type": "GetWorkspaces"}}'

Environment:
  SPARKLE_SOCKET    IPC socket path (auto-detected if not set)
"#);
}