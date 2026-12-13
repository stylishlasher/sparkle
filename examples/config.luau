--[[
  Sparkle Wayland Compositor - Example Configuration
  ==================================================
  
  This file uses Luau syntax (compatible with Lua 5.1).
  Copy this file to ~/.config/sparkle/config.luau and customize as needed.
  
  All settings are optional - defaults are shown in comments.
--]]

config = {
  -- ============================================
  -- CORE SETTINGS
  -- ============================================
  
  -- Layout mode: "Tiling", "Scrolling", or "Infinite"
  -- Tiling:    BSP/dwindle-style binary space partitioning (like Hyprland)
  -- Scrolling: Horizontal column-based layout with smooth camera (like Niri)
  -- Infinite:  2D canvas with pan/zoom (like DriftWM)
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
  
  -- ============================================
  -- KEY BINDINGS
  -- ============================================
  -- Format: "Modifier+Key" or "Modifier+Shift+Key"
  -- Available modifiers: Super, Alt, Control, Shift
  -- Available keys: standard key names (Return, Q, H, J, K, L, etc.)
  
  bindings = {
    -- Layout management
    toggle_layout = "Super+Insert",        -- Cycle: Tiling → Scrolling → Infinite
    set_layout_tiling = "Super+Control+T", -- Force Tiling mode
    set_layout_scrolling = "Super+Control+S", -- Force Scrolling mode
    set_layout_infinite = "Super+Control+I",  -- Force Infinite mode
    
    -- Terminal and apps
    terminal = "Super+Return",
    launcher = "Super+Space",              -- Application launcher (e.g., rofi, fuzzel)
    
    -- Window management
    close = "Super+Shift+Q",
    fullscreen = "Super+F",
    floating = "Super+Shift+F",
    
    -- Focus movement (Vim-style)
    focus_left = "Super+H",
    focus_down = "Super+J",
    focus_up = "Super+K",
    focus_right = "Super+L",
    
    -- Window swapping (Shift + Vim-style)
    swap_left = "Super+Shift+H",
    swap_down = "Super+Shift+J",
    swap_up = "Super+Shift+K",
    swap_right = "Super+Shift+L",
    
    -- Tiling-specific: resize main area
    resize_main_larger = "Super+Shift+Equal",    -- Super+Shift+=
    resize_main_smaller = "Super+Shift+Minus",   -- Super+Shift+-
    toggle_split = "Super+Shift+Space",          -- Toggle horizontal/vertical split
    
    -- Scrolling-specific (Niri-style columns)
    new_column = "Super+N",
    next_column_width = "Super+C",
    add_to_column = "Super+Shift+C",
    
    -- Infinite-specific (DriftWM-style 2D canvas)
    pan_left = "Super+Left",
    pan_right = "Super+Right",
    pan_up = "Super+Up",
    pan_down = "Super+Down",
    zoom_in = "Super+Equal",      -- Super+=
    zoom_out = "Super+Minus",     -- Super+-
    reset_view = "Super+0",
    
    -- Workspace management (1-9)
    workspace_1 = "Super+1",
    workspace_2 = "Super+2",
    workspace_3 = "Super+3",
    workspace_4 = "Super+4",
    workspace_5 = "Super+5",
    workspace_6 = "Super+6",
    workspace_7 = "Super+7",
    workspace_8 = "Super+8",
    workspace_9 = "Super+9",
    
    -- Move window to workspace (Shift + number)
    move_to_workspace_1 = "Super+Shift+1",
    move_to_workspace_2 = "Super+Shift+2",
    move_to_workspace_3 = "Super+Shift+3",
    move_to_workspace_4 = "Super+Shift+4",
    move_to_workspace_5 = "Super+Shift+5",
    move_to_workspace_6 = "Super+Shift+6",
    move_to_workspace_7 = "Super+Shift+7",
    move_to_workspace_8 = "Super+Shift+8",
    move_to_workspace_9 = "Super+Shift+9",
    
    -- System
    reload_config = "Super+Shift+R",
    quit = "Super+Shift+Escape",
  },
  
  -- ============================================
  -- WORKSPACE SETTINGS
  -- ============================================
  
  workspaces = {
    -- Number of workspaces (1-9)
    count = 9,
    
    -- Default layout per workspace (indexed from 1)
    -- layouts = { "Tiling", "Scrolling", "Infinite" },
    
    -- Workspace names (optional, for display in bars)
    names = {
      "1: main",
      "2: web",
      "3: code",
      "4: term",
      "5: chat",
      "6: media",
      "7: sys",
      "8: misc",
      "9: tmp",
    },
  },
  
  -- ============================================
  -- OUTPUT / MONITOR SETTINGS
  -- ============================================
  
  outputs = {
    -- Example output configuration:
    -- ["eDP-1"] = {
    --     mode = "1920x1080@60",
    --     scale = 1,
    --     transform = "normal",
    --     position = { x = 0, y = 0 },
    -- },
    -- ["HDMI-A-1"] = {
    --     mode = "2560x1440@144",
    --     scale = 1,
    --     transform = "normal",
    --     position = { x = 1920, y = 0 },
    -- },
  },
  
  -- ============================================
  -- AUTOSTART COMMANDS
  -- ============================================
  -- These run once at startup (not on config reload)
  -- Use for: bar/panel, notification daemon, polkit agent, etc.
  
  autostart = {
    "serpantinumd start",
    -- "waybar -c ~/.config/waybar/config.sparkle.jsonc",
    -- "mako",
    -- "polkit-gnome-authentication-agent-1",
    -- "nm-applet --indicator",
    -- "blueman-applet",
  },
  
  -- ============================================
  -- KEYBOARD / INPUT SETTINGS
  -- ============================================
  
  keyboard = {
    -- XKB layout (e.g., "us", "us,ru", "de", "fr")
    layout = "us,ru",
    
    -- XKB variant (e.g., "dvorak", "colemak", "qwerty")
    variant = "",
    
    -- XKB options (e.g., "grp:alt_shift_toggle", "caps:escape")
    options = "grp:alt_shift_toggle,caps:escape",
    
    -- Repeat rate (delay in ms, interval in ms)
    repeat_delay = 250,
    repeat_rate = 30,
  },
  
  -- ============================================
  -- CURSOR SETTINGS
  -- ============================================
  
  cursor = {
    -- Cursor theme name (must be installed in /usr/share/icons or ~/.icons)
    theme = "default",
    
    -- Cursor size in pixels
    size = 24,
  },
  
  -- ============================================
  -- EXPERIMENTAL / ADVANCED
  -- ============================================
  
  experimental = {
    -- Enable direct scanout for fullscreen windows (bypasses compositor)
    direct_scanout = true,
    
    -- Enable damage tracking (only redraw changed regions)
    damage_tracking = true,
    
    -- VBlank throttling (prevents over-rendering)
    vblank_throttle = true,
  },
}

return config