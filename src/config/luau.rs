use crate::layout::LayoutMode;
use mlua::{Lua, Table, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing::info;

#[derive(Debug, Clone)]
pub struct Config {
    pub layout_mode: LayoutMode,
    pub mod_key: String,
    pub terminal: String,
    pub gap: u32,
    pub border_width: u32,
    pub focused_border_color: String,
    pub unfocused_border_color: String,
    pub autostart: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            layout_mode: LayoutMode::Tiling,
            mod_key: "Super".to_string(),
            terminal: "foot".to_string(),
            gap: 10,
            border_width: 2,
            focused_border_color: "#89b4fa".to_string(),
            unfocused_border_color: "#313244".to_string(),
            autostart: vec!["serpantinumd start".to_string()],
        }
    }
}

/// Tracks which autostart commands have been executed to prevent re-running on hot-reload
lazy_static::lazy_static! {
    static ref AUTOSTART_EXECUTED: Mutex<std::collections::HashSet<String>> = Mutex::new(std::collections::HashSet::new());
}

pub fn load_config() -> anyhow::Result<Config> {
    let config_path = get_config_path();
    let lua = Lua::new();

    // Load default config first
    let mut config = Config::default();

    if config_path.exists() {
        info!("Loading config from: {:?}", config_path);
        let source = std::fs::read_to_string(&config_path)?;

        lua.load(&source).exec()?;

        let globals = lua.globals();
        let table: Table = globals.get("config")?;
        config = parse_config_table(&lua, table)?;
    } else {
        info!("Config file not found, using defaults. Create one at: {:?}", config_path);
    }

    Ok(config)
}

/// Execute autostart commands, skipping those already executed
pub fn execute_autostart(config: &Config) {
    let mut executed = AUTOSTART_EXECUTED.lock().unwrap();
    for cmd in &config.autostart {
        if !executed.contains(cmd) {
            info!("Executing autostart command: {}", cmd);
            std::process::Command::new("sh")
                .arg("-c")
                .arg(cmd)
                .spawn()
                .ok();
            executed.insert(cmd.clone());
        }
    }
}

fn get_config_path() -> PathBuf {
    if let Ok(config_dir) = std::env::var("XDG_CONFIG_HOME") {
        PathBuf::from(config_dir).join("sparkle").join("config.luau")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("sparkle").join("config.luau")
    } else {
        PathBuf::from("/etc/sparkle/config.luau")
    }
}

fn parse_config_table(lua: &Lua, table: Table) -> anyhow::Result<Config> {
    let mut config = Config::default();

    if let Ok(val) = table.get::<String, String>("layout_mode".to_string()) {
        config.layout_mode = match val.as_str() {
            "Tiling" => LayoutMode::Tiling,
            "Scrolling" => LayoutMode::Scrolling,
            "Infinite" => LayoutMode::Infinite,
            _ => config.layout_mode,
        };
    }

    if let Ok(val) = table.get::<String, String>("mod_key".to_string()) {
        config.mod_key = val;
    }

    if let Ok(val) = table.get::<String, String>("terminal".to_string()) {
        config.terminal = val;
    }

    if let Ok(val) = table.get::<String, u32>("gap".to_string()) {
        config.gap = val;
    }

    if let Ok(val) = table.get::<String, u32>("border_width".to_string()) {
        config.border_width = val;
    }

    if let Ok(val) = table.get::<String, String>("focused_border_color".to_string()) {
        config.focused_border_color = val;
    }

    if let Ok(val) = table.get::<String, String>("unfocused_border_color".to_string()) {
        config.unfocused_border_color = val;
    }

    // Parse autostart array
    if let Ok(autostart) = table.get::<String, Vec<String>>("autostart".to_string()) {
        config.autostart = autostart;
    }

    // Parse keybindings
    if let Ok(bindings) = table.get::<String, Table>("bindings".to_string()) {
        for pair in bindings.pairs::<String, Value>() {
            let (key, value) = pair?;
            if key == "toggle_layout" {
                if let Value::String(s) = value {
                    info!("Custom toggle_layout binding: {}", s.to_str()?);
                }
            }
        }
    }

    Ok(config)
}

pub fn default_config_luau() -> &'static str {
    // Use a raw string with custom delimiter to avoid Rust 2021 prefix issues
    r###"-- Sparkle Wayland Compositor Configuration
-- This file uses Luau syntax (compatible with Lua 5.1)

config = {
    -- Layout mode: "Tiling", "Scrolling", or "Infinite"
    layout_mode = "Tiling",

    -- Modifier key for keybindings: "Super", "Alt", "Control"
    mod_key = "Super",

    -- Default terminal emulator
    terminal = "foot",

    -- Gap between windows in pixels
    gap = 10,

    -- Border width in pixels
    border_width = 2,

    -- Border colors (hex format)
    focused_border_color = "#89b4fa",
    unfocused_border_color = "#313244",

    -- Autostart commands (run once at startup, not on hot-reload)
    autostart = {
        "serpantinumd start",
        -- "waybar",
        -- "nm-applet --indicator",
    },

    -- Key bindings
    bindings = {
        -- Toggle layout mode (default: Super + Insert)
        toggle_layout = "Super+Insert",

        -- Launch terminal (default: Super + Return)
        terminal = "Super+Return",

        -- Close focused window (default: Super+Shift+Q)
        close = "Super+Shift+Q",

        -- Focus windows (default: Super + H/J/K/L)
        focus_left = "Super+H",
        focus_down = "Super+J",
        focus_up = "Super+K",
        focus_right = "Super+L",

        -- Move windows (default: Super+Shift + H/J/K/L)
        move_left = "Super+Shift+H",
        move_down = "Super+Shift+J",
        move_up = "Super+Shift+K",
        move_right = "Super+Shift+L",
    },

    -- Workspace settings
    workspaces = {
        -- Number of workspaces
        count = 10,

        -- Default layout per workspace (indexed from 1)
        -- layouts = { "Tiling", "Scrolling", "Infinite" },
    },

    -- Output settings
    outputs = {
        -- Example output configuration:
        -- ["eDP-1"] = {
        --     mode = "1920x1080@60",
        --     scale = 1,
        --     transform = "normal",
        -- },
    },
}

return config
"###
}