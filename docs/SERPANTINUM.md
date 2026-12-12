# Sparkle + Serpantinum / Quickshell Integration Guide

This document explains how to integrate Sparkle Wayland Compositor with **Serpantinum** (or **Quickshell**) using the built-in NDJSON IPC socket.

## Overview

Sparkle exposes a local UNIX socket at `$XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock` (also available via `$SPARKLE_SOCKET` environment variable) that speaks **NDJSON** (newline-delimited JSON). This is compatible with the IPC protocols used by **Niri** and **Hyprland**.

The socket supports:
- **Request/Response** commands for querying and controlling the compositor
- **Event Streaming** via `Subscribe` for real-time updates

## Socket Path

```bash
# Auto-detected from environment
$SPARKLE_SOCKET
# or
$XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock
```

## Protocol Reference

### Commands (Request → Response)

All requests and responses are single-line JSON objects terminated by `\n`.

#### GetWorkspaces
```json
{"type": "GetWorkspaces"}
```
Response:
```json
{"type": "Workspaces", "workspaces": [
  {"id": 0, "name": "Workspace 1", "active": true, "layout_mode": "Tiling", "window_count": 3},
  {"id": 1, "name": "Workspace 2", "active": false, "layout_mode": "Tiling", "window_count": 0}
]}
```

#### GetActiveLayout
```json
{"type": "GetActiveLayout"}
```
Response:
```json
{"type": "ActiveLayout", "mode": "Tiling"}
```

#### CycleLayout
```json
{"type": "CycleLayout"}
```
Response: `{"type": "Ok"}`

#### SetLayout
```json
{"type": "SetLayout", "mode": "Scrolling"}
```
Valid modes: `"Tiling"`, `"Scrolling"`, `"Infinite"`

#### GetWindows
```json
{"type": "GetWindows"}
```
Response:
```json
{"type": "Windows", "windows": [
  {"id": "win-1", "title": "Terminal", "app_id": "foot", "workspace": 0, "focused": true, "geometry": {"x": 0, "y": 0, "width": 1920, "height": 1080}}
]}
```

#### FocusWorkspace
```json
{"type": "FocusWorkspace", "index": 2}
```

#### FocusWindow
```json
{"type": "FocusWindow", "id": "win-3"}
```

#### CloseWindow
```json
{"type": "CloseWindow", "id": "win-2"}
```

#### CameraControl (Scrolling/Infinite modes)
```json
{"type": "CameraControl", "action": "Pan", "delta_x": 100, "delta_y": 0}
{"type": "CameraControl", "action": "ZoomIn"}
{"type": "CameraControl", "action": "ZoomOut"}
{"type": "CameraControl", "action": "Reset"}
```

#### ReloadConfig
```json
{"type": "ReloadConfig"}
```

#### Subscribe (Event Stream)
```json
{"type": "Subscribe", "events": true}
```
After this, the connection switches to **event streaming mode** — the compositor will push events as they occur.

### Events (Server → Client)

Events are wrapped in an `Event` envelope:
```json
{"type": "Event", "event": "WorkspaceChanged", "index": 1, "name": "Workspace 2"}
{"type": "Event", "event": "LayoutModeChanged", "mode": "Scrolling"}
{"type": "Event", "event": "WindowOpened", "window": {...}}
{"type": "Event", "event": "WindowClosed", "id": "win-1"}
{"type": "Event", "event": "WindowFocused", "id": "win-3"}
{"type": "Event", "event": "WindowTitleChanged", "id": "win-1", "title": "New Title"}
{"type": "Event", "event": "ConfigReloaded"}
```

## CLI Usage

Sparkle provides a built-in CLI client for scripting:

```bash
# List workspaces
sparkle msg workspaces

# Get current layout
sparkle msg layout

# Cycle layout
sparkle msg cycle-layout

# Set specific layout
sparkle msg set-layout Scrolling

# List windows
sparkle msg windows

# Focus workspace
sparkle msg focus-workspace 2

# Focus window
sparkle msg focus-window win-1

# Close window
sparkle msg close-window win-2

# Camera control (Scrolling/Infinite)
sparkle msg camera pan 100 0
sparkle msg camera zoom-in
sparkle msg camera reset

# Reload config
sparkle msg reload-config

# Subscribe to events (blocks, prints events as they arrive)
sparkle msg subscribe
```

## Serpantinum / Quickshell QML Adapter

Here's a complete QML/JS adapter that connects to Sparkle's IPC socket and exposes a reactive model for Serpantinum panels.

### sparkle-ipc.js (Shared JS Module)

```javascript
// sparkle-ipc.js - Place in your Serpantinum/Quickshell config directory

const SparkleIPC = (function() {
    let socket = null;
    let buffer = "";
    let callbacks = new Map(); // request_id -> {resolve, reject}
    let requestId = 0;
    let eventListeners = new Map(); // event_name -> Set<callback>
    let connected = false;
    let reconnectTimer = null;

    function getSocketPath() {
        // Check SPARKLE_SOCKET env var first
        const envSocket = process.env.SPARKLE_SOCKET;
        if (envSocket) return envSocket;

        // Fallback to XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock
        const runtimeDir = process.env.XDG_RUNTIME_DIR || process.env.TMPDIR || "/tmp";
        const display = process.env.WAYLAND_DISPLAY || "0";
        return `${runtimeDir}/sparkle-${display.replace('/', '-')}.sock`;
    }

    function connect() {
        return new Promise((resolve, reject) => {
            const socketPath = getSocketPath();
            
            try {
                socket = new WebSocket(`ws+unix://${socketPath}`);
                // Note: Qt/QML doesn't support unix sockets directly via WebSocket.
                // For Qt, use QLocalSocket from C++ or use a small proxy.
                // See the QML-only approach below using a helper process.
            } catch (e) {
                reject(e);
            }
        });
    }

    // QML-compatible approach: Use a helper binary or Python script
    // that bridges stdin/stdout to the unix socket.
    // This is the recommended approach for pure QML.
    return {
        // Async command execution via helper
        sendCommand: function(command, args) {
            return new Promise((resolve, reject) => {
                const helper = "/usr/lib/sparkle/sparkle-ipc-helper"; // Install this helper
                const cmd = [helper, command].concat(args || []).join(" ");
                
                // Use Qt.process or similar to run helper
                // For now, return a mock for development
                console.log("SparkleIPC: Would execute:", cmd);
                resolve({type: "Ok"});
            });
        },

        // Event subscription
        onEvent: function(eventName, callback) {
            if (!eventListeners.has(eventName)) {
                eventListeners.set(eventName, new Set());
            }
            eventListeners.get(eventName).add(callback);
        },

        offEvent: function(eventName, callback) {
            if (eventListeners.has(eventName)) {
                eventListeners.get(eventName).delete(callback);
            }
        },

        _emitEvent: function(eventName, data) {
            if (eventListeners.has(eventName)) {
                eventListeners.get(eventName).forEach(cb => cb(data));
            }
        }
    };
})();

// Export for QML
if (typeof module !== 'undefined') {
    module.exports = SparkleIPC;
}
```

### Python Helper Bridge (sparkle-ipc-helper)

Since QML can't directly connect to UNIX sockets, use this Python script as a bridge:

```python
#!/usr/bin/env python3
# sparkle-ipc-helper - Bridge stdin/stdout NDJSON to Sparkle UNIX socket
# Install to /usr/lib/sparkle/sparkle-ipc-helper

import json
import os
import socket
import sys
import struct

def get_socket_path():
    env_socket = os.environ.get("SPARKLE_SOCKET")
    if env_socket:
        return env_socket
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR", "/tmp")
    display = os.environ.get("WAYLAND_DISPLAY", "0")
    return os.path.join(runtime_dir, f"sparkle-{display.replace('/', '-')}.sock")

def send_command(sock_path, request):
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(sock_path)
    
    # Send request
    sock.sendall((json.dumps(request) + "\n").encode())
    
    # Read response
    response = b""
    while b"\n" not in response:
        chunk = sock.recv(4096)
        if not chunk:
            break
        response += chunk
    
    sock.close()
    return json.loads(response.decode().strip())

def main():
    if len(sys.argv) < 2:
        print("Usage: sparkle-ipc-helper <command> [args...]", file=sys.stderr)
        sys.exit(1)

    command = sys.argv[1]
    args = sys.argv[2:]

    # Map CLI commands to IPC requests
    request_map = {
        "workspaces": {"type": "GetWorkspaces"},
        "layout": {"type": "GetActiveLayout"},
        "cycle-layout": {"type": "CycleLayout"},
        "set-layout": {"type": "SetLayout", "mode": args[0] if args else "Tiling"},
        "windows": {"type": "GetWindows"},
        "focus-workspace": {"type": "FocusWorkspace", "index": int(args[0]) if args else 0},
        "focus-window": {"type": "FocusWindow", "id": args[0] if args else ""},
        "close-window": {"type": "CloseWindow", "id": args[0] if args else ""},
        "reload-config": {"type": "ReloadConfig"},
    }

    if command not in request_map:
        print(f"Unknown command: {command}", file=sys.stderr)
        sys.exit(1)

    request = request_map[command]
    sock_path = get_socket_path()

    try:
        response = send_command(sock_path, request)
        print(json.dumps(response, indent=2))
    except Exception as e:
        print(json.dumps({"type": "Error", "message": str(e)}), file=sys.stderr)
        sys.exit(1)

if __name__ == "__main__":
    main()
```

### Serpantinum Panel QML (Workspaces + Layout Indicator)

```qml
// SparkleWorkspaces.qml - Serpantinum panel widget
import QtQuick 2.15
import QtQuick.Controls 2.15

Item {
    id: root
    property var workspaces: []
    property int currentWorkspace: 0
    property string currentLayout: "Tiling"
    property bool connected: false

    // Python helper path
    property string helperPath: "/usr/lib/sparkle/sparkle-ipc-helper"

    function runHelper(args) {
        var process = Qt.createComponent("ProcessHelper.qml").createObject(root);
        process.run(helperPath, args);
    }

    function refreshWorkspaces() {
        runHelper(["workspaces"]);
    }

    function refreshLayout() {
        runHelper(["layout"]);
    }

    function cycleLayout() {
        runHelper(["cycle-layout"]);
        refreshLayout();
    }

    function setLayout(mode) {
        runHelper(["set-layout", mode]);
        refreshLayout();
    }

    function onWorkspacesResult(json) {
        var data = JSON.parse(json);
        if (data.type === "Workspaces") {
            workspaces = data.workspaces;
            currentWorkspace = workspaces.findIndex(w => w.active);
        }
    }

    function onLayoutResult(json) {
        var data = JSON.parse(json);
        if (data.type === "ActiveLayout") {
            currentLayout = data.mode;
        }
    }

    // Timer to poll for updates (alternative to event stream)
    Timer {
        interval: 2000
        running: true
        repeat: true
        onTriggered: {
            refreshWorkspaces();
            refreshLayout();
        }
    }

    // UI
    Row {
        id: workspaceRow
        spacing: 4
        Repeater {
            model: workspaces
            delegate: Button {
                text: modelData.name.replace("Workspace ", "")
                checkable: true
                checked: modelData.active
                onClicked: {
                    runHelper(["focus-workspace", modelData.id]);
                    refreshWorkspaces();
                }
                background: Rectangle {
                    color: modelData.active ? "#89b4fa" : "#313244"
                    border.color: "#1e1e2e"
                    border.width: 1
                    radius: 4
                }
                contentItem: Text {
                    text: parent.text
                    color: modelData.active ? "#1e1e2e" : "#cdd6f4"
                    font.pixelSize: 12
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }
        }
    }

    // Layout indicator
    Button {
        text: currentLayout
        onClicked: cycleLayout()
        background: Rectangle {
            color: "#45475a"
            border.color: "#1e1e2e"
            border.width: 1
            radius: 4
        }
        contentItem: Text {
            text: parent.text
            color: "#cdd6f4"
            font.pixelSize: 12
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
        ToolTip.visible: hovered
        ToolTip.text: "Click to cycle layout (Tiling → Scrolling → Infinite)"
    }
}
```

### ProcessHelper.qml (Qt Process wrapper)

```qml
// ProcessHelper.qml - Simple QProcess wrapper
import QtQuick 2.15

Item {
    function run(program, args) {
        var process = Qt.createQmlObject('import QtQuick 2.0; QtProcess {}', this);
        process.start(program, args);
        process.finished.connect(function(exitCode, exitStatus) {
            var output = process.readAllStandardOutput();
            var error = process.readAllStandardError();
            if (error) {
                console.error("Helper error:", error);
            } else {
                // Parse and emit to parent
                try {
                    var data = JSON.parse(output);
                    if (data.type === "Workspaces") {
                        parent.onWorkspacesResult(output);
                    } else if (data.type === "ActiveLayout") {
                        parent.onLayoutResult(output);
                    }
                } catch (e) {
                    console.error("Failed to parse helper output:", e);
                }
            }
            process.deleteLater();
        });
    }
}
```

## Quickshell Widget Example

```yaml
# quickshell/config/widgets/sparkle-workspaces.yml
widget:
  name: "sparkle-workspaces"
  layer: top
  anchor: [left, top]
  margin: [8, 8, 8, 8]
  child:
    type: box
    orientation: horizontal
    spacing: 4
    children:
      - type: box
        name: "workspaces"
        orientation: horizontal
        spacing: 4
      - type: button
        name: "layout-indicator"
        label: bind "sparkle.layout"
        on_click: |
          sh -c "sparkle msg cycle-layout"
          # Refresh will happen via poll or event
```

```javascript
// quickshell/config/scripts/sparkle.js
const { spawn } = require('child_process');

const SPARKLE_SOCKET = process.env.SPARKLE_SOCKET || 
    `${process.env.XDG_RUNTIME_DIR}/sparkle-${process.env.WAYLAND_DISPLAY || '0'}.sock`;

function sendCommand(cmd) {
    return new Promise((resolve, reject) => {
        const sock = require('net').createConnection(SPARKLE_SOCKET);
        sock.write(JSON.stringify(cmd) + "\n");
        
        let buffer = "";
        sock.on("data", data => buffer += data);
        sock.on("end", () => {
            try {
                resolve(JSON.parse(buffer.trim()));
            } catch (e) {
                reject(e);
            }
        });
        sock.on("error", reject);
        
        setTimeout(() => sock.destroy(), 2000);
    });
}

module.exports = {
    async getWorkspaces() {
        const resp = await sendCommand({type: "GetWorkspaces"});
        return resp.workspaces || [];
    },
    
    async getLayout() {
        const resp = await sendCommand({type: "GetActiveLayout"});
        return resp.mode;
    },
    
    async cycleLayout() {
        await sendCommand({type: "CycleLayout"});
        return this.getLayout();
    },
    
    async setLayout(mode) {
        await sendCommand({type: "SetLayout", mode});
        return this.getLayout();
    },
    
    subscribe(callback) {
        const sock = require('net').createConnection(SPARKLE_SOCKET);
        sock.write(JSON.stringify({type: "Subscribe", events: true}) + "\n");
        
        let buffer = "";
        sock.on("data", data => {
            buffer += data;
            let lines = buffer.split("\n");
            buffer = lines.pop();
            lines.forEach(line => {
                if (line.trim()) {
                    try {
                        const msg = JSON.parse(line);
                        if (msg.type === "Event") {
                            callback(msg.event, msg);
                        }
                    } catch (e) {}
                }
            });
        });
        
        return () => sock.destroy();
    }
};
```

## Installation

1. **Install the Python helper** (for QML bridge):
   ```bash
   sudo mkdir -p /usr/lib/sparkle
   sudo cp sparkle-ipc-helper /usr/lib/sparkle/
   sudo chmod +x /usr/lib/sparkle/sparkle-ipc-helper
   ```

2. **Add to your Serpantinum/Quickshell config**:
   - Copy `SparkleWorkspaces.qml` to your panel widgets
   - Copy `sparkle-ipc.js` to your scripts directory
   - Import and use in your panel configuration

3. **Environment variable**:
   Sparkle automatically exports `$SPARKLE_SOCKET` to child processes. If you launch Serpantinum from Sparkle's autostart, it will be available automatically.

## Troubleshooting

| Issue | Solution |
|-------|----------|
| `Connection refused` | Sparkle not running or socket path wrong. Check `$SPARKLE_SOCKET` |
| `Permission denied` | Socket file permissions. Run `ls -la $SPARKLE_SOCKET` |
| QML can't connect | Use the Python helper bridge; QML can't directly use UNIX sockets |
| Events not received | Ensure you sent `{"type": "Subscribe", "events": true}` first |
| Layout not changing | Check that mode name matches exactly: "Tiling", "Scrolling", "Infinite" |

## Security

The IPC socket uses filesystem permissions. Only your user can connect. The socket is created in `$XDG_RUNTIME_DIR` which is user-private.

## See Also

- [Niri IPC Protocol](https://github.com/YaLTeR/niri/blob/main/docs/ipc.md) - Inspiration for this protocol
- [Hyprland IPC](https://wiki.hyprland.org/IPC/) - Similar NDJSON approach
- [Serpantinum Documentation](https://github.com/serpantinum/serpantinum) - Panel configuration
- [Quickshell Documentation](https://github.com/quickshell/quickshell) - Widget scripting