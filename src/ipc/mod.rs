// IPC module for local UNIX socket communication with JSON protocol

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use tracing::{info, error, debug};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum IpcRequest {
    GetWorkspaces,
    GetLayoutMode,
    GetWindows,
    SetLayoutMode { mode: String },
    FocusWindow { id: String },
    CloseWindow { id: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum IpcResponse {
    Workspaces { workspaces: Vec<WorkspaceInfo> },
    LayoutMode { mode: String },
    Windows { windows: Vec<WindowInfo> },
    Ok,
    Error { message: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: usize,
    pub name: String,
    pub active: bool,
    pub layout_mode: String,
    pub window_count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub workspace: usize,
    pub focused: bool,
    pub geometry: WindowGeometry,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub fn start_ipc_server(socket_path: PathBuf) -> anyhow::Result<()> {
    // Remove existing socket file
    if socket_path.exists() {
        std::fs::remove_file(&socket_path)?;
    }

    let listener = UnixListener::bind(&socket_path)?;
    info!("IPC server listening on {:?}", socket_path);

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(move || {
                    if let Err(e) = handle_connection(stream) {
                        debug!("IPC connection error: {}", e);
                    }
                });
            }
            Err(e) => {
                error!("Failed to accept IPC connection: {}", e);
            }
        }
    }

    Ok(())
}

fn handle_connection(mut stream: UnixStream) -> anyhow::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();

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

        let response = handle_request(request);
        let response_json = serde_json::to_string(&response)?;
        stream.write_all((response_json + "\n").as_bytes())?;
        stream.flush()?;
    }

    stream.shutdown(Shutdown::Both)?;
    Ok(())
}

fn handle_request(request: IpcRequest) -> IpcResponse {
    match request {
        IpcRequest::GetWorkspaces => {
            // TODO: Implement actual workspace state query
            IpcResponse::Workspaces { workspaces: vec![] }
        }
        IpcRequest::GetLayoutMode => {
            IpcResponse::LayoutMode { mode: "Tiling".to_string() }
        }
        IpcRequest::GetWindows => {
            IpcResponse::Windows { windows: vec![] }
        }
        IpcRequest::SetLayoutMode { mode } => {
            IpcResponse::Ok
        }
        IpcRequest::FocusWindow { id } => {
            IpcResponse::Ok
        }
        IpcRequest::CloseWindow { id } => {
            IpcResponse::Ok
        }
    }
}

pub fn get_socket_path() -> PathBuf {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .or_else(|_| std::env::var("TMPDIR"))
        .or_else(|_| std::env::var("TEMP"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(runtime_dir).join("sparkle-ipc.sock")
}