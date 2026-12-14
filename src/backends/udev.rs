// Bare-metal TTY backend using udev, DRM, GBM, libinput and libseat.
// The backend follows the device initialization and vblank-driven rendering
// strategy used by Smithay's Anvil compositor, adapted to Sparkle's layout
// engine and protocol state.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use std::ptr;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::input::SeatState;
use smithay::utils::Clock;

use smithay::{
    backend::{
        allocator::{
            format::FormatSet, Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            CreateDrmNodeError, DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmEventMetadata,
            DrmNode, NodeType,
            compositor::FrameFlags,
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDevice, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            Color32F, ImportAll, ImportDma, ImportDmaWl, ImportEgl, ImportMem, ImportMemWl, Renderer, RendererSuper, Texture,
            utils::CommitCounter,
            element::{
                AsRenderElements, Element, Id, Kind, RenderElement, UnderlyingStorage,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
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
        Space,
        space::{SpaceRenderElements, space_render_elements},
        utils::OutputPresentationFeedback,
    },
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        drm::{
            Device as _,
            control::{Device, ModeTypeFlags, connector, crtc},
        },
        input::{DeviceCapability, Libinput},
        rustix::fs::OFlags,
        wayland_server::{Display, DisplayHandle, backend::GlobalId},
    },
    utils::{DeviceFd, Monotonic, Physical, Point, Scale, Time, Transform},
    wayland::{
        compositor,
        dmabuf::{
            DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
        },
    },
};

use smithay_drm_extras::drm_scanner::{DrmScanEvent, DrmScanner};

use smithay::reexports::calloop::{
    EventLoop, LoopHandle, LoopSignal, RegistrationToken, timer::{TimeoutAction, Timer},
};

use tracing::{debug, error, info, warn};

use crate::cursor::Cursor;
use crate::layout::WorkspaceLayout;
use crate::state::SparkleState;
use smithay::input::Seat;
use smithay::wayland::compositor::CompositorState;
use smithay::wayland::foreign_toplevel_list::ForeignToplevelListState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shell::wlr_layer::WlrLayerShellState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;

// Supported DRM formats (10-bit preferred, fallback to 8-bit).
const SUPPORTED_FORMATS: &[Fourcc] = &[
    Fourcc::Abgr2101010,
    Fourcc::Argb2101010,
    Fourcc::Abgr8888,
    Fourcc::Argb8888,
];
const SUPPORTED_FORMATS_8BIT_ONLY: &[Fourcc] = &[Fourcc::Abgr8888, Fourcc::Argb8888];

type UdevDrmOutput = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<OutputPresentationFeedback>,
    DrmDeviceFd,
>;

type UdevDrmOutputManager = DrmOutputManager<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<OutputPresentationFeedback>,
    DrmDeviceFd,
>;

type UdevRenderer<'a> = MultiRenderer<
    'a,
    'a,
    GbmGlesBackend<GlesRenderer, DrmDeviceFd>,
    GbmGlesBackend<GlesRenderer, DrmDeviceFd>,
>;

pub enum UdevPointerRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
    <R as RendererSuper>::TextureId: 'static,
{
    Surface(WaylandSurfaceRenderElement<R>),
    Memory(MemoryRenderBufferRenderElement<R>),
}

pub enum UdevOutputRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
    <R as RendererSuper>::TextureId: 'static,
{
    Space(SpaceRenderElements<R, WaylandSurfaceRenderElement<R>>),
    Pointer(UdevPointerRenderElements<R>),
}

impl<R> From<WaylandSurfaceRenderElement<R>> for UdevPointerRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn from(element: WaylandSurfaceRenderElement<R>) -> Self {
        Self::Surface(element)
    }
}

impl<R> From<MemoryRenderBufferRenderElement<R>> for UdevPointerRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn from(element: MemoryRenderBufferRenderElement<R>) -> Self {
        Self::Memory(element)
    }
}

impl<R> From<SpaceRenderElements<R, WaylandSurfaceRenderElement<R>>> for UdevOutputRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn from(element: SpaceRenderElements<R, WaylandSurfaceRenderElement<R>>) -> Self {
        Self::Space(element)
    }
}

impl<R> From<UdevPointerRenderElements<R>> for UdevOutputRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn from(element: UdevPointerRenderElements<R>) -> Self {
        Self::Pointer(element)
    }
}

impl<R> Element for UdevPointerRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn id(&self) -> &Id {
        match self {
            Self::Surface(element) => element.id(),
            Self::Memory(element) => element.id(),
        }
    }

    fn current_commit(&self) -> CommitCounter {
        match self {
            Self::Surface(element) => element.current_commit(),
            Self::Memory(element) => element.current_commit(),
        }
    }

    fn src(&self) -> smithay::utils::Rectangle<f64, smithay::utils::Buffer> {
        match self {
            Self::Surface(element) => element.src(),
            Self::Memory(element) => element.src(),
        }
    }

    fn geometry(&self, scale: Scale<f64>) -> smithay::utils::Rectangle<i32, Physical> {
        match self {
            Self::Surface(element) => element.geometry(scale),
            Self::Memory(element) => element.geometry(scale),
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Surface(element) => element.kind(),
            Self::Memory(element) => element.kind(),
        }
    }
}

impl<R> RenderElement<R> for UdevPointerRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: smithay::utils::Rectangle<f64, smithay::utils::Buffer>,
        dst: smithay::utils::Rectangle<i32, Physical>,
        damage: &[smithay::utils::Rectangle<i32, Physical>],
        opaque_regions: &[smithay::utils::Rectangle<i32, Physical>],
        cache: Option<&smithay::utils::user_data::UserDataMap>,
    ) -> Result<(), R::Error> {
        match self {
            Self::Surface(element) => element.draw(frame, src, dst, damage, opaque_regions, cache),
            Self::Memory(element) => element.draw(frame, src, dst, damage, opaque_regions, cache),
        }
    }

    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        match self {
            Self::Surface(element) => element.underlying_storage(renderer),
            Self::Memory(element) => element.underlying_storage(renderer),
        }
    }
}

impl<R> Element for UdevOutputRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn id(&self) -> &Id {
        match self {
            Self::Space(element) => element.id(),
            Self::Pointer(element) => element.id(),
        }
    }

    fn current_commit(&self) -> CommitCounter {
        match self {
            Self::Space(element) => element.current_commit(),
            Self::Pointer(element) => element.current_commit(),
        }
    }

    fn src(&self) -> smithay::utils::Rectangle<f64, smithay::utils::Buffer> {
        match self {
            Self::Space(element) => element.src(),
            Self::Pointer(element) => element.src(),
        }
    }

    fn geometry(&self, scale: Scale<f64>) -> smithay::utils::Rectangle<i32, Physical> {
        match self {
            Self::Space(element) => element.geometry(scale),
            Self::Pointer(element) => element.geometry(scale),
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Space(element) => element.kind(),
            Self::Pointer(element) => element.kind(),
        }
    }
}

impl<R> RenderElement<R> for UdevOutputRenderElements<R>
where
    R: Renderer + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl,
    <R as RendererSuper>::TextureId: 'static,
{
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: smithay::utils::Rectangle<f64, smithay::utils::Buffer>,
        dst: smithay::utils::Rectangle<i32, Physical>,
        damage: &[smithay::utils::Rectangle<i32, Physical>],
        opaque_regions: &[smithay::utils::Rectangle<i32, Physical>],
        cache: Option<&smithay::utils::user_data::UserDataMap>,
    ) -> Result<(), R::Error> {
        match self {
            Self::Space(element) => element.draw(frame, src, dst, damage, opaque_regions, cache),
            Self::Pointer(element) => element.draw(frame, src, dst, damage, opaque_regions, cache),
        }
    }

    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        match self {
            Self::Space(element) => element.underlying_storage(renderer),
            Self::Pointer(element) => element.underlying_storage(renderer),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
struct UdevOutputId {
    device_id: DrmNode,
    crtc: crtc::Handle,
}

struct PointerElement {
    buffer: Option<MemoryRenderBuffer>,
    status: CursorImageStatus,
}

impl Default for PointerElement {
    fn default() -> Self {
        Self {
            buffer: None,
            status: CursorImageStatus::default_named(),
        }
    }
}

impl PointerElement {
    fn set_status(&mut self, status: CursorImageStatus) {
        self.status = status;
    }

    fn set_buffer(&mut self, buffer: MemoryRenderBuffer) {
        self.buffer = Some(buffer);
    }
}

impl<T: Texture + Clone + Send + 'static, R: Renderer<TextureId = T> + ImportAll + ImportMem + ImportMemWl + ImportDmaWl + ImportEgl>
    AsRenderElements<R> for PointerElement
{
    type RenderElement = UdevPointerRenderElements<R>;

    fn render_elements<E>(
        &self,
        renderer: &mut R,
        location: Point<i32, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<E>
    where
        E: From<Self::RenderElement>,
    {
        match &self.status {
            CursorImageStatus::Hidden => vec![],
            CursorImageStatus::Named(_) => {
                if let Some(buffer) = self.buffer.as_ref() {
                    vec![
                        E::from(UdevPointerRenderElements::from(
                            MemoryRenderBufferRenderElement::from_buffer(
                                renderer,
                                location.to_f64(),
                                buffer,
                                None,
                                None,
                                None,
                                smithay::backend::renderer::element::Kind::Cursor,
                            )
                            .expect("Lost system pointer buffer"),
                        )),
                    ]
                } else {
                    vec![]
                }
            }
            CursorImageStatus::Surface(surface) => {
                let pointer_elements: Vec<UdevPointerRenderElements<R>> =
                    render_elements_from_surface_tree(
                        renderer,
                        surface,
                        location,
                        scale,
                        alpha,
                        smithay::backend::renderer::element::Kind::Cursor,
                    );

                pointer_elements
                    .into_iter()
                    .map(E::from)
                    .collect()
            }
        }
    }
}

pub struct UdevBackendData {
    pub session: LibSeatSession,
    dh: DisplayHandle,
    dmabuf_state: Option<(DmabufState, DmabufGlobal)>,
    pub primary_gpu: DrmNode,
    gpus: GpuManager<GbmGlesBackend<GlesRenderer, DrmDeviceFd>>,
    backends: HashMap<DrmNode, BackendData>,
    pointer_image: Cursor,
    pointer_images: Vec<(xcursor::parser::Image, MemoryRenderBuffer)>,
    pointer_element: PointerElement,
    pub cursor_status: CursorImageStatus,
    keyboards: Vec<smithay::reexports::input::Device>,
}

impl DmabufHandler for SparkleState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        #[cfg(feature = "udev")]
        if let Some(udev_data) = self.udev_data.as_ref() {
            // The state lives inside the UdevBackendData behind a mutex, but
            // the Wayland protocol hands out a plain `&mut DmabufState`.
            // The event loop gives us exclusive access to SparkleState while
            // this method is running, and the backend data outlives the
            // returned reference, so the pointer remains valid.
            let state_ptr: *mut DmabufState = {
                let mut backend_data = udev_data.lock();
                match backend_data.dmabuf_state.as_mut() {
                    Some((state, _)) => state as *mut DmabufState,
                    None => ptr::null_mut(),
                }
            };

            if !state_ptr.is_null() {
                return unsafe { &mut *state_ptr };
            }
        }

        use std::sync::Mutex as StdMutex;
        static STUB: StdMutex<Option<Box<DmabufState>>> = StdMutex::new(None);
        let mut guard = STUB.lock().unwrap_or_else(|err| err.into_inner());
        if guard.is_none() {
            *guard = Some(Box::new(DmabufState::new()));
        }

        let state: &'static mut DmabufState = Box::leak(guard.take().unwrap());
        state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: smithay::backend::allocator::dmabuf::Dmabuf,
        notifier: ImportNotifier,
    ) {
        #[cfg(feature = "udev")]
        if let Some(udev_data) = self.udev_data.as_ref() {
            let mut backend_data = udev_data.lock();
            let imported = {
                let primary_gpu = backend_data.primary_gpu;
                backend_data
                    .gpus
                    .single_renderer(&primary_gpu)
                    .and_then(|mut renderer| renderer.import_dmabuf(&dmabuf, None))
            };

            if imported.is_ok() {
                if dmabuf.node().is_none() {
                    // A render-node-less dmabuf is reported by clients using the primary GPU.
                    // Make sure the client receives the primary node, as required by the protocol.
                    if let Some(node) = render_node_for(backend_data.primary_gpu) {
                        dmabuf.set_node(node);
                    } else {
                        dmabuf.set_node(backend_data.primary_gpu);
                    }
                }
                let _ = notifier.successful::<SparkleState>();
            } else {
                notifier.failed();
            }

            return;
        }

        #[cfg(not(feature = "udev"))]
        {
            let _ = notifier;
        }
    }
}

fn render_node_for(node: DrmNode) -> Option<DrmNode> {
    node.node_with_type(NodeType::Render).and_then(Result::ok)
}

fn render_node_for_path<P: AsRef<Path>>(path: P) -> Option<DrmNode> {
    DrmNode::from_path(path.as_ref())
        .ok()
        .and_then(render_node_for)
}

fn select_primary_gpu(session: &LibSeatSession) -> Option<DrmNode> {
    if let Ok(path) = std::env::var("SPARKLE_DRM_DEVICE") {
        return render_node_for_path(&path)
            .or_else(|| DrmNode::from_path(&path).ok());
    }

    if let Ok(Some(path)) = primary_gpu(session.seat()) {
        if let Ok(node) = DrmNode::from_path(&path) {
            if let Some(render_node) = render_node_for(node) {
                return Some(render_node);
            }
        }
        return DrmNode::from_path(path).ok();
    }

    all_gpus(session.seat()).ok().and_then(|paths| {
        paths.into_iter().find_map(|path| {
            DrmNode::from_path(&path)
                .ok()
                .and_then(render_node_for)
        })
    })
}

pub fn switch_virtual_terminal(state: &mut SparkleState, vt: i32) -> std::result::Result<(), String> {
    #[cfg(feature = "udev")]
    {
        if let Some(udev_data) = state.udev_data.as_ref() {
            let mut backend_data = udev_data.lock();
            return backend_data
                .session
                .change_vt(vt)
                .map_err(|err| format!("Failed to switch to VT {}: {:?}", vt, err));
        }
    }

    let _ = vt;
    Err("udev backend is not active".to_string())
}

pub fn run_udev_backend(
    config: crate::config::luau::Config,
    event_loop: &'static mut EventLoop<SparkleState>,
    exit_after: Option<u64>,
) -> Result<(), Box<dyn std::error::Error>> {
    let display = Display::new()?;

    // Initialize libseat session (works with seatd, elogind, logind).
    let (session, notifier) = match LibSeatSession::new() {
        Ok(ret) => ret,
        Err(err) => {
            error!("Could not initialize a session: {}", err);
            return Err(Box::new(err));
        }
    };
    info!("Session initialized with seat: {}", session.seat());

    let primary_gpu = match select_primary_gpu(&session) {
        Some(node) => {
            info!("Using {} as primary GPU", node);
            node
        }
        None => {
            error!("No accessible DRM GPU found for seat {}", session.seat());
            return Err("No accessible DRM GPU found".into());
        }
    };

    // Initialize multi-GPU renderer. Nodes are added after the udev device
    // enumeration below, matching Anvil's device initialization flow.
    let gpus = GpuManager::new(GbmGlesBackend::with_factory(|display| {
        let context = EGLContext::new_with_priority(display, ContextPriority::RealTime)?;
        let mut capabilities = unsafe { GlesRenderer::supported_capabilities(&context)? };
        if std::env::var("SPARKLE_GLES_DISABLE_INSTANCING").is_ok() {
            capabilities.retain(|capability| *capability != Capability::Instancing);
        }
        Ok(unsafe { GlesRenderer::with_capabilities(context, capabilities)? })
    }))?;

    let loop_signal = event_loop.get_signal();
    let display_handle = display.handle();
    let mut display_handle_for_flush = display_handle.clone();

    let udev_data = UdevBackendData {
        dh: display_handle,
        dmabuf_state: None,
        session: session.clone(),
        primary_gpu,
        gpus,
        backends: HashMap::new(),
        pointer_image: Cursor::load(),
        pointer_images: Vec::new(),
        pointer_element: PointerElement::default(),
        cursor_status: CursorImageStatus::default_named(),
        keyboards: Vec::new(),
    };

    let mut state = SparkleState::new_udev(config.clone(), event_loop, display, udev_data, loop_signal)?;

    // Export the Wayland socket before spawning autostart/terminal processes,
    // otherwise clients fail with "no compositor running".
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", &state.socket_name);
    }
    info!("Wayland socket: {}", state.socket_name);

    // Start the NDJSON IPC server on the event loop.
    let ipc_socket_path = crate::ipc::start_ipc_server(event_loop)?;
    info!("IPC socket: {:?}", ipc_socket_path);

    crate::config::luau::execute_autostart(&config);

    let udev_backend = UdevBackend::new(&state.seat_name())?;

    let mut libinput_context = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(
        session.clone().into(),
    );
    if libinput_context.udev_assign_seat(&state.seat_name()).is_err() {
        warn!("Failed to assign libinput seat");
    }
    let libinput_backend = LibinputInputBackend::new(libinput_context.clone());

    event_loop
        .handle()
        .insert_source(libinput_backend, move |event, _, data| {
            if let InputEvent::DeviceAdded { device } = &event {
                if device.has_capability(DeviceCapability::Keyboard) {
                    if let Some(led_state) = data.seat.get_keyboard().map(|keyboard| keyboard.led_state()) {
                        let mut device = device.clone();
                        device.led_update(led_state.into());
                    }
                    #[cfg(feature = "udev")]
                    if let Some(udev_data) = data.udev_data.as_ref() {
                        udev_data.lock().keyboards.push(device.clone());
                    }
                }
            } else if let InputEvent::DeviceRemoved { device } = &event
                && device.has_capability(DeviceCapability::Keyboard)
            {
                #[cfg(feature = "udev")]
                if let Some(udev_data) = data.udev_data.as_ref() {
                    udev_data.lock().keyboards.retain(|item| item != device);
                }
            }

            let pointer_moved = data.process_input_event(event);
            if pointer_moved {
                let surfaces = data
                    .udev_data
                    .as_ref()
                    .map(|udev_data| {
                        udev_data
                            .lock()
                            .backends
                            .iter()
                            .flat_map(|(node, backend)| {
                                backend
                                    .surfaces
                                    .keys()
                                    .map(|crtc| (*node, *crtc))
                                    .collect::<Vec<_>>()
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();

                for (node, crtc) in surfaces {
                    data.schedule_render(node, Some(crtc), Duration::from_millis(0));
                }
            }
        })?;

    let mut libinput_context_for_session = libinput_context.clone();
    event_loop
        .handle()
        .insert_source(notifier, move |event, _, data| match event {
            SessionEvent::PauseSession => {
                libinput_context_for_session.suspend();
                info!("Pausing session");

                #[cfg(feature = "udev")]
                if let Some(udev_data) = data.udev_data.as_ref() {
                    for backend in udev_data.lock().backends.values_mut() {
                        backend.drm_output_manager.pause();
                    }
                }
            }
            SessionEvent::ActivateSession => {
                info!("Resuming session");
                if let Err(err) = libinput_context_for_session.resume() {
                    error!("Failed to resume libinput context: {:?}", err);
                }

                #[cfg(feature = "udev")]
                {
                    let mut nodes = Vec::new();
                    if let Some(udev_data) = data.udev_data.as_ref() {
                        for (node, backend) in udev_data.lock().backends.iter_mut() {
                            if let Err(err) = backend.drm_output_manager.lock().activate(false) {
                                error!(?err, ?node, "Failed to activate DRM backend");
                                continue;
                            }
                            nodes.push(*node);
                        }
                    }

                    for node in nodes {
                        data.render(node, None, data.clock.now());
                    }
                }
            }
        })?;

    // Enumerate the initial device list and add every device before requesting
    // a renderer for the primary node. This is the step that failed on hybrid
    // GPUs: primary_gpu was passed to GpuManager before any node was added.
    let primary_node = primary_gpu
        .node_with_type(NodeType::Primary)
        .and_then(Result::ok);
    let primary_device_id = primary_node.map(|node| node.dev_id()).unwrap_or_else(|| primary_gpu.dev_id());

    let mut primary_device = None;
    for (device_id, path) in udev_backend.device_list() {
        if device_id == primary_device_id {
            primary_device = Some((device_id, path));
            break;
        }
    }

    if let Some((device_id, path)) = primary_device {
        if let Err(err) = DrmNode::from_dev_id(device_id)
            .map_err(DeviceAddError::DrmNode)
            .and_then(|node| state.device_added(node, path))
        {
            error!(?err, "Skipping primary device {}", device_id);
        }
    } else {
        warn!("Primary DRM device corresponding to {:?} was not found", primary_gpu);
    }

    for (device_id, path) in udev_backend.device_list() {
        if device_id == primary_device_id {
            continue;
        }

        if let Err(err) = DrmNode::from_dev_id(device_id)
            .map_err(DeviceAddError::DrmNode)
            .and_then(|node| state.device_added(node, path))
        {
            warn!(?err, "Skipping device {}", device_id);
        }
    }

    // If the selected primary node has no EGL renderer, fall back to the first
    // backend that successfully registered a render node.
    if let Some(udev_data) = state.udev_data.as_ref() {
        let mut backend_data = udev_data.lock();
        let current_primary = backend_data.primary_gpu;
        let needs_new_primary = backend_data
            .gpus
            .single_renderer(&current_primary)
            .is_err();

        if needs_new_primary {
            let replacement = backend_data
                .backends
                .values()
                .find_map(|backend| backend.render_node);

            if let Some(replacement) = replacement
                && backend_data.gpus.single_renderer(&replacement).is_ok()
            {
                info!("Falling back from {} to render node {}", backend_data.primary_gpu, replacement);
                backend_data.primary_gpu = replacement;
            }
        }
    }

    // The Wayland udev source is added after the initial devices are processed.
    event_loop
        .handle()
        .insert_source(udev_backend, move |event, _, data| match event {
            UdevEvent::Added { device_id, path } => {
                if let Err(err) = DrmNode::from_dev_id(device_id)
                    .map_err(DeviceAddError::DrmNode)
                    .and_then(|node| data.device_added(node, &path))
                {
                    warn!(?err, "Skipping device {}", device_id);
                }
            }
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    data.device_changed(node);
                }
            }
            UdevEvent::Removed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    data.device_removed(node);
                }
            }
        })?;

    update_shm_formats(&mut state);
    initialize_dmabuf_state(&mut state)?;

    info!("Entering udev main loop");

    // The event loop data itself is SparkleState, so request_exit() stops
    // both the loop signal and the backend running flag.
    crate::schedule_exit_timeout(event_loop, exit_after)?;

    while state.running.load(Ordering::SeqCst) {
        let result = event_loop.dispatch(Some(Duration::from_millis(16)), &mut state);
        if let Err(err) = result {
            error!("Event loop error: {:?}", err);
            state.running.store(false, Ordering::SeqCst);
        } else {
            state.space.refresh();
            state.popups.cleanup();
            let _ = display_handle_for_flush.flush_clients();
        }
    }

    // Skip libc exit handlers: EGL debug logging can run after tracing's
    // thread-local storage is destroyed and panic during shutdown.
    unsafe {
        libc::_exit(0);
    }
}

fn update_shm_formats(state: &mut SparkleState) {
    #[cfg(feature = "udev")]
    if let Some(udev_data) = state.udev_data.as_ref() {
        let mut backend_data = udev_data.lock();
        let primary_gpu = backend_data.primary_gpu;
        let formats = backend_data
            .gpus
            .single_renderer(&primary_gpu)
            .map(|renderer| renderer.shm_formats());

        if let Ok(formats) = formats {
            state.shm_state.update_formats(formats);
        } else {
            warn!("Could not update shm formats: primary GPU renderer is unavailable");
        }
    }
}

fn initialize_dmabuf_state(state: &mut SparkleState) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "udev")]
    if let Some(udev_data) = state.udev_data.as_ref() {
        let mut backend_data = udev_data.lock();
        let primary_gpu = backend_data.primary_gpu;
        let renderer = backend_data
            .gpus
            .single_renderer(&primary_gpu)?;

        let formats = renderer.dmabuf_formats();
        let feedback = DmabufFeedbackBuilder::new(primary_gpu.dev_id(), formats)
            .build()?;

        let display_handle = backend_data.dh.clone();
        let mut dmabuf_state = DmabufState::new();
        let global = dmabuf_state
            .create_global_with_default_feedback::<SparkleState>(&display_handle, &feedback);
        backend_data.dmabuf_state = Some((dmabuf_state, global));
    }

    Ok(())
}


impl SparkleState {
    pub fn new_udev(
        config: crate::config::luau::Config,
        event_loop: &mut EventLoop<SparkleState>,
        display: Display<SparkleState>,
        udev_data: UdevBackendData,
        loop_signal: LoopSignal,
    ) -> anyhow::Result<Self> {
        let start_time = Instant::now();
        let dh = display.handle();
        let loop_handle = unsafe {
            std::mem::transmute::<LoopHandle<'_, SparkleState>, LoopHandle<'static, SparkleState>>(
                event_loop.handle(),
            )
        };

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
        seat.add_keyboard(Default::default(), 200, 25)?;
        seat.add_pointer();

        let space = Space::default();
        let socket_name = Self::init_wayland_listener(display, event_loop)?;
        let damage_tracker = OutputDamageTracker::new((1280, 720), 1.0, Transform::Normal);
        let layout_mode = config.layout_mode;
        let layout_engine = crate::layout::create_layout(layout_mode);

        Ok(Self {
            start_time,
            socket_name: socket_name.clone(),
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
            pointer_location: smithay::utils::Point::from((0.0, 0.0)),
            udev_data: Some(Arc::new(Mutex::new(udev_data))),
            running: Arc::new(AtomicBool::new(true)),
            clock: Clock::new(),
        })
    }

    fn device_added(
        &mut self,
        node: DrmNode,
        path: &Path,
    ) -> std::result::Result<(), DeviceAddError> {
        let udev_data = self
            .udev_data
            .as_ref()
            .cloned()
            .ok_or(DeviceAddError::PrimaryGpuMissing)?;

        let (registration_token, drm, gbm, render_node) = {
            let mut backend_data = udev_data.lock();

            let fd = backend_data
                .session
                .open(
                    path,
                    OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
                )
                .map_err(DeviceAddError::DeviceOpen)?;

            let fd = DrmDeviceFd::new(DeviceFd::from(fd));
            let (drm, notifier) = DrmDevice::new(fd.clone(), true)
                .map_err(DeviceAddError::DrmDevice)?;
            let gbm = GbmDevice::new(fd).map_err(DeviceAddError::GbmDevice)?;

            let registration_token = self
                .loop_handle
                .insert_source(
                    notifier,
                    move |event, metadata, data: &mut SparkleState| match event {
                        DrmEvent::VBlank(crtc) => {
                            data.frame_finish(node, crtc, metadata);
                        }
                        DrmEvent::Error(error) => {
                            error!("DRM device error on {:?}: {:?}", node, error);
                        }
                    },
                )
                .map_err(|err| DeviceAddError::EventLoop(err.to_string()))?;

            let render_node = match unsafe { EGLDisplay::new(gbm.clone()) } {
                Ok(display) => match EGLDevice::device_for_display(&display) {
                    Ok(device) if !device.is_software() => device
                        .try_get_render_node()
                        .ok()
                        .flatten()
                        .or(Some(node)),
                    Ok(_) => {
                        warn!("Device {} has a software renderer", node);
                        None
                    }
                    Err(err) => {
                        warn!("Could not query EGL device for {}: {:?}", node, err);
                        None
                    }
                },
                Err(err) => {
                    warn!("Could not create EGL display for {}: {:?}", node, err);
                    None
                }
            };

            if let Some(render_node) = render_node {
                if let Err(err) = backend_data.gpus.as_mut().add_node(render_node, gbm.clone()) {
                    warn!("Failed to register render node {}: {:?}", render_node, err);
                }
            }

            (registration_token, drm, gbm, render_node)
        };

        let mut backend_data = udev_data.lock();

        let render_node_for_manager = render_node.unwrap_or(backend_data.primary_gpu);
        let allocator = if render_node.is_some() {
            GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT)
        } else if let Some(existing) = backend_data
            .backends
            .values()
            .next()
        {
            existing.drm_output_manager.allocator().clone()
        } else {
            return Err(DeviceAddError::PrimaryGpuMissing);
        };

        let framebuffer_exporter = GbmFramebufferExporter::new(gbm.clone(), render_node.into());
        let color_formats = if std::env::var("SPARKLE_DISABLE_10BIT").is_ok() {
            SUPPORTED_FORMATS_8BIT_ONLY
        } else {
            SUPPORTED_FORMATS
        };

        let UdevBackendData { gpus, .. } = &mut *backend_data;

        let render_formats = {
            let renderer = gpus
                .single_renderer(&render_node_for_manager)
                .map_err(|err| DeviceAddError::RendererFailed(err.to_string()))?;
            renderer
                .dmabuf_formats()
                .iter()
                .filter(|format| render_node.is_some() || format.modifier == smithay::backend::allocator::Modifier::Linear)
                .copied()
                .collect::<FormatSet>()
        };

        let drm_output_manager = DrmOutputManager::new(
            drm,
            allocator,
            framebuffer_exporter,
            Some(gbm),
            color_formats.iter().copied(),
            render_formats,
        );

        backend_data.backends.insert(
            node,
            BackendData {
                registration_token,
                drm_output_manager,
                drm_scanner: DrmScanner::new(),
                render_node,
                surfaces: HashMap::new(),
            },
        );

        drop(backend_data);
        self.device_changed(node);

        Ok(())
    }

    fn connector_connected(&mut self, node: DrmNode, connector: connector::Info, crtc: crtc::Handle) {
        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let primary_gpu;
        let render_node;
        let output_name;
        let (phys_w, phys_h);
        let non_desktop: bool;
        let disable_direct_scanout;
        let drm_output: UdevDrmOutput;

        {
            let mut backend_data = udev_data.lock();
            primary_gpu = backend_data.primary_gpu;

            let backend = match backend_data.backends.get(&node) {
                Some(backend) => backend,
                None => return,
            };

            render_node = backend.render_node;
            let render_node_for_manager = render_node.unwrap_or(primary_gpu);

            let drm_device = backend.drm_output_manager.device();
            non_desktop = drm_device
                .get_properties(connector.handle())
                .ok()
                .and_then(|props| {
                    let (info, value) = props
                        .into_iter()
                        .filter_map(|(handle, value)| {
                            let info = drm_device.get_property(handle).ok()?;
                            Some((info, value))
                        })
                        .find(|(info, _)| info.name().to_str() == Ok("non-desktop"))?;

                    info.value_type().convert_value(value).as_boolean()
                })
                .unwrap_or(false);

            output_name = format!("{}-{}", connector.interface().as_str(), connector.interface_id());
            // EDID parsing is handled by `libdisplay-info` upstream and is optional at
            // build time. Keep connector metadata available with safe fallbacks
            // when that optional feature is not compiled in.
            let make = "Unknown".to_string();
            let model = "Unknown".to_string();
            let serial_number = "Unknown".to_string();
            (phys_w, phys_h) = connector.size().unwrap_or((0, 0));

            if non_desktop {
                info!("Connector {} is non-desktop, skipping desktop output", output_name);
                return;
            }

            let mode_id = connector
                .modes()
                .iter()
                .position(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
                .unwrap_or(0);
            let drm_mode = connector.modes()[mode_id];
            let wl_mode = WlMode::from(drm_mode);

            let x = self
                .space
                .outputs()
                .fold(0, |acc, output| {
                    acc + self.space.output_geometry(output).map(|geo| geo.size.w).unwrap_or(0)
                });
            let position = (x, 0).into();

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

            output.set_preferred(wl_mode);
            output.change_current_state(Some(wl_mode), None, None, Some(position));
            self.space.map_output(&output, position);
            self.outputs.insert(output.name(), output.clone());

            // Start the pointer in the middle of the first output instead of
            // leaving it stuck in the top-left corner until the first event.
            self.pointer_location = Point::from((
                position.x as f64 + wl_mode.size.w as f64 / 2.0,
                position.y as f64 + wl_mode.size.h as f64 / 2.0,
            ));

            output.user_data().insert_if_missing(|| UdevOutputId {
                device_id: node,
                crtc,
            });

            let mut planes = match drm_device.planes(&crtc) {
                Ok(planes) => planes,
                Err(err) => {
                    warn!("Failed to query planes for {}: {:?}", output_name, err);
                    return;
                }
            };

            let driver = match drm_device.get_driver() {
                Ok(driver) => driver,
                Err(err) => {
                    warn!("Failed to query DRM driver: {}", err);
                    return;
                }
            };

            // Overlay planes are unreliable on NVIDIA hardware.
            let driver_text = format!("{} {}", driver.name().to_string_lossy(), driver.description().to_string_lossy());
            if driver_text.to_lowercase().contains("nvidia") {
                planes.overlay = Vec::new();
            }

            let UdevBackendData { gpus, backends, .. } = &mut *backend_data;

            let mut renderer = match gpus.single_renderer(&render_node_for_manager) {
                Ok(renderer) => renderer,
                Err(err) => {
                    warn!("Could not create renderer for {}: {:?}", render_node_for_manager, err);
                    return;
                }
            };

            let backend = match backends.get_mut(&node) {
                Some(backend) => backend,
                None => return,
            };

            drm_output = match backend.drm_output_manager.lock().initialize_output::<_, UdevOutputRenderElements<UdevRenderer<'_>>>(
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
                    warn!("Failed to initialize DRM output {}: {:?}", output_name, err);
                    return;
                }
            };

            disable_direct_scanout = std::env::var("SPARKLE_DISABLE_DIRECT_SCANOUT").is_ok();

            let surface = SurfaceData {
                dh: self.display_handle.clone(),
                render_node,
                output: output.clone(),
                global: Some(global),
                drm_output,
                disable_direct_scanout,
                vblank_throttle_timer: None,
            };

            backend.surfaces.insert(crtc, surface);
        }

        self.arrange_current_workspace();
        self.apply_layout_to_windows();

        if let Err(err) = self.loop_handle.insert_source(
            Timer::immediate(),
            move |_, _, data| {
                data.render(node, Some(crtc), data.clock.now());
                TimeoutAction::Drop
            },
        ) {
            warn!("Failed to schedule initial render: {:?}", err);
        }
    }

    fn connector_disconnected(
        &mut self,
        node: DrmNode,
        connector: connector::Info,
        crtc: crtc::Handle,
    ) {
        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let mut backend_data = udev_data.lock();
        let backend = match backend_data.backends.get_mut(&node) {
            Some(backend) => backend,
            None => return,
        };

        if let Some(surface) = backend.surfaces.remove(&crtc) {
            self.space.unmap_output(&surface.output);
            self.outputs.remove(surface.output.name().as_str());
            self.space.refresh();

            drop(backend_data);

            let mut backend_data = udev_data.lock();
            let backend = match backend_data.backends.get_mut(&node) {
                Some(backend) => backend,
                None => return,
            };

            let render_node = backend.render_node.unwrap_or(backend_data.primary_gpu);
            let UdevBackendData { gpus, backends, .. } = &mut *backend_data;
            if let Ok(mut renderer) = gpus.single_renderer(&render_node) {
                let backend = match backends.get_mut(&node) {
                    Some(backend) => backend,
                    None => return,
                };

                let _ = backend
                    .drm_output_manager
                    .lock()
                    .try_to_restore_modifiers::<_, UdevOutputRenderElements<UdevRenderer<'_>>>(
                        &mut renderer,
                        &DrmOutputRenderElements::default(),
                    );
            }
        } else {
            debug!("Disconnected connector {:?} on {:?} has no surface", connector.handle(), node);
        }
    }

    fn device_changed(&mut self, node: DrmNode) {
        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let mut events = Vec::new();
        {
            let mut backend_data = udev_data.lock();
            let backend = match backend_data.backends.get_mut(&node) {
                Some(backend) => backend,
                None => return,
            };

            let scan_result = backend
                .drm_scanner
                .scan_connectors(backend.drm_output_manager.device());

            match scan_result {
                Ok(scan_result) => {
                    events.extend(scan_result);
                }
                Err(err) => {
                    warn!(?err, ?node, "Failed to scan connectors");
                }
            }
        }

        for event in events {
            match event {
                DrmScanEvent::Connected {
                    connector,
                    crtc: Some(crtc),
                } => {
                    self.connector_connected(node, connector, crtc);
                }
                DrmScanEvent::Disconnected {
                    connector,
                    crtc: Some(crtc),
                } => {
                    self.connector_disconnected(node, connector, crtc);
                }
                _ => {}
            }
        }

        self.arrange_current_workspace();
    }

    fn device_removed(&mut self, node: DrmNode) {
        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let crtcs = {
            let mut backend_data = udev_data.lock();
            let backend = match backend_data.backends.get_mut(&node) {
                Some(backend) => backend,
                None => return,
            };

            backend
                .drm_scanner
                .crtcs()
                .map(|(info, crtc)| (info.clone(), crtc))
                .collect::<Vec<_>>()
        };

        for (connector, crtc) in crtcs {
            self.connector_disconnected(node, connector, crtc);
        }

        let removed = {
            let mut backend_data = udev_data.lock();
            let backend = match backend_data.backends.remove(&node) {
                Some(backend) => backend,
                None => return,
            };

            self.loop_handle.remove(backend.registration_token);

            if let Some(render_node) = backend.render_node {
                let _ = backend_data.gpus.as_mut().remove_node(&render_node);
            }

            backend.render_node
        };

        if let Some(render_node) = removed {
            debug!("Removed render node {}", render_node);
        }

        self.arrange_current_workspace();
        self.space.refresh();
    }

    fn frame_finish(&mut self, dev_id: DrmNode, crtc: crtc::Handle, _metadata: &mut Option<DrmEventMetadata>) {
        let output = match self.find_udev_output(dev_id, crtc) {
            Some(output) => output,
            None => return,
        };

        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let frame_duration = output
            .current_mode()
            .map(|mode| Duration::from_secs_f64(1_000.0 / mode.refresh as f64))
            .unwrap_or(Duration::from_millis(16));

        let schedule_render = {
            let mut backend_data = udev_data.lock();
            let backend = match backend_data.backends.get_mut(&dev_id) {
                Some(backend) => backend,
                None => return,
            };

            let surface = match backend.surfaces.get_mut(&crtc) {
                Some(surface) => surface,
                None => return,
            };

            match surface.drm_output.frame_submitted() {
                Ok(_) => true,
                Err(err) => {
                    warn!("Error finishing frame on {:?}: {:?}", crtc, err);
                    !matches!(
                        err,
                        smithay::backend::drm::compositor::FrameError::DrmError(DrmError::DeviceInactive)
                    )
                }
            }
        };

        if schedule_render {
            self.schedule_render(dev_id, Some(crtc), frame_duration / 2);
        }
    }

    fn render(&mut self, node: DrmNode, crtc: Option<crtc::Handle>, frame_target: Time<Monotonic>) {
        if let Some(crtc) = crtc {
            self.render_surface(node, crtc, frame_target);
        } else {
            let udev_data = match self.udev_data.as_ref().cloned() {
                Some(data) => data,
                None => return,
            };

            let crtcs = {
                let backend_data = udev_data.lock();
                match backend_data.backends.get(&node) {
                    Some(backend) => backend.surfaces.keys().copied().collect::<Vec<_>>(),
                    None => return,
                }
            };

            for crtc in crtcs {
                self.render_surface(node, crtc, frame_target);
            }
        }
    }

    fn render_surface(&mut self, node: DrmNode, crtc: crtc::Handle, _frame_target: Time<Monotonic>) {
        let output = match self.find_udev_output(node, crtc) {
            Some(output) => output,
            None => return,
        };

        self.arrange_current_workspace();
        self.apply_layout_to_windows();

        {
            let output = output.clone();
            self.space.elements().for_each(|window| {
                window.send_frame(
                    &output,
                    self.start_time.elapsed(),
                    Some(Duration::ZERO),
                    |_, _| Some(output.clone()),
                );
            });

            // Layer shells are not part of the Space, but they still need frame
            // callbacks to commit new buffers for every presentation.
            smithay::desktop::layer_map_for_output(&output)
                .layers()
                .for_each(|layer| {
                    layer.send_frame(
                        &output,
                        self.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    );
                });

            self.space.refresh();
            self.popups.cleanup();
            let _ = self.display_handle.flush_clients();
        }

        let udev_data = match self.udev_data.as_ref().cloned() {
            Some(data) => data,
            None => return,
        };

        let mut backend_data = udev_data.lock();
        let primary_gpu = backend_data.primary_gpu;
        let render_node = backend_data
            .backends
            .get(&node)
            .and_then(|backend| backend.surfaces.get(&crtc))
            .and_then(|surface| surface.render_node)
            .unwrap_or(primary_gpu);

        let format = match backend_data
            .backends
            .get(&node)
            .and_then(|backend| backend.surfaces.get(&crtc))
        {
            Some(surface) => surface.drm_output.format(),
            None => return,
        };

        let pointer_location = self.pointer_location;

        let output_geometry = self
            .space
            .output_geometry(&output)
            .unwrap_or_default();
        let scale = Scale::from(output.current_scale().fractional_scale());

        let UdevBackendData {
            gpus,
            backends,
            pointer_image,
            pointer_images,
            pointer_element,
            cursor_status,
            ..
        } = &mut *backend_data;

        let mut renderer = if primary_gpu == render_node {
            match gpus.single_renderer(&render_node) {
                Ok(renderer) => renderer,
                Err(err) => {
                    warn!("Could not create renderer for {}: {:?}", render_node, err);
                    drop(backend_data);
                    self.schedule_render(node, Some(crtc), Duration::from_millis(16));
                    return;
                }
            }
        } else {
            match gpus.renderer(&primary_gpu, &render_node, format) {
                Ok(renderer) => renderer,
                Err(err) => {
                    warn!(
                        "Could not create multi-GPU renderer ({} -> {}): {:?}",
                        render_node, primary_gpu, err
                    );
                    drop(backend_data);
                    self.schedule_render(node, Some(crtc), Duration::from_millis(16));
                    return;
                }
            }
        };

        let frame = pointer_image.get_image(1, self.clock.now().into());
        let pointer_texture = pointer_images
            .iter()
            .find_map(|(image, texture)| (image == &frame).then(|| texture.clone()))
            .unwrap_or_else(|| {
                let buffer = MemoryRenderBuffer::from_slice(
                    &frame.pixels_rgba,
                    Fourcc::Argb8888,
                    (frame.width as i32, frame.height as i32),
                    1,
                    Transform::Normal,
                    None,
                );
                pointer_images.push((frame, buffer.clone()));
                buffer
            });

        let mut elements: Vec<UdevOutputRenderElements<UdevRenderer<'_>>> = Vec::new();

        if output_geometry.to_f64().contains(pointer_location) {
            let cursor_hotspot = if let CursorImageStatus::Surface(surface) = cursor_status {
                compositor::with_states(&surface, |states| {
                    states
                        .data_map
                        .get::<std::sync::Mutex<CursorImageAttributes>>()
                        .and_then(|attributes| attributes.lock().ok().map(|attributes| attributes.hotspot))
                        .unwrap_or((0, 0).into())
                })
            } else {
                (0, 0).into()
            };

            let cursor_pos = pointer_location - output_geometry.loc.to_f64();
            pointer_element.set_buffer(pointer_texture);
            pointer_element.set_status(cursor_status.clone());

            elements.extend(
                pointer_element
                    .render_elements::<UdevOutputRenderElements<UdevRenderer<'_>>>(
                        &mut renderer,
                        (cursor_pos - cursor_hotspot.to_f64())
                            .to_physical(scale)
                            .to_i32_round(),
                        scale,
                        1.0,
                    ),
            );
        }

        let space_elements = space_render_elements::<_, smithay::desktop::Window, _>(
            &mut renderer,
            [&self.space],
            &output,
            1.0,
        );
        let space_elements = match space_elements {
            Ok(elements) => elements,
            Err(err) => {
                warn!("Could not collect space render elements: {:?}", err);
                drop(backend_data);
                self.schedule_render(node, Some(crtc), Duration::from_millis(16));
                return;
            }
        };

        elements.extend(
            space_elements
                .into_iter()
                .map(UdevOutputRenderElements::from),
        );

        let backend = match backends.get_mut(&node) {
            Some(backend) => backend,
            None => return,
        };
        let surface = match backend.surfaces.get_mut(&crtc) {
            Some(surface) => surface,
            None => return,
        };

        let frame_mode = if surface.disable_direct_scanout {
            FrameFlags::empty()
        } else {
            FrameFlags::DEFAULT
        };

        let rendered = match surface.drm_output.render_frame(
            &mut renderer,
            &elements,
            Color32F::new(0.1, 0.1, 0.1, 1.0),
            frame_mode,
        ) {
            Ok(result) => {
                if !result.is_empty {
                    if let Err(err) = surface.drm_output.queue_frame(None::<OutputPresentationFeedback>) {
                        warn!("Failed to queue DRM frame: {:?}", err);
                        false
                    } else {
                        true
                    }
                } else {
                    false
                }
            }
            Err(err) => {
                warn!("Failed to render DRM frame: {:?}", err);
                false
            }
        };

        drop(renderer);
        drop(backend_data);

        if !rendered {
            self.schedule_render(node, Some(crtc), Duration::from_millis(16));
        }
    }

    fn schedule_render(&mut self, node: DrmNode, crtc: Option<crtc::Handle>, delay: Duration) {
        let next_frame_target = self.clock.now() + delay;

        match self.loop_handle.insert_source(
            Timer::from_duration(delay),
            move |_, _, data| {
                data.render(node, crtc, next_frame_target);
                TimeoutAction::Drop
            },
        ) {
            Ok(token) => {
                if let Some(udev_data) = self.udev_data.as_ref() {
                    let mut backend_data = udev_data.lock();
                    if let Some(crtc) = crtc
                        && let Some(backend) = backend_data.backends.get_mut(&node)
                        && let Some(surface) = backend.surfaces.get_mut(&crtc)
                    {
                        surface.vblank_throttle_timer = Some(token);
                    }
                }
            }
            Err(err) => {
                warn!("Failed to schedule render: {:?}", err);
            }
        }
    }

    fn find_udev_output(&self, node: DrmNode, crtc: crtc::Handle) -> Option<Output> {
        self.space.outputs().find_map(|output| {
            let id = UdevOutputId {
                device_id: node,
                crtc,
            };
            (output.user_data().get::<UdevOutputId>() == Some(&id)).then(|| output.clone())
        })
    }

    pub fn handle_vt_shortcut(&mut self, keycode: u32) -> bool {
        let modifiers = self
            .seat
            .get_keyboard()
            .map(|keyboard| keyboard.modifier_state())
            .unwrap_or_default();

        if !(modifiers.ctrl && modifiers.alt) {
            return false;
        }

        // Linux evdev function key codes.
        let vt = match keycode {
            59..=68 => (keycode - 58) as i32,
            87 => 11,
            88 => 12,
            _ => return false,
        };

        if let Err(err) = switch_virtual_terminal(self, vt) {
            warn!("{}", err);
        }

        true
    }
}

struct BackendData {
    surfaces: HashMap<crtc::Handle, SurfaceData>,
    drm_output_manager: UdevDrmOutputManager,
    drm_scanner: DrmScanner,
    render_node: Option<DrmNode>,
    registration_token: RegistrationToken,
}

struct SurfaceData {
    dh: DisplayHandle,
    render_node: Option<DrmNode>,
    output: Output,
    global: Option<GlobalId>,
    drm_output: UdevDrmOutput,
    disable_direct_scanout: bool,
    vblank_throttle_timer: Option<RegistrationToken>,
}

impl Drop for SurfaceData {
    fn drop(&mut self) {
        self.output.leave_all();
        if let Some(global) = self.global.take() {
            self.dh.remove_global::<SparkleState>(global);
        }
    }
}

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
    #[error("Failed to create renderer: {0}")]
    RendererFailed(String),
    #[error("Failed to insert DRM event source: {0}")]
    EventLoop(String),
    #[error("Primary GPU is missing")]
    PrimaryGpuMissing,
}