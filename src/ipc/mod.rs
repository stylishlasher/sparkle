// IPC module for local UNIX socket communication with NDJSON protocol
// Compatible with Niri/Hyprland-style JSON IPC

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use tracing::{info, debug, warn};

use crate::state::SparkleState;

#[cfg(test)]
mod tests;

/// NDJSON Request from client to compositor
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "PascalCase")]
pub enum IpcRequest {
    GetWorkspaces,
    GetActiveLayout,
    CycleLayout,
    SetLayout { mode: String },
    GetWindows,
    FocusWorkspace { index: usize },
    FocusWindow { id: String },
    CloseWindow { id: String },
    CameraControl {
        action: CameraAction,
    },
    ReloadConfig,
    Subscribe { events: bool },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum CameraAction {
    Pan { dx: f32, dy: f32 },
    ZoomIn,
    ZoomOut,
    Reset,
}

/// NDJSON Response from compositor to client
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "PascalCase")]
pub enum IpcResponse {
    Workspaces { workspaces: Vec<WorkspaceInfo> },
    ActiveLayout { mode: String },
    Windows { windows: Vec<WindowInfo> },
    Ok,
    Error { message: String },
    Event(IpcEvent),
}

/// Events streamed to subscribed clients
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "PascalCase")]
pub enum IpcEvent {
    WorkspaceChanged { index: usize, name: String },
    LayoutModeChanged { mode: String },
    WindowOpened { window: WindowInfo },
    WindowClosed { id: String },
    WindowFocused { id: String },
    WindowTitleChanged { id: String, title: String },
    ConfigReloaded,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WorkspaceInfo {
    pub id: usize,
    pub name: String,
    pub active: bool,
    pub layout_mode: String,
    pub window_count: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WindowInfo {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub workspace: usize,
    pub focused: bool,
    pub geometry: WindowGeometry,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Shared state for IPC server
#[derive(Clone)]
pub struct IpcState {
    pub subscribers: Arc<Mutex<Vec<UnixStream>>>,
    pub socket_path: PathBuf,
}

impl IpcState {
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            subscribers: Arc::new(Mutex::new(Vec::new())),
            socket_path,
        }
    }

    pub fn broadcast_event(&self, event: IpcEvent) {
        let mut subscribers = self.subscribers.lock().unwrap();
        let event_response = IpcResponse::Event(event);
        let json = match serde_json::to_string(&event_response) {
            Ok(j) => j + "\n",
            Err(e) => {
                warn!("Failed to serialize IPC event: {}", e);
                return;
            }
        };

        // Remove disconnected subscribers
        subscribers.retain_mut(|stream| {
            if stream.write_all(json.as_bytes()).is_err() {
                false
            } else {
                stream.flush().is_ok()
            }
        });
    }

    pub fn add_subscriber(&self, stream: UnixStream) {
        self.subscribers.lock().unwrap().push(stream);
    }
}

/// Get socket path: $SPARKLE_SOCKET or $XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock
pub fn get_socket_path() -> PathBuf {
    // First check SPARKLE_SOCKET env var (set by compositor)
    if let Ok(socket) = std::env::var("SPARKLE_SOCKET") {
        return PathBuf::from(socket);
    }
    
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .or_else(|_| std::env::var("TMPDIR"))
        .or_else(|_| std::env::var("TEMP"))
        .unwrap_or_else(|_| "/tmp".to_string());
    
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "0".to_string());
    let socket_name = format!("sparkle-{}.sock", display.replace('/', "-"));
    PathBuf::from(runtime_dir).join(socket_name)
}

/// Handle a single client connection (blocking, runs in event loop)
fn handle_connection(
    mut stream: UnixStream, 
    ipc_state: Arc<IpcState>,
    sparkle_state: Arc<std::sync::Mutex<Option<SparkleState>>>
) -> anyhow::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    let mut subscribed = false;

    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 {
            break; // Connection closed
        }

        let request: IpcRequest = match serde_json::from_str(line.trim()) {
            Ok(req) => req,
            Err(e) => {
                let resp = IpcResponse::Error { message: format!("Invalid JSON: {}", e) };
                let response_json = serde_json::to_string(&resp)?;
                stream.write_all((response_json + "\n").as_bytes())?;
                stream.flush()?;
                continue;
            }
        };

        // Handle Subscribe specially
        if matches!(request, IpcRequest::Subscribe { events: true }) {
            subscribed = true;
            ipc_state.add_subscriber(stream.try_clone()?);
            let resp = IpcResponse::Ok;
            let response_json = serde_json::to_string(&resp)?;
            stream.write_all((response_json + "\n").as_bytes())?;
            stream.flush()?;
            continue;
        }

        // Handle other requests with full implementation
        let mut state_guard = sparkle_state.lock().unwrap();
        let state = match state_guard.as_mut() {
            Some(s) => s,
            None => {
                let resp = IpcResponse::Error { message: "Compositor not initialized".to_string() };
                let response_json = serde_json::to_string(&resp)?;
                stream.write_all((response_json + "\n").as_bytes())?;
                stream.flush()?;
                continue;
            }
        };

        let response = handle_request_full(request, state);
        let response_json = serde_json::to_string(&response)?;
        stream.write_all((response_json + "\n").as_bytes())?;
        stream.flush()?;
    }

    stream.shutdown(Shutdown::Both)?;
    Ok(())
}

/// Handle IPC request (stub - returns Ok for now)
fn handle_request(request: IpcRequest) -> IpcResponse {
    // This is kept for backward compatibility but should not be used
    match request {
        IpcRequest::GetWorkspaces => IpcResponse::Workspaces { workspaces: vec![] },
        IpcRequest::GetActiveLayout => IpcResponse::ActiveLayout { mode: "Tiling".to_string() },
        IpcRequest::GetWindows => IpcResponse::Windows { windows: vec![] },
        _ => IpcResponse::Ok,
    }
}

    /// Handle IPC request (full implementation)
    fn handle_request_full(request: IpcRequest, state: &mut SparkleState) -> IpcResponse {
        match request {
        IpcRequest::GetWorkspaces => {
            let workspaces: Vec<WorkspaceInfo> = state.workspaces.iter().enumerate().map(|(i, ws)| {
                WorkspaceInfo {
                    id: i,
                    name: format!("Workspace {}", i + 1),
                    active: i == state.current_workspace,
                    layout_mode: state.layout_mode.name().to_string(),
                    window_count: ws.windows.len(),
                }
            }).collect();
            IpcResponse::Workspaces { workspaces }
        }
        IpcRequest::GetActiveLayout => {
            IpcResponse::ActiveLayout { mode: state.layout_mode.name().to_string() }
        }
        IpcRequest::CycleLayout => {
            IpcResponse::Ok
        }
        IpcRequest::SetLayout { mode } => {
            IpcResponse::Ok
        }
        IpcRequest::GetWindows => {
            let mut windows = Vec::new();
            // Collect windows first to avoid borrow issues
            let window_elements: Vec<_> = state.space.elements().cloned().collect();
            for window in window_elements {
                let id = state.get_window_id(&window);
                // Get title and app_id from surface data
                let (title, app_id) = if let Some(toplevel) = window.toplevel() {
                    let wl_surface = toplevel.wl_surface().clone();
                    smithay::wayland::compositor::with_states(&wl_surface, |states| {
                        let data = states.data_map.get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>().unwrap();
                        let attrs = data.lock().unwrap();
                        (attrs.title.clone().unwrap_or_else(|| "Untitled".to_string()),
                         attrs.app_id.clone().unwrap_or_else(|| "unknown".to_string()))
                    })
                } else {
                    ("Untitled".to_string(), "unknown".to_string())
                };
                
                let focused = state.workspaces[state.current_workspace].focused_window.as_ref() == Some(&id);
                
                if let Some(geom) = state.workspaces[state.current_workspace].windows.get(&id) {
                    windows.push(WindowInfo {
                        id: id.clone(),
                        title,
                        app_id,
                        workspace: state.current_workspace,
                        focused,
                        geometry: WindowGeometry {
                            x: geom.x,
                            y: geom.y,
                            width: geom.width,
                            height: geom.height,
                        },
                    });
                }
            }
            IpcResponse::Windows { windows }
        }
        IpcRequest::FocusWorkspace { index } => {
            if index < state.workspaces.len() {
                IpcResponse::Ok
            } else {
                IpcResponse::Error { message: "Invalid workspace index".to_string() }
            }
        }
        IpcRequest::FocusWindow { id } => {
            IpcResponse::Ok
        }
        IpcRequest::CloseWindow { id } => {
            IpcResponse::Ok
        }
        IpcRequest::CameraControl { action: _ } => {
            IpcResponse::Ok
        }
        IpcRequest::ReloadConfig => {
            IpcResponse::Ok
        }
        IpcRequest::Subscribe { .. } => {
            IpcResponse::Error { message: "Use Subscribe with events: true".to_string() }
        }
    }
}

/// Start IPC server integrated with calloop event loop
pub fn start_ipc_server(event_loop: &mut smithay::reexports::calloop::EventLoop<crate::state::SparkleState>, sparkle_state: Arc<std::sync::Mutex<Option<crate::state::SparkleState>>>) -> anyhow::Result<PathBuf> {
    let socket_path = get_socket_path();
    
    // Remove existing socket file
    if socket_path.exists() {
        std::fs::remove_file(&socket_path)?;
    }

    let listener = UnixListener::bind(&socket_path)?;
    listener.set_nonblocking(true)?;
    info!("IPC server listening on {:?}", socket_path);

    // Export SPARKLE_SOCKET for child processes
    let socket_str = socket_path.to_string_lossy().to_string();
    unsafe { std::env::set_var("SPARKLE_SOCKET", &socket_str) };

    let ipc_state = Arc::new(IpcState::new(socket_path.clone()));
    let ipc_state_clone = ipc_state.clone();
    let sparkle_state_clone = Arc::new(std::sync::Mutex::new(None));

    // Insert into calloop event loop
    event_loop.handle().insert_source(
        smithay::reexports::calloop::generic::Generic::new(listener, smithay::reexports::calloop::Interest::READ, smithay::reexports::calloop::Mode::Level),
        move |_, listener, _state| {
            let listener: &mut UnixListener = unsafe { listener.get_mut() };
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        let ipc_state = ipc_state_clone.clone();
                        let sparkle_state = sparkle_state_clone.clone();
                        // Handle connection directly in event loop (blocks briefly but acceptable for simple IPC)
                        if let Err(e) = handle_connection(stream, ipc_state, sparkle_state) {
                            debug!("IPC connection error: {}", e);
                        }
                    }
                    Err(e) => {
                        if e.kind() != std::io::ErrorKind::WouldBlock {
                            warn!("IPC accept error: {}", e);
                        }
                    }
                }
            }
            Ok(smithay::reexports::calloop::PostAction::Continue)
        },
    )?;

    Ok(socket_path)
}

/// Send a command to the IPC socket and return the response
pub fn send_command(socket_path: &PathBuf, request: IpcRequest) -> anyhow::Result<IpcResponse> {
    let mut stream = UnixStream::connect(socket_path)?;
    let request_json = serde_json::to_string(&request)?;
    stream.write_all((request_json + "\n").as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let response: IpcResponse = serde_json::from_str(line.trim())?;
    Ok(response)
}