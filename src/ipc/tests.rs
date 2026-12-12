// IPC tests for serialization/deserialization

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json;
    use crate::ipc::{
        IpcRequest, IpcResponse, IpcEvent, CameraAction,
        WindowInfo, WindowGeometry, WorkspaceInfo,
    };

    #[test]
    fn test_request_serialization() {
        let req = IpcRequest::GetWorkspaces;
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(json, r#"{"type":"GetWorkspaces"}"#);

        let req = IpcRequest::SetLayout { mode: "Scrolling".to_string() };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(json, r#"{"type":"SetLayout","mode":"Scrolling"}"#);

        let req = IpcRequest::FocusWindow { id: "win-1".to_string() };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(json, r#"{"type":"FocusWindow","id":"win-1"}"#);

        let req = IpcRequest::CameraControl { action: CameraAction::Pan, delta_x: 10.0, delta_y: 20.0 };
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("CameraControl"));
        assert!(json.contains("Pan"));
    }

    #[test]
    fn test_request_deserialization() {
        let json = r#"{"type":"GetWorkspaces"}"#;
        let req: IpcRequest = serde_json::from_str(json).unwrap();
        assert!(matches!(req, IpcRequest::GetWorkspaces));

        let json = r#"{"type":"SetLayout","mode":"Infinite"}"#;
        let req: IpcRequest = serde_json::from_str(json).unwrap();
        assert!(matches!(req, IpcRequest::SetLayout { mode } if mode == "Infinite"));

        let json = r#"{"type":"FocusWorkspace","index":2}"#;
        let req: IpcRequest = serde_json::from_str(json).unwrap();
        assert!(matches!(req, IpcRequest::FocusWorkspace { index } if index == 2));
    }

    #[test]
    fn test_response_serialization() {
        let resp = IpcResponse::Workspaces { workspaces: vec![] };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("Workspaces"));

        let resp = IpcResponse::ActiveLayout { mode: "Tiling".to_string() };
        let json = serde_json::to_string(&resp).unwrap();
        assert_eq!(json, r#"{"type":"ActiveLayout","mode":"Tiling"}"#);

        let resp = IpcResponse::Error { message: "test error".to_string() };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("Error"));
        assert!(json.contains("test error"));
    }

    #[test]
    fn test_event_serialization() {
        let event = IpcEvent::WorkspaceChanged { index: 1, name: "Workspace 2".to_string() };
        let resp = IpcResponse::Event(event);
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("WorkspaceChanged"));
        assert!(json.contains("Workspace 2"));

        let event = IpcEvent::WindowOpened { window: WindowInfo {
            id: "win-1".to_string(),
            title: "Terminal".to_string(),
            app_id: "foot".to_string(),
            workspace: 0,
            focused: true,
            geometry: WindowGeometry { x: 0, y: 0, width: 800, height: 600 },
        }};
        let resp = IpcResponse::Event(event);
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("WindowOpened"));
        assert!(json.contains("Terminal"));
    }

    #[test]
    fn test_roundtrip() {
        let requests = vec![
            IpcRequest::GetWorkspaces,
            IpcRequest::GetActiveLayout,
            IpcRequest::CycleLayout,
            IpcRequest::SetLayout { mode: "Scrolling".to_string() },
            IpcRequest::GetWindows,
            IpcRequest::FocusWorkspace { index: 2 },
            IpcRequest::FocusWindow { id: "win-1".to_string() },
            IpcRequest::CloseWindow { id: "win-2".to_string() },
            IpcRequest::CameraControl { action: CameraAction::ZoomIn, delta_x: 0.0, delta_y: 0.0 },
            IpcRequest::ReloadConfig,
            IpcRequest::Subscribe { events: true },
        ];

        for req in requests {
            let json = serde_json::to_string(&req).unwrap();
            let parsed: IpcRequest = serde_json::from_str(&json).unwrap();
            // Just verify it parses back
            let _ = format!("{:?}", parsed);
        }
    }

    #[test]
    fn test_window_info_serialization() {
        let info = WindowInfo {
            id: "win-1".to_string(),
            title: "Test Window".to_string(),
            app_id: "test".to_string(),
            workspace: 0,
            focused: true,
            geometry: WindowGeometry { x: 100, y: 100, width: 800, height: 600 },
        };
        let json = serde_json::to_string(&info).unwrap();
        let parsed: WindowInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, info.id);
        assert_eq!(parsed.title, info.title);
        assert_eq!(parsed.geometry.width, info.geometry.width);
    }

    #[test]
    fn test_workspace_info_serialization() {
        let info = WorkspaceInfo {
            id: 0,
            name: "Workspace 1".to_string(),
            active: true,
            layout_mode: "Tiling".to_string(),
            window_count: 3,
        };
        let json = serde_json::to_string(&info).unwrap();
        let parsed: WorkspaceInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, info.id);
        assert_eq!(parsed.name, info.name);
        assert_eq!(parsed.active, info.active);
    }
}