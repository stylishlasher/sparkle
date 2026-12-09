use crate::config::luau::Config;
use crate::layout::{LayoutEngine, LayoutMode, WindowGeometry, WorkspaceLayout, create_layout};
use smithay::backend::renderer::{
    damage::OutputDamageTracker,
};
use smithay::backend::input::{Event, InputBackend, InputEvent};
use smithay::backend::input::{
    KeyboardKeyEvent, PointerButtonEvent, PointerAxisEvent, AbsolutePositionEvent,
    ButtonState, Axis, AxisSource,
};
use smithay::desktop::{space::Space, Window};
use smithay::input::{Seat, SeatState};
use smithay::output::{Output};
use smithay::reexports::calloop::{EventLoop, Interest, LoopSignal, Mode as CalloopMode, PostAction, generic::Generic};
use smithay::reexports::wayland_server::{
    backend::{ClientData, ClientId, DisconnectReason},
    Display, DisplayHandle,
    protocol::wl_surface::WlSurface,
};
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tracing::info;

pub struct SparkleState {
    pub start_time: Instant,
    pub socket_name: String,
    pub display_handle: DisplayHandle,
    pub loop_signal: LoopSignal,

    // Smithay State
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<SparkleState>,
    pub data_device_state: DataDeviceState,
    pub popups: smithay::desktop::PopupManager,

    pub seat: Seat<SparkleState>,
    pub space: Space<Window>,

    pub outputs: HashMap<String, Output>,
    pub damage_tracker: OutputDamageTracker,

    pub config: Config,
    pub layout_mode: LayoutMode,
    pub layout_engine: Box<dyn LayoutEngine>,
    pub workspaces: Vec<WorkspaceLayout>,
    pub current_workspace: usize,
}

impl SparkleState {
    pub fn new(config: Config, event_loop: &mut EventLoop<SparkleState>, display: Display<SparkleState>) -> anyhow::Result<Self> {
        let start_time = Instant::now();
        let dh = display.handle();
        let loop_signal = event_loop.get_signal();

        // Initialize protocols
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let popups = smithay::desktop::PopupManager::default();

        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);

        let data_device_state = DataDeviceState::new::<Self>(&dh);

        let mut seat_state = SeatState::new();
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "winit");

        // Add keyboard
        seat.add_keyboard(Default::default(), 200, 25)?;

        // Add pointer
        seat.add_pointer();

        let space = Space::default();

        // Setup wayland listener
        let socket_name = Self::init_wayland_listener(display, event_loop)?;

        let damage_tracker = OutputDamageTracker::new((1920, 1080), 1.0, Transform::Normal);

        let layout_mode = config.layout_mode;
        let layout_engine = create_layout(layout_mode);

        Ok(Self {
            start_time,
            socket_name,
            display_handle: dh,
            loop_signal,

            compositor_state,
            xdg_shell_state,
            shm_state,
            output_manager_state,
            seat_state,
            data_device_state,
            popups,

            seat,
            space,

            outputs: HashMap::new(),
            damage_tracker,

            config,
            layout_mode,
            layout_engine,
            workspaces: vec![WorkspaceLayout::default(); 10],
            current_workspace: 0,
        })
    }

    fn init_wayland_listener(display: Display<SparkleState>, event_loop: &mut EventLoop<Self>) -> anyhow::Result<String> {
        let listening_socket = ListeningSocketSource::new_auto()?;
        let socket_name = listening_socket.socket_name().to_string_lossy().to_string();

        let loop_handle = event_loop.handle();

        loop_handle.insert_source(listening_socket, move |client_stream, _, state| {
            let _ = state.display_handle.insert_client(client_stream, Arc::new(ClientState::default()));
        })?;

        loop_handle.insert_source(
            Generic::new(display, Interest::READ, CalloopMode::Level),
            |_, display, state| {
                unsafe {
                    let _ = display.get_mut().dispatch_clients(state);
                }
                Ok(PostAction::Continue)
            },
        )?;

        Ok(socket_name)
    }

    pub fn current_workspace_layout(&mut self) -> &mut WorkspaceLayout {
        &mut self.workspaces[self.current_workspace]
    }

    pub fn switch_layout_mode(&mut self) {
        self.layout_mode = self.layout_mode.next();
        self.layout_engine = create_layout(self.layout_mode);
        info!("Switched to layout mode: {}", self.layout_mode.name());

        // Re-arrange current workspace
        self.arrange_current_workspace();
    }

    pub fn arrange_current_workspace(&mut self) {
        // Get output size first
        let output_size = self.get_primary_output_size();
        
        // Collect window IDs and geometries
        let mut window_data: Vec<(String, WindowGeometry)> = {
            let workspace = self.current_workspace_layout();
            workspace.windows.iter().map(|(id, geom)| (id.clone(), geom.clone())).collect()
        };
        
        // Calculate layout using current layout engine
        // We need to create mutable references from the owned data
        let mut window_refs: Vec<(&str, &mut WindowGeometry)> = window_data.iter_mut().map(|(id, geom)| (id.as_str(), geom)).collect();
        self.layout_engine.arrange(output_size, &mut window_refs);
        
        // Write back changes
        let workspace = self.current_workspace_layout();
        for (id, geom) in window_data {
            workspace.windows.insert(id, geom);
        }
    }

    fn get_primary_output_size(&self) -> (u32, u32) {
        self.outputs
            .values()
            .next()
            .map(|o| {
                let mode = o.current_mode().unwrap();
                (mode.size.w as u32, mode.size.h as u32)
            })
            .unwrap_or((1920, 1080))
    }

    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        use smithay::input::pointer::{AxisFrame, ButtonEvent, MotionEvent};
        use smithay::utils::SERIAL_COUNTER;

        match event {
            InputEvent::Keyboard { event, .. } => {
                let serial = SERIAL_COUNTER.next_serial();
                let time = Event::time(&event);

                self.seat.get_keyboard().unwrap().input::<(), _>(
                    self,
                    KeyboardKeyEvent::key_code(&event).into(),
                    KeyboardKeyEvent::state(&event),
                    serial,
                    time,
                    |_, _, _| smithay::input::keyboard::FilterResult::Forward,
                );
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let output = self.space.outputs().next().cloned();

                if let Some(output) = output {
                    let output_geo = self.space.output_geometry(&output).unwrap();

                    let pos = AbsolutePositionEvent::position_transformed(&event, output_geo.size) + output_geo.loc.to_f64();

                    let serial = SERIAL_COUNTER.next_serial();

                    let pointer = self.seat.get_pointer().unwrap();

                    let under = self.surface_under(pos);

                    pointer.motion(
                        self,
                        under,
                        &MotionEvent {
                            location: pos,
                            serial,
                            time: event.time(),
                        },
                    );
                    pointer.frame(self);
                }
            }
            InputEvent::PointerButton { event, .. } => {
                let pointer = self.seat.get_pointer().unwrap();
                let keyboard = self.seat.get_keyboard().unwrap();

                let serial = SERIAL_COUNTER.next_serial();

                let button = PointerButtonEvent::button_code(&event);

                let button_state = PointerButtonEvent::state(&event);

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    if let Some((window, _loc)) = self
                        .space
                        .element_under(pointer.current_location())
                        .map(|(w, l)| (w.clone(), l))
                    {
                        self.space.raise_element(&window, true);
                        keyboard.set_focus(
                            self,
                            Some(window.toplevel().unwrap().wl_surface().clone()),
                            serial,
                        );
                        self.space.elements().for_each(|window| {
                            window.toplevel().unwrap().send_pending_configure();
                        });
                    } else {
                        self.space.elements().for_each(|window| {
                            window.set_activated(false);
                            window.toplevel().unwrap().send_pending_configure();
                        });
                        keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                    }
                };

                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                let source = PointerAxisEvent::source(&event);

                let horizontal_amount = event
                    .amount(Axis::Horizontal)
                    .unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.);
                let vertical_amount = event
                    .amount(Axis::Vertical)
                    .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.);
                let horizontal_amount_discrete = event.amount_v120(Axis::Horizontal);
                let vertical_amount_discrete = event.amount_v120(Axis::Vertical);

                let mut frame = AxisFrame::new(event.time()).source(source);
                if horizontal_amount != 0.0 {
                    frame = frame.value(Axis::Horizontal, horizontal_amount);
                    if let Some(discrete) = horizontal_amount_discrete {
                        frame = frame.v120(Axis::Horizontal, discrete as i32);
                    }
                }
                if vertical_amount != 0.0 {
                    frame = frame.value(Axis::Vertical, vertical_amount);
                    if let Some(discrete) = vertical_amount_discrete {
                        frame = frame.v120(Axis::Vertical, discrete as i32);
                    }
                }

                if source == AxisSource::Finger {
                    if event.amount(Axis::Horizontal) == Some(0.0) {
                        frame = frame.stop(Axis::Horizontal);
                    }
                    if event.amount(Axis::Vertical) == Some(0.0) {
                        frame = frame.stop(Axis::Vertical);
                    }
                }

                let pointer = self.seat.get_pointer().unwrap();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }

    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.space.element_under(pos).and_then(|(window, location)| {
            window
                .surface_under(pos - location.to_f64(), smithay::desktop::WindowSurfaceType::ALL)
                .map(|(s, p)| (s, (p + location).to_f64()))
        })
    }
}

/// Data associated with a wayland client that connects to Sparkle.
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}