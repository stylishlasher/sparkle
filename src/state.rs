use crate::config::luau::Config;
use crate::layout::{KeyAction, LayoutEngine, LayoutMode, WindowGeometry, WorkspaceLayout, create_layout};
use smithay::backend::renderer::{
    damage::OutputDamageTracker,
};
use smithay::backend::input::{Event, InputBackend, InputEvent, PointerMotionEvent};
use smithay::backend::input::{
    KeyboardKeyEvent, PointerButtonEvent, PointerAxisEvent, AbsolutePositionEvent,
    ButtonState, Axis, AxisSource,
};
use smithay::desktop::{space::Space, Window, WindowSurfaceType};
use smithay::input::{Seat, SeatState};
use smithay::output::{Output};
use calloop::{EventLoop, Interest, LoopHandle, LoopSignal, Mode as CalloopMode, PostAction, generic::Generic};
use smithay::reexports::wayland_server::{
    backend::{ClientData, ClientId, DisconnectReason},
    Display, DisplayHandle,
    protocol::wl_surface::WlSurface,
};
use smithay::utils::{Logical, Point, Size, Transform};
use smithay::desktop::layer_map_for_output;
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::foreign_toplevel_list::{ForeignToplevelListHandler, ForeignToplevelListState, ForeignToplevelHandle};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shell::wlr_layer::{Layer, LayerSurface, WlrLayerShellHandler, WlrLayerShellState};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;
use std::collections::HashMap;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use smithay::utils::{Clock, Monotonic};
use std::sync::atomic::{AtomicBool, Ordering};

const ANIMATION_DURATION: Duration = Duration::from_millis(180);

pub struct SparkleState {
    pub start_time: Instant,
    pub socket_name: String,
    pub display_handle: DisplayHandle,
    pub loop_signal: LoopSignal,
    pub loop_handle: LoopHandle<'static, SparkleState>,
    // Safety: The event loop lives for the entire program duration, so we can safely
    // transmute the lifetime to 'static. This is a common pattern in Smithay-based compositors.
    // The event loop is created in main and lives for the entire program duration.

    // Smithay State
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub wlr_layer_shell_state: WlrLayerShellState,
    pub foreign_toplevel_list_state: ForeignToplevelListState,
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
    
    // Animation state
    pub animating: bool,
    pub last_animation: Instant,
    
    // Key repeat handling
    pub pressed_keys: HashMap<u32, Instant>,
    
    // Window ID mapping: maps window ID (u64) to stable ID
    pub window_ids: HashMap<u64, String>,
    pub next_window_id: u64,
    
    // Foreign toplevel handles for tracking windows
    pub toplevel_handles: HashMap<String, ForeignToplevelHandle>,

    // Current logical pointer position. libinput in TTY mode emits relative
    // motion, so the compositor needs to track the absolute location itself.
    pub pointer_location: Point<f64, Logical>,

    // Udev backend data (for TTY mode)
    #[cfg(feature = "udev")]
    pub udev_data: Option<Arc<Mutex<crate::backends::udev::UdevBackendData>>>,
    #[cfg(not(feature = "udev"))]
    pub udev_data: Option<()>,
    pub running: Arc<AtomicBool>,
    pub clock: Clock<Monotonic>,
}

impl SparkleState {
    pub fn new(config: Config, event_loop: &mut EventLoop<SparkleState>, display: Display<SparkleState>) -> anyhow::Result<Self> {
        let start_time = Instant::now();
        let dh = display.handle();
        let loop_signal = event_loop.get_signal();
        let loop_handle = unsafe { std::mem::transmute::<LoopHandle<'_, SparkleState>, LoopHandle<'static, SparkleState>>(event_loop.handle()) };

        // Initialize protocols
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let popups = smithay::desktop::PopupManager::default();

        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let wlr_layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let foreign_toplevel_list_state = ForeignToplevelListState::new::<Self>(&dh);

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
            loop_handle,

            compositor_state,
            xdg_shell_state,
            shm_state,
            output_manager_state,
            wlr_layer_shell_state,
            foreign_toplevel_list_state,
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
            animating: false,
            last_animation: Instant::now(),
            pressed_keys: HashMap::new(),
            window_ids: HashMap::new(),
            next_window_id: 1,
            toplevel_handles: HashMap::new(),
            pointer_location: Point::from((0.0, 0.0)),
            udev_data: None,
            running: Arc::new(AtomicBool::new(true)),
            clock: Clock::new(),
        })
    }

    /// Get the seat name for the backend
    pub fn seat_name(&self) -> String {
        "seat0".to_string()
    }

    pub fn init_wayland_listener(display: Display<SparkleState>, event_loop: &mut EventLoop<Self>) -> anyhow::Result<String> {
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

    /// Get or assign a stable ID for a window
    pub fn get_window_id(&mut self, window: &Window) -> String {
        // Use window's user_data to store/retrieve unique ID
        let user_data = window.user_data();
        if let Some(id) = user_data.get::<u64>() {
            return format!("win-{}", *id);
        }
        let id = self.next_window_id;
        self.next_window_id += 1;
        user_data.insert_if_missing(|| id);
        format!("win-{}", id)
    }

    /// Remove window ID mapping when window is closed
    fn remove_window_id(&mut self, window: &Window) {
        let user_data = window.user_data();
        if let Some(id) = user_data.get::<u64>() {
            self.window_ids.remove(id);
        }
    }

    pub fn switch_layout_mode(&mut self) {
        // Save current layout state before switching
        self.arrange_current_workspace();
        
        self.layout_mode = self.layout_mode.next();
        self.layout_engine = create_layout(self.layout_mode);
        info!("Switched to layout mode: {}", self.layout_mode.name());
        
        // Re-arrange current workspace with new layout engine
        self.arrange_current_workspace();
    }

    pub fn arrange_current_workspace(&mut self) {
        // Get the usable area from the layer map (accounting for exclusive zones)
        let (output_size, usable_area) = self.get_primary_output_usable_area();
        let gap = self.config.gap;
        
        // Step 1: Collect window IDs from space (without holding workspace mutably)
        let mut window_ids = Vec::new();
        let windows: Vec<Window> = self.space.elements().cloned().collect();
        for window in &windows {
            window_ids.push(self.get_window_id(window));
        }
        
        // Step 2: Sync workspace windows with space
        {
            let workspace = &mut self.workspaces[self.current_workspace];
            
            for id in &window_ids {
                if !workspace.windows.contains_key(id) {
                    workspace.windows.insert(id.clone(), WindowGeometry::new(0, 0, 800, 600));
                }
            }
            
            // Remove windows that no longer exist
            workspace.windows.retain(|id, _| window_ids.contains(id));
        }
        
        // Step 3: Collect window geometries for layout engine (owned data)
        let mut window_entries: Vec<(String, WindowGeometry)> = {
            let workspace = &mut self.workspaces[self.current_workspace];
            workspace.windows.iter()
                .map(|(id, geom)| (id.clone(), geom.clone()))
                .collect()
        };
        
        // Step 4: Convert to refs for layout engine
        let mut window_refs: Vec<_> = window_entries.iter_mut()
            .map(|(id, geom)| (id.as_str(), geom))
            .collect();
        
        // Step 5: Run layout engine - get workspace mutably, then layout_engine
        let workspace = &mut self.workspaces[self.current_workspace];
        self.layout_engine.arrange(output_size, &mut window_refs, workspace, gap, usable_area);
    }

    /// Get the size of the first mapped output, falling back to a default
    /// before the backend reports its first output mode.
    fn get_primary_output_size(&self) -> (u32, u32) {
        self.outputs
            .values()
            .next()
            .and_then(|o| o.current_mode())
            .map(|mode| (mode.size.w as u32, mode.size.h as u32))
            .unwrap_or((1280, 720))
    }

    /// Get the primary output size and the usable area (accounting for layer shell exclusive zones)
    fn get_primary_output_usable_area(&self) -> ((u32, u32), Option<smithay::utils::Rectangle<i32, Logical>>) {
        if let Some(output) = self.outputs.values().next() {
            if let Some(mode) = output.current_mode() {
                let size = (mode.size.w as u32, mode.size.h as u32);
                
                // Get the layer map for this output to check exclusive zones
                let layer_map = layer_map_for_output(output);
                let usable_zone = layer_map.non_exclusive_zone();
                
                // If the usable zone is different from the full output, return it
                let full_rect = smithay::utils::Rectangle::from_size(
                    Size::from((mode.size.w as i32, mode.size.h as i32))
                );
                
                if usable_zone != full_rect {
                    return (size, Some(usable_zone));
                } else {
                    return (size, None);
                }
            }
        }

        ((1280, 720), None)
    }

    pub fn apply_layout_to_windows(&mut self) {
        // Step 1: Collect all window data we need
        // First, get the workspace data we need (window IDs -> geometry)
        let workspace_geoms: HashMap<String, (i32, i32, u32, u32)> = {
            let workspace = &mut self.workspaces[self.current_workspace];
            workspace.windows.iter()
                .map(|(id, geom)| (id.clone(), geom.rect().to_ints()))
                .collect()
        };
        
        // Step 2: Apply geometry to actual windows in space
        // Collect windows first, then apply
        let windows: Vec<Window> = self.space.elements().cloned().collect();
        for window in windows {
            let id = self.get_window_id(&window);
            if let Some((x, y, w, h)) = workspace_geoms.get(&id) {
                let loc = Point::from((*x, *y));
                let size = Size::from((*w as i32, *h as i32));
                
                // Map window to calculated position
                self.space.map_element(window.clone(), loc, true);
                
                // Send configure to client
                if let Some(toplevel) = window.toplevel() {
                    toplevel.with_pending_state(|state| {
                        state.size = Some(size);
                    });
                    toplevel.send_pending_configure();
                }
            }
        }
        
        self.space.refresh();
    }

    pub fn tick_animation(&mut self) -> bool {
        let now = Instant::now();
        if now.duration_since(self.last_animation) < Duration::from_millis(16) {
            return self.animating;
        }
        self.last_animation = now;
        
        // Animate windows - collect window refs first, then borrow layout_engine
        let mut window_refs: Vec<_> = {
            let workspace = &mut self.workspaces[self.current_workspace];
            workspace.windows.iter_mut()
                .map(|(id, geom)| (id.as_str(), geom))
                .collect()
        };
        
        // Borrow layout_engine separately
        self.animating = self.layout_engine.animate(&mut window_refs, ANIMATION_DURATION);
        
        if self.animating {
            // Re-apply layout to windows during animation
            self.apply_layout_to_windows();
        }
        
        self.animating
    }

    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) -> bool {
        use smithay::input::pointer::{AxisFrame, ButtonEvent, MotionEvent};
        use smithay::utils::SERIAL_COUNTER;

        match event {
            InputEvent::Keyboard { event, .. } => {
                let keycode = KeyboardKeyEvent::key_code(&event);
                let key_state = KeyboardKeyEvent::state(&event);
                
                if key_state == smithay::backend::input::KeyState::Pressed {
                    self.pressed_keys.insert(keycode.into(), Instant::now());
                    self.handle_keyboard_shortcut(keycode.into());
                } else {
                    self.pressed_keys.remove(&keycode.into());
                }

                let serial = SERIAL_COUNTER.next_serial();
                let time = Event::time(&event);

                if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.input::<(), _>(
                        self,
                        keycode.into(),
                        key_state,
                        serial,
                        time,
                        |_, _, _| smithay::input::keyboard::FilterResult::Forward,
                    );
                }
            }
            InputEvent::PointerMotion { event, .. } => {
                let serial = SERIAL_COUNTER.next_serial();
                let delta = PointerMotionEvent::delta(&event);
                let new_location = self.clamp_pointer_location(self.pointer_location + delta);
                let moved = new_location != self.pointer_location;
                self.pointer_location = new_location;

                if let Some(pointer) = self.seat.get_pointer() {
                    let under = self.surface_under(new_location);

                    pointer.motion(
                        self,
                        under,
                        &MotionEvent {
                            location: new_location,
                            serial,
                            time: event.time(),
                        },
                    );
                    pointer.frame(self);
                }

                return moved;
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let output = self.space.outputs().next().cloned();

                if let Some(output) = output
                    && let Some(output_geo) = self.space.output_geometry(&output)
                {
                    let raw_pos = AbsolutePositionEvent::position_transformed(&event, output_geo.size) + output_geo.loc.to_f64();
                    let pos = self.clamp_pointer_location(raw_pos);
                    self.pointer_location = pos;

                    let serial = SERIAL_COUNTER.next_serial();

                    if let Some(pointer) = self.seat.get_pointer() {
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

                    return pos != raw_pos;
                }

                return false;
            }
            InputEvent::PointerButton { event, .. } => {
                let pointer = match self.seat.get_pointer() {
                    Some(pointer) => pointer,
                    None => return false,
                };
                let keyboard = self.seat.get_keyboard();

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
                        if let Some(toplevel) = window.toplevel() {
                            let surface = toplevel.wl_surface().clone();
                            if let Some(keyboard) = keyboard.as_ref() {
                                keyboard.set_focus(self, Some(surface), serial);
                            }
                        }
                        self.space.elements().for_each(|window| {
                            if let Some(toplevel) = window.toplevel() {
                                toplevel.send_pending_configure();
                            }
                        });
                    } else {
                        self.space.elements().for_each(|window| {
                            window.set_activated(false);
                            if let Some(toplevel) = window.toplevel() {
                                toplevel.send_pending_configure();
                            }
                        });
                        if let Some(keyboard) = keyboard.as_ref() {
                            keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                        }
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

                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.axis(self, frame);
                    pointer.frame(self);
                }
            }
            _ => {}
        }

        false
    }

    /// Clamp a logical pointer location to the first mapped output.
    fn clamp_pointer_location(&self, location: Point<f64, Logical>) -> Point<f64, Logical> {
        let output = match self.space.outputs().next().cloned() {
            Some(output) => output,
            None => return location,
        };

        let Some(output_geometry) = self.space.output_geometry(&output) else {
            return location;
        };

        Point::from((
            location
                .x
                .clamp(output_geometry.loc.x as f64, (output_geometry.loc.x + output_geometry.size.w) as f64),
            location
                .y
                .clamp(output_geometry.loc.y as f64, (output_geometry.loc.y + output_geometry.size.h) as f64),
        ))
    }

    /// Stop both the event loop and the backend-specific running flag.
    pub fn request_exit(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        self.loop_signal.stop();
        info!("Exit requested");
    }

    fn handle_keyboard_shortcut(&mut self, keycode: u32) {
        // TTY shortcuts are only available in the udev backend.
        #[cfg(feature = "udev")]
        if self.handle_vt_shortcut(keycode) {
            return;
        }

        // Get current modifiers
        let modifiers = self
            .seat
            .get_keyboard()
            .map(|keyboard| keyboard.modifier_state())
            .unwrap_or_default();
        
        let is_super = modifiers.logo;
        let is_shift = modifiers.shift;
        let is_ctrl = modifiers.ctrl;
        let is_alt = modifiers.alt;

        match (keycode, is_super, is_shift, is_ctrl, is_alt) {
            // Emergency exits, useful when a client or rendering backend hangs.
            // Ctrl + Alt + Backspace
            (14, false, false, true, true) => {
                self.request_exit();
            }
            // Super + Shift + E
            (26, true, true, false, false) => {
                self.request_exit();
            }
            // Super + Return: Spawn terminal
            (36, true, false, false, false) => {
                self.spawn_terminal();
            }
            // Super + Q: Close window
            (24, true, false, false, false) => {
                self.close_focused_window();
            }
            // Super + Insert: Switch layout mode
            (118, true, false, false, false) => {
                self.switch_layout_mode();
            }
            // Super + 1-9: Switch workspace
            (10..=19, true, false, false, false) => {
                let ws = (keycode - 10) as usize;
                if ws < self.workspaces.len() {
                    self.switch_workspace(ws);
                }
            }
            // Super + Shift + 1-9: Move window to workspace
            (10..=19, true, true, false, false) => {
                let ws = (keycode - 10) as usize;
                if ws < self.workspaces.len() {
                    self.move_window_to_workspace(ws);
                }
            }
            // Layout-specific keys
            _ => {
                let action = self.keycode_to_action(keycode, is_super, is_shift, is_ctrl, is_alt);
                if let Some(action) = action {
                    let output_size = self.get_primary_output_size();
                    let gap = self.config.gap;
                    // Get workspace, call handle_key, then arrange if needed
                    let workspace = &mut self.workspaces[self.current_workspace];
                    if self.layout_engine.handle_key(action, output_size, workspace, gap) {
                        self.arrange_current_workspace();
                    }
                }
            }
        }
    }

    fn keycode_to_action(&self, keycode: u32, super_: bool, shift: bool, ctrl: bool, alt: bool) -> Option<KeyAction> {
        if !super_ {
            return None;
        }

        // Use explicit keycodes to avoid conflicts
        // Keycodes from xkbcommon (Linux evdev keycodes)
        match (keycode, shift, ctrl, alt) {
            // Focus movement: Super + h/j/k/l (keycodes 43, 44, 45, 46)
            (43, false, false, false) => Some(KeyAction::FocusLeft),      // h
            (44, false, false, false) => Some(KeyAction::FocusDown),       // j
            (45, false, false, false) => Some(KeyAction::FocusUp),         // k
            (46, false, false, false) => Some(KeyAction::FocusRight),      // l
            
            // Swap windows: Super + Shift + h/j/k/l
            (43, true, false, false) => Some(KeyAction::SwapLeft),
            (44, true, false, false) => Some(KeyAction::SwapDown),
            (45, true, false, false) => Some(KeyAction::SwapUp),
            (46, true, false, false) => Some(KeyAction::SwapRight),
            
            // Resize main (tiling): Super + Shift + =/-
            // = is keycode 61, - is keycode 45 (but with Shift it's different)
            // Use Ctrl+Shift+45 for ResizeMainSmaller to avoid conflict with SwapUp (Shift+45)
            (61, true, false, false) => Some(KeyAction::ResizeMainLarger),    // Super+Shift+=
            (45, true, true, false) => Some(KeyAction::ResizeMainSmaller),   // Super+Ctrl+Shift+- (minus)
            
            // Scrolling specific: Super + n/c
            (57, false, false, false) => Some(KeyAction::NewColumn),        // n
            (49, false, false, false) => Some(KeyAction::NextColumnWidth),  // c
            
            // Infinite specific: Super + Arrow keys
            (80, false, false, false) => Some(KeyAction::PanLeft),      // Left arrow
            (83, false, false, false) => Some(KeyAction::PanRight),     // Right arrow
            (82, false, false, false) => Some(KeyAction::PanUp),        // Up arrow
            (81, false, false, false) => Some(KeyAction::PanDown),      // Down arrow
            (61, false, false, false) => Some(KeyAction::ZoomIn),       // Super+=
            (45, false, true, false) => Some(KeyAction::ZoomOut),       // Super+Ctrl+- (avoid conflict with FocusUp)
            (11, false, false, false) => Some(KeyAction::ResetView),    // Super+0
            
            _ => None,
        }
    }

    fn spawn_terminal(&self) {
        let terminal = self.config.terminal.clone();
        if let Err(err) = std::process::Command::new(&terminal).spawn() {
            error!(
                "Failed to start terminal {:?}: {} (WAYLAND_DISPLAY={:?})",
                terminal,
                err,
                std::env::var("WAYLAND_DISPLAY").ok()
            );
        }
    }

    fn close_focused_window(&mut self) {
        let focused_id = self.workspaces[self.current_workspace].focused_window.clone();
        if let Some(id) = focused_id {
            // Find the window first; avoid holding a borrow across the close call.
            let windows: Vec<Window> = self.space.elements().cloned().collect();
            let target = windows
                .into_iter()
                .find(|window| self.get_window_id(window) == id);

            if let Some(window) = target {
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_close();
                }
                self.remove_window_id(&window);
            }
        }
    }

    fn switch_workspace(&mut self, ws: usize) {
        if ws != self.current_workspace && ws < self.workspaces.len() {
            // Save current layout state
            self.arrange_current_workspace();
            
            self.current_workspace = ws;
            
            // Apply new workspace layout
            self.arrange_current_workspace();
            self.apply_layout_to_windows();
        }
    }

    fn move_window_to_workspace(&mut self, ws: usize) {
        if ws >= self.workspaces.len() {
            return;
        }
        
        let focused = self.workspaces[self.current_workspace].focused_window.clone();
        if let Some(id) = focused {
            // Remove from current workspace
            self.workspaces[self.current_workspace].windows.remove(&id);
            
            // Add to target workspace
            self.workspaces[ws].windows.insert(id.clone(), WindowGeometry::new(0, 0, 800, 600));
            self.workspaces[ws].focused_window = Some(id.clone());
        }
    }

    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.space.element_under(pos).and_then(|(window, location)| {
            window
                .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                .map(|(s, p)| (s, (p + location).to_f64()))
        })
    }
    
    /// Register a new toplevel window with the foreign toplevel list
    pub fn register_toplevel(&mut self, window: &Window) -> String {
        let window_id = self.get_window_id(window);
        
        // Get title and app_id from the window's surface data
        let (title, app_id) = if let Some(toplevel) = window.toplevel() {
            let wl_surface = toplevel.wl_surface().clone();
            smithay::wayland::compositor::with_states(&wl_surface, |states| {
                if let Some(data) = states
                    .data_map
                    .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                {
                    if let Ok(attrs) = data.try_lock() {
                        (attrs.title.clone().unwrap_or_else(|| "Untitled".to_string()),
                         attrs.app_id.clone().unwrap_or_else(|| "unknown".to_string()))
                    } else {
                        ("Untitled".to_string(), "unknown".to_string())
                    }
                } else {
                    ("Untitled".to_string(), "unknown".to_string())
                }
            })
        } else {
            ("Untitled".to_string(), "unknown".to_string())
        };
        
        // Create a new toplevel handle
        let handle = self.foreign_toplevel_list_state.new_toplevel::<Self>(title, app_id);
        
        // Store the handle
        self.toplevel_handles.insert(window_id.clone(), handle);
        
        window_id
    }
    
    /// Update the title of a toplevel
    pub fn update_toplevel_title(&mut self, window_id: &str, title: &str) {
        if let Some(handle) = self.toplevel_handles.get(window_id) {
            handle.send_title(title);
            handle.send_done();
        }
    }
    
    /// Update the app_id of a toplevel
    pub fn update_toplevel_app_id(&mut self, window_id: &str, app_id: &str) {
        if let Some(handle) = self.toplevel_handles.get(window_id) {
            handle.send_app_id(app_id);
            handle.send_done();
        }
    }
    
    /// Mark a toplevel as closed
    pub fn close_toplevel(&mut self, window_id: &str) {
        if let Some(handle) = self.toplevel_handles.remove(window_id) {
            handle.send_closed();
        }
    }
    
    /// Update the focused window in foreign toplevel list
    pub fn set_focused_toplevel(&mut self, window_id: Option<&str>) {
        // The ext-foreign-toplevel-list-v1 protocol doesn't have a direct focus event
        // but we can track the active window internally
        // For activation requests from clients, they would use the toplevel handle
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

// Implement WlrLayerShellHandler for SparkleState
impl WlrLayerShellHandler for SparkleState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.wlr_layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        wl_output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = match wl_output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.space.outputs().next().cloned())
        {
            Some(output) => output,
            None => {
                warn!("Layer surface requested before any output was available");
                return;
            }
        };

        let mut map = smithay::desktop::layer_map_for_output(&output);
        if let Err(err) = map.map_layer(&smithay::desktop::LayerSurface::new(surface, namespace)) {
            warn!("Failed to map layer surface: {:?}", err);
        }
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        if let Some((mut map, layer)) = self.space.outputs().find_map(|o| {
            let map = smithay::desktop::layer_map_for_output(o);
            let layer = map
                .layers()
                .find(|&layer| layer.layer_surface() == &surface)
                .cloned();
            layer.map(|layer| (map, layer))
        }) {
            map.unmap_layer(&layer);
        }
    }
}

// Implement ForeignToplevelListHandler for SparkleState
impl ForeignToplevelListHandler for SparkleState {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_toplevel_list_state
    }
}