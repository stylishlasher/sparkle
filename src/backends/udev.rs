// Bare-metal TTY backend using udev, DRM, GBM, and libseat
// Minimal working version for compilation

use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Mutex, Once, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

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
        calloop::{
            EventLoop, RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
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
use tracing::{debug, error, info, trace, warn};

use crate::state::SparkleState;
use crate::layout::WorkspaceLayout;
use smithay::input::{Seat, SeatState};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::utils::Clock;
use smithay::wayland::compositor::{CompositorState, CompositorClientState, with_states};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::wlr_layer::{Layer, LayerSurface, WlrLayerShellHandler, WlrLayerShellState};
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
            for backend in self.backends.values_mut() {
                for surface in backend.surfaces.values_mut() {
                    surface.drm_output.set_debug_flags(flags);
                }
            }
        }
    }

    pub fn debug_flags(&self) -> DebugFlags {
        self.debug_flags
    }
}

impl DmabufHandler for SparkleState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        let udev_data = self.udev_data.as_mut().unwrap().lock().unwrap();
        &mut udev_data.dmabuf_state.as_mut().unwrap().0
    }

    fn dmabuf_imported(&mut self, _global: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        let mut udev_data = self.udev_data.as_mut().unwrap().lock().unwrap();
        if udev_data
            .gpus
            .single_renderer(&udev_data.primary_gpu)
            .and_then(|mut renderer| renderer.import_dmabuf(&dmabuf, None))
            .is_ok()
        {
            if dmabuf.node().is_none() {
                dmabuf.set_node(udev_data.primary_gpu);
            }
            let _ = notifier.successful::<SparkleState>();
        } else {
            notifier.failed();
        }
    }
}

pub fn run_udev_backend(config: crate::config::luau::Config) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop = EventLoop::try_new()?;
    let display = Display::new()?;
    let display_handle = display.handle();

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

    // Create initial state
    let udev_data = UdevBackendData {
        dh: display_handle.clone(),
        dmabuf_state: None,
        syncobj_state: None,
        session: session.clone(),
        primary_gpu,
        gpus,
        backends: HashMap::new(),
        debug_flags: DebugFlags::empty(),
        keyboards: Vec::new(),
    };

    let mut state = SparkleState::new_udev(config.clone(), &mut event_loop, display, udev_data)?;

    // Execute autostart
    crate::config::luau::execute_autostart(&config);

    // Initialize udev backend
    let udev_backend = UdevBackend::new(&state.seat_name())?;

    // Initialize libinput
    let session = state.udev_data.as_ref().unwrap().lock().unwrap().session.clone();
    let mut libinput_context = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(
        session.into(),
    );
    libinput_context.udev_assign_seat(&state.seat_name()).unwrap();
    let libinput_backend = LibinputInputBackend::new(libinput_context.clone());

    // Insert session notifier
    let libinput_context_clone = libinput_context.clone();
    let udev_data_clone = state.udev_data.clone();
    let handle = event_loop.handle();
    event_loop.handle().insert_source(notifier, move |event, _, _| {
        match event {
            SessionEvent::PauseSession => {
                libinput_context_clone.suspend();
                info!("Pausing session");
                if let Some(udev_data) = &udev_data_clone {
                    for backend in udev_data.lock().unwrap().backends.values_mut() {
                        backend.drm_output_manager.pause();
                    }
                }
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
        let dh = state.udev_data.as_ref().unwrap().lock().unwrap().dh.clone();
        if let InputEvent::DeviceAdded { device } = &event {
            if device.has_capability(DeviceCapability::Keyboard) {
                if let Some(led_state) = state.seat.get_keyboard().map(|k| k.led_state()) {
                    device.led_update(led_state.into());
                }
                state.udev_data.as_ref().unwrap().lock().unwrap().keyboards.push(device.clone());
            }
        } else if let InputEvent::DeviceRemoved { ref device } = event
            && device.has_capability(DeviceCapability::Keyboard)
        {
            state.udev_data.as_ref().unwrap().lock().unwrap().keyboards.retain(|item| item != device);
        }
        state.process_input_event(event)
    })?;

    // Insert udev backend
    event_loop.handle().insert_source(udev_backend, move |event, _, data| {
        match event {
            UdevEvent::Added { device_id, path } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    if let Err(err) = state.device_added_udev(node, &path) {
                        error!("Skipping device {}: {:?}", device_id, err);
                    }
                }
            }
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    state.device_changed_udev(node);
                }
            }
            UdevEvent::Removed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    state.device_removed_udev(node);
                }
            }
        }
    })?;

    // Initialize Dmabuf support
    let renderer = state
        .udev_data
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .gpus
        .single_renderer(&primary_gpu)
        .unwrap();
    let dmabuf_formats = renderer.dmabuf_formats();
    let default_feedback = DmabufFeedbackBuilder::new(primary_gpu.dev_id(), dmabuf_formats)
        .build()
        .unwrap();
    let mut dmabuf_state = DmabufState::new();
    let global = dmabuf_state
        .create_global_with_default_feedback::<SparkleState>(&display_handle, &default_feedback);
    state.udev_data.as_ref().unwrap().lock().unwrap().dmabuf_state = Some((dmabuf_state, global));

    // Initialize syncobj if supported (disabled for now - requires DrmSyncobjHandler impl)
    // if let Some(primary_node) = state
    //     .udev_data
    //     .as_ref()
    //     .unwrap()
    //     .lock()
    //     .unwrap()
    //     .primary_gpu
    //     .node_with_type(NodeType::Primary)
    //     .and_then(|x| x.ok())
    //     && let Some(backend) = state.udev_data.as_ref().unwrap().lock().unwrap().backends.get(&primary_node)
    // {
    //     let import_device = backend.drm_output_manager.device().device_fd().clone();
    //     if supports_syncobj_eventfd(&import_device) {
    //         let syncobj_state = DrmSyncobjState::new::<SparkleState>(&display_handle, import_device);
    //         state.udev_data.as_ref().unwrap().lock().unwrap().syncobj_state = Some(syncobj_state);
    //     }
    // }

    // Start XWayland if enabled
    #[cfg(feature = "xwayland")]
    state.start_xwayland();

    info!("Entering udev main loop");

    // Main event loop
    while state.running.load(Ordering::SeqCst) {
        let result = event_loop.dispatch(Some(Duration::from_millis(16)), &mut state);
        if result.is_err() {
            state.running.store(false, Ordering::SeqCst);
        } else {
            state.space.refresh();
            state.popups.cleanup();
            display_handle.flush_clients()?;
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
    ) -> anyhow::Result<Self> {
        let start_time = Instant::now();
        let dh = display.handle();
        let loop_signal = event_loop.get_signal();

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
            start_time,
            socket_name,
            display_handle: dh,
            loop_signal,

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
            udev_data: Some(Arc::new(Mutex::new(udev_data))),
            running: Arc::new(AtomicBool::new(true)),
            clock: Clock::new(),
        })
    }

    /// Add a DRM device
    fn device_added_udev(&mut self, node: DrmNode, path: &Path) -> Result<(), DeviceAddError> {
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();

        // Open device via libseat
        let fd = udev_data
            .session
            .open(path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK)
            .map_err(DeviceAddError::DeviceOpen)?;

        let fd = DrmDeviceFd::new(DeviceFd::from(fd));
        let (drm, notifier) = DrmDevice::new(fd.clone(), true).map_err(DeviceAddError::DrmDevice)?;
        let gbm = GbmDevice::new(fd).map_err(DeviceAddError::GbmDevice)?;

        // Register DRM event source
        let registration_token = self.handle.insert_source(
            notifier,
            move |event, metadata, state: &mut SparkleState| match event {
                DrmEvent::VBlank(crtc) => {
                    state.frame_finish_udev(node, crtc, metadata);
                }
                DrmEvent::Error(error) => {
                    error!("DRM error: {:?}", error);
                }
            },
        ).unwrap();

        // Initialize GPU
        let mut try_initialize_gpu = || {
            let display = unsafe { EGLDisplay::new(gbm.clone()).map_err(DeviceAddError::AddNode)? };
            let egl_device = EGLDevice::device_for_display(&display).map_err(DeviceAddError::AddNode)?;

            if egl_device.is_software() {
                return Err(DeviceAddError::NoRenderNode);
            }

            let render_node = egl_device.try_get_render_node().ok().flatten().unwrap_or(node);
            let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
            udev_data
                .gpus
                .as_mut()
                .add_node(render_node, gbm.clone())
                .map_err(DeviceAddError::AddNode)?;

            Ok(render_node)
        };

        let render_node = try_initialize_gpu()
            .inspect_err(|err| warn!(?err, "failed to initialize gpu"))
            .ok();

        // Create allocator
        let allocator = render_node
            .is_some()
            .then(|| GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT))
            .or_else(|| {
                let udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
                udev_data
                    .backends
                    .get(&udev_data.primary_gpu)
                    .or_else(|| {
                        udev_data
                            .backends
                            .values()
                            .find(|backend| backend.render_node == Some(udev_data.primary_gpu))
                    })
                    .map(|backend| backend.drm_output_manager.allocator().clone())
            })
            .ok_or(DeviceAddError::PrimaryGpuMissing)?;

        let framebuffer_exporter = GbmFramebufferExporter::new(gbm.clone(), render_node.into());

        // Color formats
        let color_formats = if std::env::var("SPARKLE_DISABLE_10BIT").is_ok() {
            SUPPORTED_FORMATS_8BIT_ONLY
        } else {
            SUPPORTED_FORMATS
        };

        let mut renderer = {
            let udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
            udev_data
                .gpus
                .single_renderer(&render_node.unwrap_or(udev_data.primary_gpu))
                .unwrap()
        };

        let render_formats = renderer
            .as_mut()
            .egl_context()
            .dmabuf_render_formats()
            .iter()
            .filter(|format| render_node.is_some() || format.modifier == Modifier::Linear)
            .copied()
            .collect::<FormatSet>();

        // Create DRM output manager
        let drm_output_manager = DrmOutputManager::new(
            drm,
            allocator,
            framebuffer_exporter,
            Some(gbm),
            color_formats.iter().copied(),
            render_formats,
        );

        // Store backend data
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        udev_data.backends.insert(
            node,
            BackendData {
                registration_token,
                drm_output_manager,
                non_desktop_connectors: Vec::new(),
                render_node,
                surfaces: HashMap::new(),
                leasing_global: DrmLeaseState::new::<SparkleState>(&self.display_handle, &node)
                    .inspect_err(|err| warn!(?err, "Failed to initialize drm lease global for: {}", node))
                    .ok(),
                active_leases: Vec::new(),
            },
        );

        // Scan connectors - simplified without scanner
        drop(udev_data);
        self.device_changed_udev(node);

        Ok(())
    }

    /// Handle DRM device change (connector connect/disconnect)
    fn device_changed_udev(&mut self, node: DrmNode) {
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        let device = match udev_data.backends.get_mut(&node) {
            Some(device) => device,
            None => return,
        };

        // Simplified - just check for connector changes via DRM
        let drm_device = device.drm_output_manager.device();
        let connectors = drm_device.connectors();
        
        for conn in connectors {
            let info = match drm_device.get_connector(conn) {
                Ok(info) => info,
                Err(_) => continue,
            };
            
            if info.state() == connector::State::Connected {
                // Check if we already have this connector
                let crtc = match info.current_crtc() {
                    Some(crtc) => crtc,
                    None => continue,
                };
                
                let udev_output_id = UdevOutputId {
                    device_id: node,
                    crtc,
                };
                
                if self.space.outputs().find(|o| o.user_data().get::<UdevOutputId>() == Some(&udev_output_id)).is_none() {
                    // New connector - try to set it up
                    self.setup_connector(node, conn, crtc, info);
                }
            }
        }
    }

    fn setup_connector(&mut self, node: DrmNode, connector: connector::Info, crtc: crtc::Handle, info: connector::Info) {
        let udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        let device = match udev_data.backends.get_mut(&node) {
            Some(device) => device,
            None => return,
        };

        let render_node = device.render_node.unwrap_or(udev_data.primary_gpu);
        let mut renderer = udev_data.gpus.single_renderer(&render_node).unwrap();

        let output_name = format!("{}-{}", connector.interface().as_str(), connector.interface_id());
        info!(?crtc, "Setting up connector {}", output_name);

        let drm_device = device.drm_output_manager.device();

        // Check if non-desktop
        let non_desktop = drm_device
            .get_properties(connector.handle())
            .ok()
            .and_then(|props| {
                let (info, value) = props
                    .into_iter()
                    .find_map(|(handle, value)| {
                        let info = drm_device.get_property(handle).ok()?;
                        if info.name().to_str() == Ok("non-desktop") {
                            Some(info.value_type().convert_value(value).as_boolean())
                        } else {
                            None
                        }
                    })
                    .unwrap_or(false);
            })
            .unwrap_or(false);

        let make = "Unknown".into();
        let model = "Unknown".into();
        let serial_number = "Unknown".into();

        if non_desktop {
            info!("Connector {} is non-desktop, setting up for leasing", output_name);
            device.non_desktop_connectors.push((connector.handle(), crtc));
            if let Some(lease_state) = device.leasing_global.as_mut() {
                lease_state.add_connector::<SparkleState>(
                    connector.handle(),
                    output_name,
                    format!("{} {}", make, model),
                );
            }
        } else {
            let mode_id = connector
                .modes()
                .iter()
                .position(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
                .unwrap_or(0);

            let drm_mode = connector.modes()[mode_id];
            let wl_mode = WlMode::from(drm_mode);

            let (phys_w, phys_h) = connector.size().unwrap_or((0, 0));
            let output = Output::new(
                output_name.clone(),
                PhysicalProperties {
                    size: (phys_w as i32, phys_h as i32).into(),
                    subpixel: connector.subpixel().into(),
                    make,
                    model,
                    serial_number,
                },
            );
            let global = output.create_global::<SparkleState>(&self.display_handle);

            // Position output horizontally next to existing outputs
            let x = self
                .space
                .outputs()
                .fold(0, |acc, o| acc + self.space.output_geometry(o).unwrap().size.w);
            let position = (x, 0).into();

            output.set_preferred(wl_mode);
            output.change_current_state(Some(wl_mode), None, None, Some(position));
            self.space.map_output(&output, position);

            output.user_data().insert_if_missing(|| UdevOutputId {
                crtc,
                device_id: node,
            });

            // Initialize DRM output
            let mut planes = match drm_device.planes(&crtc) {
                Ok(planes) => planes,
                Err(err) => {
                    warn!("Failed to query crtc planes: {}", err);
                    return;
                }
            };

            // Disable overlays on NVIDIA
            if let Ok(driver) = drm_device.get_driver() {
                let name = driver.name().to_string_lossy().to_lowercase();
                if name.contains("nvidia") || driver.description().to_string_lossy().to_lowercase().contains("nvidia") {
                    planes.overlay = vec![];
                }
            }

            let disable_direct_scanout = std::env::var("SPARKLE_DISABLE_DIRECT_SCANOUT").is_ok();

            let drm_output = match device
                .drm_output_manager
                .lock()
                .initialize_output::<_, DrmOutputRenderElements>(
                    crtc,
                    drm_mode,
                    &[connector.handle()],
                    &output,
                    Some(planes),
                    &mut renderer,
                    &DrmOutputRenderElements::default(),
                ) {
                Ok(drm_output) => drm_output,
                Err(err) => {
                    warn!("Failed to initialize drm output: {}", err);
                    return;
                }
            };

            let dmabuf_feedback = drm_output.with_compositor(|compositor| {
                compositor.set_debug_flags(udev_data.debug_flags);
                get_surface_dmabuf_feedback(
                    udev_data.primary_gpu,
                    device.render_node,
                    node,
                    &mut udev_data.gpus,
                    compositor.surface(),
                )
            });

            let surface = SurfaceData {
                dh: self.display_handle.clone(),
                device_id: node,
                render_node: device.render_node,
                output,
                global: Some(global),
                drm_output,
                disable_direct_scanout,
                dmabuf_feedback,
                last_presentation_time: None,
                vblank_throttle_timer: None,
            };

            drop(udev_data);
            let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
            if let Some(device) = udev_data.backends.get_mut(&node) {
                device.surfaces.insert(crtc, surface);
            }

            // Start rendering
            self.handle.insert_idle(move |state| {
                state.render_udev(node, Some(crtc), state.clock.now());
            });
        }
    }

    /// Remove DRM device
    fn device_removed_udev(&mut self, node: DrmNode) {
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        let device = match udev_data.backends.get_mut(&node) {
            Some(device) => device,
            None => return,
        };

        let crtcs: Vec<_> = device
            .drm_output_manager
            .device()
            .crtcs()
            .map(|crtc| crtc)
            .collect();

        for crtc in crtcs {
            if let Some(surface) = device.surfaces.remove(&crtc) {
                self.space.unmap_output(&surface.output);
            }
        }
        self.space.refresh();

        if let Some(mut backend_data) = udev_data.backends.remove(&node) {
            if let Some(mut leasing_global) = backend_data.leasing_global.take() {
                leasing_global.disable_global::<SparkleState>();
            }

            if let Some(render_node) = backend_data.render_node {
                udev_data.gpus.as_mut().remove_node(&render_node);
            }

            self.handle.remove(backend_data.registration_token);
        }
    }

    /// Frame finish callback (vblank)
    fn frame_finish_udev(&mut self, dev_id: DrmNode, crtc: crtc::Handle, metadata: &mut Option<DrmEventMetadata>) {
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        let device_backend = match udev_data.backends.get_mut(&dev_id) {
            Some(backend) => backend,
            None => {
                error!("Frame finish on non-existent backend {}", dev_id);
                return;
            }
        };

        let surface = match device_backend.surfaces.get_mut(&crtc) {
            Some(surface) => surface,
            None => {
                error!("Frame finish on non-existent crtc {:?}", crtc);
                return;
            }
        };

        if let Some(timer_token) = surface.vblank_throttle_timer.take() {
            self.handle.remove(timer_token);
        }

        let output = match self.space.outputs().find(|o| {
            o.user_data().get::<UdevOutputId>() == Some(&UdevOutputId {
                device_id: surface.device_id,
                crtc,
            })
        }) {
            Some(output) => output.clone(),
            None => return,
        };

        let frame_duration = match output.current_mode().map(|mode| Duration::from_secs_f64(1_000f64 / mode.refresh as f64)) {
            Some(d) => d,
            None => return,
        };

        let tp = metadata.as_ref().and_then(|metadata| match metadata.time {
            DrmEventTime::Monotonic(tp) => (!tp.is_zero()).then_some(tp),
            DrmEventTime::Realtime(_) => None,
        });

        let seq = metadata.as_ref().map(|metadata| metadata.sequence).unwrap_or(0);

        let (clock, flags) = if let Some(tp) = tp {
            (
                tp.into(),
                wp_presentation_feedback::Kind::Vsync
                    | wp_presentation_feedback::Kind::HwClock
                    | wp_presentation_feedback::Kind::HwCompletion,
            )
        } else {
            (self.clock.now(), wp_presentation_feedback::Kind::Vsync)
        };

        let vblank_remaining_time = surface.last_presentation_time.map(|last_presentation_time| {
            frame_duration.saturating_sub(Time::elapsed(&last_presentation_time, clock))
        });

        if let Some(vblank_remaining_time) = vblank_remaining_time
            && vblank_remaining_time > frame_duration / 2
        {
            static WARN_ONCE: Once = Once::new();
            WARN_ONCE.call_once(|| {
                warn!("Display running faster than expected, throttling vblanks and disabling HwClock");
            });
            let throttled_time = tp.map(|tp| tp.saturating_add(vblank_remaining_time)).unwrap_or(Duration::ZERO);
            let throttled_metadata = DrmEventMetadata {
                sequence: seq,
                time: DrmEventTime::Monotonic(throttled_time),
            };
            let timer_token = self.handle.insert_source(Timer::from_duration(vblank_remaining_time), move |_, _, state| {
                state.frame_finish_udev(dev_id, crtc, &mut Some(throttled_metadata));
                TimeoutAction::Drop
            }).expect("failed to register vblank throttle timer");
            surface.vblank_throttle_timer = Some(timer_token);
            return;
        }
        surface.last_presentation_time = Some(clock);

        let submit_result = surface
            .drm_output
            .frame_submitted()
            .map_err(Into::<SwapBuffersError>::into);

        let schedule_render = match submit_result {
            Ok(user_data) => {
                if let Some(mut feedback) = user_data.flatten() {
                    feedback.presented(clock, Refresh::fixed(frame_duration), seq as u64, flags);
                }
                true
            }
            Err(err) => {
                warn!("Error during rendering: {:?}", err);
                match err {
                    SwapBuffersError::AlreadySwapped => true,
                    SwapBuffersError::TemporaryFailure(err)
                        if matches!(err.downcast_ref::<DrmError>(), Some(&DrmError::DeviceInactive)) => false,
                    SwapBuffersError::TemporaryFailure(err) => matches!(
                        err.downcast_ref::<DrmError>(),
                        Some(DrmError::Access(DrmAccessError { source, .. })) if source.kind() == io::ErrorKind::PermissionDenied
                    ),
                    SwapBuffersError::ContextLost(err) => panic!("Rendering loop lost: {err}"),
                }
            }
        };

        if schedule_render {
            let next_frame_target = clock + frame_duration;

            let render_node = surface.render_node.unwrap_or(udev_data.primary_gpu);
            let needs_copy = render_node != udev_data.primary_gpu;

            let timer = if needs_copy {
                Timer::immediate()
            } else {
                let repaint_delay = Duration::from_secs_f64(frame_duration.as_secs_f64() * 0.6f64);
                Timer::from_duration(repaint_delay)
            };

            self.handle.insert_source(timer, move |_, _, state| {
                state.render_udev(dev_id, Some(crtc), next_frame_target);
                TimeoutAction::Drop
            }).expect("failed to schedule frame timer");
        }
    }

    /// Render a specific surface
    fn render_udev(&mut self, node: DrmNode, crtc: Option<crtc::Handle>, frame_target: Time<Monotonic>) {
        let mut udev_data = self.udev_data.as_ref().unwrap().lock().unwrap();
        let device_backend = match udev_data.backends.get_mut(&node) {
            Some(backend) => backend,
            None => {
                error!("Render on non-existent backend {}", node);
                return;
            }
        };

        if let Some(crtc) = crtc {
            self.render_surface_udev(node, crtc, frame_target, device_backend, &mut udev_data);
        } else {
            let crtcs: Vec<_> = device_backend.surfaces.keys().cloned().collect();
            for crtc in crtcs {
                self.render_surface_udev(node, crtc, frame_target, device_backend, &mut udev_data);
            }
        }
    }

    /// Render a single surface
    fn render_surface_udev(
        &mut self,
        node: DrmNode,
        crtc: crtc::Handle,
        frame_target: Time<Monotonic>,
        device_backend: &mut BackendData,
        udev_data: &mut UdevBackendData,
    ) {
        let surface = match device_backend.surfaces.get_mut(&crtc) {
            Some(surface) => surface,
            None => return,
        };

        // Regular composition
        let render_node = device_backend.render_node.unwrap_or(udev_data.primary_gpu);
        let mut renderer = udev_data.gpus.single_renderer(&render_node).unwrap();

        let damage = surface.drm_output.render::<_, DrmOutputRenderElements>(
            &mut renderer,
            frame_target,
            &DrmOutputRenderElements::default(),
            &self.space,
            &self.popups,
        );

        if let Err(err) = damage {
            warn!("Render error: {:?}", err);
        }
    }
// Helper function for dmabuf feedback
fn get_surface_dmabuf_feedback(
    primary_gpu: DrmNode,
    render_node: Option<DrmNode>,
    scanout_node: DrmNode,
    gpus: &mut GpuManager<GbmGlesBackend<GlesRenderer, DrmDeviceFd>>,
    surface: &DrmSurface,
) -> Option<SurfaceDmabufFeedback> {
    let primary_formats = gpus.single_renderer(&primary_gpu).ok()?.dmabuf_formats();
    let render_formats = if let Some(render_node) = render_node {
        gpus.single_renderer(&render_node).ok()?.dmabuf_formats()
    } else {
        FormatSet::default()
    };

    let all_render_formats = primary_formats
        .iter()
        .chain(render_formats.iter())
        .copied()
        .collect::<FormatSet>();

    let planes = surface.planes().clone();

    let planes_formats = surface
        .plane_info()
        .formats
        .iter()
        .copied()
        .chain(planes.overlay.into_iter().flat_map(|p| p.formats))
        .collect::<FormatSet>()
        .intersection(&all_render_formats)
        .copied()
        .collect::<FormatSet>();

    let builder = DmabufFeedbackBuilder::new(primary_gpu.dev_id(), primary_formats);
    let render_feedback = if let Some(render_node) = render_node {
        builder
            .clone()
            .add_preference_tranche(
                render_node.dev_id(),
                zwp_linux_dmabuf_feedback_v1::TrancheFlags::Sampling,
                render_formats.clone(),
                3u32..=6,
            )
            .build()
            .unwrap()
    } else {
        builder.clone().build().unwrap()
    };

    let scanout_feedback = builder
        .add_preference_tranche(
            surface.device_fd().dev_id().unwrap(),
            zwp_linux_dmabuf_feedback_v1::TrancheFlags::Scanout,
            planes_formats,
            4u32..=6,
        )
        .add_preference_tranche(
            scanout_node.dev_id(),
            zwp_linux_dmabuf_feedback_v1::TrancheFlags::Sampling,
            render_formats,
            4u32..=6,
        )
        .build()
        .unwrap();

    Some(SurfaceDmabufFeedback {
        render_feedback,
        scanout_feedback,
    })
}
}