// Bare-metal TTY backend using udev, DRM, GBM, and libseat
// Stub implementation - compiles but not fully functional yet
// TODO: Implement full udev/drm backend based on anvil reference

use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Once, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use parking_lot::Mutex;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::utils::Clock;
use smithay::input::SeatState;
use calloop::{EventLoop, LoopHandle, LoopSignal, PostAction, RegistrationToken, timer::{TimeoutAction, Timer}};

use smithay::{
    backend::{
        SwapBuffersError,
        allocator::{
            Fourcc, Modifier,
            dmabuf::Dmabuf,
            format::FormatSet,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            CreateDrmNodeError, DrmAccessError, DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmEventMetadata,
            DrmEventTime, DrmNode, DrmSurface, GbmBufferedSurface, NodeType,
            compositor::{DrmCompositor, FrameFlags},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{self, EGLContext, EGLDevice, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            DebugFlags, ImportDma, ImportMemWl,
            damage::Error as OutputDamageTrackerError,
            element::{AsRenderElements, RenderElementStates, memory::MemoryRenderBuffer},
            gles::{Capability, GlesRenderer},
            multigpu::{GpuManager, MultiRenderer, gbm::GbmGlesBackend},
        },
        session::{
            Event as SessionEvent, Session,
            libseat::{self, LibSeatSession},
        },
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::{
        space::{Space, SurfaceTree},
        utils::OutputPresentationFeedback,
    },
    input::{
        keyboard::LedState,
        pointer::{CursorImageAttributes, CursorImageStatus},
    },
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        drm::{
            Device as _,
            control::{Device, ModeTypeFlags, connector, crtc},
        },
        input::{DeviceCapability, Libinput},
        rustix::fs::OFlags,
        wayland_protocols::wp::{
            linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1,
            presentation_time::server::wp_presentation_feedback,
        },
        wayland_server::{Display, DisplayHandle, backend::GlobalId, protocol::wl_surface},
    },
    utils::{DeviceFd, IsAlive, Logical, Monotonic, Point, Scale, Time, Transform},
    wayland::{
        compositor,
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        drm_lease::{
            DrmLease, DrmLeaseBuilder, DrmLeaseHandler, DrmLeaseRequest, DrmLeaseState, LeaseRejected,
        },
        drm_syncobj::{DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd},
        presentation::Refresh,
    },
};
use tracing::{error, info, warn};

use crate::state::SparkleState;
use crate::layout::WorkspaceLayout;
use smithay::input::Seat;
use smithay::wayland::compositor::{CompositorState, CompositorClientState};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::wlr_layer::WlrLayerShellState;
use smithay::wayland::foreign_toplevel_list::{ForeignToplevelListHandler, ForeignToplevelListState, ForeignToplevelHandle};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;

// Supported DRM formats (10-bit preferred, fallback to 8-bit)
const SUPPORTED_FORMATS: &[Fourcc] = &[
    Fourcc::Abgr2101010,
    Fourcc::Argb2101010,
    Fourcc::Abgr8888,
    Fourcc::Argb8888,
];
const SUPPORTED_FORMATS_8BIT_ONLY: &[Fourcc] = &[Fourcc::Abgr8888, Fourcc::Argb8888];

type UdevRenderer<'a> = MultiRenderer<
    'a,
    'a,
    GbmGlesBackend<GlesRenderer, DrmDeviceFd>,
    GbmGlesBackend<GlesRenderer, DrmDeviceFd>,
>;

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
struct UdevOutputId {
    device_id: DrmNode,
    crtc: crtc::Handle,
}

pub struct UdevBackendData {
    pub session: LibSeatSession,
    dh: DisplayHandle,
    dmabuf_state: Option<(DmabufState, DmabufGlobal)>,
    syncobj_state: Option<DrmSyncobjState>,
    primary_gpu: DrmNode,
    gpus: GpuManager<GbmGlesBackend<GlesRenderer, DrmDeviceFd>>,
    backends: HashMap<DrmNode, BackendData>,
    debug_flags: DebugFlags,
    keyboards: Vec<smithay::reexports::input::Device>,
}

impl UdevBackendData {
    pub fn set_debug_flags(&mut self, flags: DebugFlags) {
        if self.debug_flags != flags {
            self.debug_flags = flags;
        }
    }

    pub fn debug_flags(&self) -> DebugFlags {
        self.debug_flags
    }
}

impl DmabufHandler for SparkleState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        // Stub: leak a Box and return a mutable reference
        use std::sync::Mutex;
        static STUB: Mutex<Option<Box<DmabufState>>> = Mutex::new(None);
        let mut guard = STUB.lock().unwrap();
        if guard.is_none() {
            *guard = Some(Box::new(DmabufState::new()));
        }
        Box::leak(guard.take().unwrap())
    }

    fn dmabuf_imported(&mut self, _global: &DmabufGlobal, _dmabuf: Dmabuf, notifier: ImportNotifier) {
        let _ = notifier;
        // Stub implementation
    }
}

pub fn run_udev_backend(config: crate::config::luau::Config, event_loop: &'static mut EventLoop<SparkleState>) -> Result<(), Box<dyn std::error::Error>> {
    let display = Display::new()?;

    // Initialize libseat session (works with seatd, elogind, systemd)
    let (session, notifier) = LibSeatSession::new()?;
    info!("Session initialized with seat: {}", session.seat());

    // Determine primary GPU
    let primary_gpu = if let Ok(var) = std::env::var("SPARKLE_DRM_DEVICE") {
        DrmNode::from_path(var).expect("Invalid drm device path")
    } else {
        primary_gpu(session.seat())
            .unwrap()
            .and_then(|x| DrmNode::from_path(x).ok()?.node_with_type(NodeType::Render)?.ok())
            .unwrap_or_else(|| {
                all_gpus(session.seat())
                    .unwrap()
                    .into_iter()
                    .find_map(|x| DrmNode::from_path(x).ok())
                    .expect("No GPU found!")
            })
    };
    info!("Using {} as primary GPU", primary_gpu);

    // Initialize multi-GPU renderer
    let gpus = GpuManager::new(GbmGlesBackend::with_factory(|display| {
        let context = EGLContext::new_with_priority(display, ContextPriority::RealTime)?;
        let mut capabilities = unsafe { GlesRenderer::supported_capabilities(&context)? };
        if std::env::var("SPARKLE_GLES_DISABLE_INSTANCING").is_ok() {
            capabilities.retain(|capability| *capability != Capability::Instancing);
        }
        Ok(unsafe { GlesRenderer::with_capabilities(context, capabilities)? })
    }))?;

    // Create initial state - get the loop handle and signal first
    let loop_handle = event_loop.handle();
    let loop_signal = event_loop.get_signal();
    let display_handle = display.handle();
    let display_handle_for_dmabuf = display_handle.clone();
    let mut display_handle_for_flush = display_handle.clone();

    // Create initial state
    let udev_data = UdevBackendData {
        dh: display_handle,
        dmabuf_state: None,
        syncobj_state: None,
        session: session.clone(),
        primary_gpu,
        gpus,
        backends: HashMap::new(),
        debug_flags: DebugFlags::empty(),
        keyboards: Vec::new(),
    };

    let mut state = SparkleState::new_udev(config.clone(), event_loop, display, udev_data, loop_signal)?;

    // Execute autostart
    crate::config::luau::execute_autostart(&config);

    // Initialize udev backend
    let udev_backend = UdevBackend::new(&state.seat_name())?;

    // Initialize libinput
    let mut libinput_context = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(
        state.udev_data.as_ref().unwrap().lock().session.clone().into(),
    );
    libinput_context.udev_assign_seat(&state.seat_name()).unwrap();
    let libinput_backend = LibinputInputBackend::new(libinput_context.clone());

    // Insert session notifier
    let mut libinput_context_clone = libinput_context.clone();
    let udev_data_clone = state.udev_data.clone();
    event_loop.handle().insert_source(notifier, move |event, _, _| {
        match event {
            SessionEvent::PauseSession => {
                libinput_context_clone.suspend();
                info!("Pausing session");
            }
            SessionEvent::ActivateSession => {
                info!("Resuming session");
                if let Err(err) = libinput_context_clone.resume() {
                    error!("Failed to resume libinput: {:?}", err);
                }
            }
        }
    })?;

    // Insert libinput backend
    event_loop.handle().insert_source(libinput_backend, move |event, _, data| {
        let dh = data.udev_data.as_ref().unwrap().lock().dh.clone();
        if let InputEvent::DeviceAdded { device } = &event {
            if device.has_capability(DeviceCapability::Keyboard) {
                if let Some(led_state) = data.seat.get_keyboard().map(|k| k.led_state()) {
                    device.clone().led_update(led_state.into());
                }
                data.udev_data.as_ref().unwrap().lock().keyboards.push(device.clone());
            } else if let InputEvent::DeviceRemoved { ref device } = event
                && device.has_capability(DeviceCapability::Keyboard)
            {
                data.udev_data.as_ref().unwrap().lock().keyboards.retain(|item| item != device);
            }
            data.process_input_event(event);
        }
    })?;

    // Insert udev backend
    event_loop.handle().insert_source(udev_backend, move |event, _, data| {
        match event {
            UdevEvent::Added { device_id, path } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    if let Err(err) = data.device_added_udev(node, &path) {
                        error!("Skipping device {}: {:?}", device_id, err);
                    }
                }
            }
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    data.device_changed_udev(node);
                }
            }
            UdevEvent::Removed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    data.device_removed_udev(node);
                }
            }
        }
    })?;

    // Initialize Dmabuf support
    {
        let mut udev_data = state.udev_data.as_ref().unwrap().lock();
        let renderer = udev_data.gpus.single_renderer(&primary_gpu).unwrap();
        let dmabuf_formats = renderer.dmabuf_formats();
        let default_feedback = DmabufFeedbackBuilder::new(primary_gpu.dev_id(), dmabuf_formats)
            .build()
            .unwrap();
        let mut dmabuf_state = DmabufState::new();
        let global = dmabuf_state
            .create_global_with_default_feedback::<SparkleState>(&display_handle_for_dmabuf, &default_feedback);
        udev_data.dmabuf_state = Some((dmabuf_state, global));
    }

    // Start XWayland if enabled
    #[cfg(feature = "xwayland")]
    state.start_xwayland();

    info!("Entering udev main loop (stub)");

    // Main event loop - just run the loop without actual rendering
    while state.running.load(Ordering::SeqCst) {
        let result = event_loop.dispatch(Some(Duration::from_millis(16)), &mut state);
        if result.is_err() {
            state.running.store(false, Ordering::SeqCst);
        } else {
            state.space.refresh();
            state.popups.cleanup();
            display_handle_for_flush.flush_clients()?;
        }
    }

    Ok(())
}

// Per-GPU backend data
struct BackendData {
    surfaces: HashMap<crtc::Handle, SurfaceData>,
    non_desktop_connectors: Vec<(connector::Handle, crtc::Handle)>,
    leasing_global: Option<DrmLeaseState>,
    active_leases: Vec<DrmLease>,
    drm_output_manager: DrmOutputManager<
        GbmAllocator<DrmDeviceFd>,
        GbmFramebufferExporter<DrmDeviceFd>,
        Option<OutputPresentationFeedback>,
        DrmDeviceFd,
    >,
    render_node: Option<DrmNode>,
    registration_token: RegistrationToken,
}

// Per-output surface data
struct SurfaceData {
    dh: DisplayHandle,
    device_id: DrmNode,
    render_node: Option<DrmNode>,
    output: Output,
    global: Option<GlobalId>,
    drm_output: DrmOutput<
        GbmAllocator<DrmDeviceFd>,
        GbmFramebufferExporter<DrmDeviceFd>,
        Option<OutputPresentationFeedback>,
        DrmDeviceFd,
    >,
    disable_direct_scanout: bool,
    dmabuf_feedback: Option<SurfaceDmabufFeedback>,
    last_presentation_time: Option<Time<Monotonic>>,
    vblank_throttle_timer: Option<RegistrationToken>,
}

// DMABUF feedback for a surface
#[derive(Debug, Clone)]
pub struct SurfaceDmabufFeedback {
    pub render_feedback: smithay::wayland::dmabuf::DmabufFeedback,
    pub scanout_feedback: smithay::wayland::dmabuf::DmabufFeedback,
}

// Device add errors
#[derive(Debug, thiserror::Error)]
enum DeviceAddError {
    #[error("Failed to open device using libseat: {0}")]
    DeviceOpen(libseat::Error),
    #[error("Failed to initialize drm device: {0}")]
    DrmDevice(DrmError),
    #[error("Failed to initialize gbm device: {0}")]
    GbmDevice(std::io::Error),
    #[error("Failed to access drm node: {0}")]
    DrmNode(CreateDrmNodeError),
    #[error("Failed to add device to GpuManager: {0}")]
    AddNode(egl::Error),
    #[error("The device has no render node")]
    NoRenderNode,
    #[error("Primary GPU is missing")]
    PrimaryGpuMissing,
}

// SparkleState extensions for udev backend
impl SparkleState {
    /// Create a new SparkleState for udev backend
    pub fn new_udev(
        config: crate::config::luau::Config,
        event_loop: &mut EventLoop<SparkleState>,
        display: Display<SparkleState>,
        udev_data: UdevBackendData,
        loop_signal: LoopSignal,
    ) -> anyhow::Result<Self> {
        let start_time = Instant::now();
        let dh = display.handle();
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
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "seat0");

        // Add keyboard
        seat.add_keyboard(Default::default(), 200, 25)?;

        // Add pointer
        seat.add_pointer();

        let space = Space::default();

        // Setup wayland listener
        let socket_name = Self::init_wayland_listener(display, event_loop)?;

        let damage_tracker = OutputDamageTracker::new((1920, 1080), 1.0, Transform::Normal);

        let layout_mode = config.layout_mode;
        let layout_engine = crate::layout::create_layout(layout_mode);

        Ok(Self {
            start_time: Instant::now(),
            socket_name: String::new(),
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

            config: crate::config::luau::Config::default(),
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
            udev_data: Some(Arc::new(Mutex::new(udev_data))),
            running: Arc::new(AtomicBool::new(true)),
            clock: Clock::new(),
        })
    }

    /// Add a DRM device - stub
    fn device_added_udev(&mut self, _node: DrmNode, _path: &Path) -> Result<(), DeviceAddError> {
        Ok(())
    }

    /// Handle DRM device change (connector connect/disconnect)
    fn device_changed_udev(&mut self, _node: DrmNode) {
        // Stub
    }

    /// Remove DRM device - stub
    fn device_removed_udev(&mut self, _node: DrmNode) {
        // Stub
    }

    /// Frame finish callback (vblank) - stub
    fn frame_finish_udev(&mut self, _dev_id: DrmNode, _crtc: crtc::Handle, _metadata: &mut Option<DrmEventMetadata>) {
        // Stub
    }

    /// Render a specific surface - stub
    fn render_udev(&mut self, _node: DrmNode, _crtc: Option<crtc::Handle>, _frame_target: Time<Monotonic>) {
        // Stub
    }
}