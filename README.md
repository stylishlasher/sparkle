# Sparkle Wayland Compositor

**A fast, feature-rich Wayland compositor written in Rust with three switchable layout modes.**

---

## 📖 Overview

Sparkle is a modern Wayland compositor designed for users who want flexibility in window management. It features **three distinct layout modes** that can be switched at runtime, native integration with **Quickshell/Serpantinum** panels, and a powerful **NDJSON IPC** interface for external tools.

### ✨ Key Features

| Feature | Description |
|---------|-------------|
| **Three Layout Modes** | Tiling (Hyprland-style), Scrolling (Niri-style), Infinite (DriftWM-style) |
| **Hot Layout Switching** | `Super + Insert` cycles between modes instantly |
| **Quickshell/Serpantinum Native** | `wlr-layer-shell`, `foreign-toplevel`, `xdg-output` protocols |
| **NDJSON IPC** | `sparkle msg` CLI + event streaming for external tools |
| **Multi-Monitor** | Horizontal layout with independent workspaces per output |
| **Direct Scanout** | Zero-copy fullscreen for games/videos |
| **Session Management** | `libseat` (seatd/elogind/systemd compatible) |
| **Configuration** | Luau (Lua 5.1 compatible) with hot-reload |

---

## 🏗 Architecture

```
┌─────────────────────────────────────────────────────────────┐
│                    Sparkle Compositor                       │
├─────────────────────────────────────────────────────────────┤
│  Layout Engine                                              │
│  ├── Tiling (BSP/Dwindle)    ├── Scrolling (Columns)        │
│  ├── Infinite (2D Canvas)    └── Smooth 180ms animations    │
├─────────────────────────────────────────────────────────────┤
│  Protocols                                                  │
│  ├── wlr-layer-shell-v1      │  foreign-toplevel-list-v1    │
│  ├── xdg-output-manager-v1   │  zwp-linux-dmabuf-v1         │
│  └── NDJSON IPC (Unix socket)                               │
├─────────────────────────────────────────────────────────────┤
│  Backend                                                    │
│  ├── UDEV/DRM/GBM (TTY)      └── Winit (nested)             │
└─────────────────────────────────────────────────────────────┘
```

---

## 🚀 Quick Start

### Installation

#### From Source (Rust)
```bash
git clone https://github.com/stylishlasher/sparkle
cd sparkle

# Build with all features (TTY + nested)
cargo build --release --features udev,winit

# Or just nested mode (default)
cargo build --release
```

#### Distribution Packages
Build these locally from the files in `packaging/`:

| Distribution | Local build command |
|--------------|---------------------|
| **Void Linux** | `cd void-packages && ./xbps-src pkg sparkle` (template: `packaging/void/template`) |
| **Arch Linux** | `cd packaging/arch && makepkg -si` |
| **Fedora** | `cd packaging/fedora && rpmbuild -ba sparkle.spec` |
| **NixOS** | `nix run github:stylishlasher/sparkle` |

### Running

```bash
# Auto-detect (TTY or nested)
sparkle

# Force nested mode (inside existing Wayland/X11)
sparkle --winit

# Bare metal TTY mode (requires seatd/logind)
sparkle --tty

# Stop automatically after 20 seconds (testing/smoke runs)
sparkle --tty --exit-after 20
```

---

## ⌨️ Default Key Bindings

> **Mod key:** `Super` (Windows key) | **Toggle Layout:** `Super + Insert`

### Layout Modes
| Binding | Action |
|---------|--------|
| `Super + Insert` | Cycle layout: Tiling → Scrolling → Infinite |
| `Super + Ctrl + T` | Force Tiling mode |
| `Super + Ctrl + S` | Force Scrolling mode |
| `Super + Ctrl + I` | Force Infinite mode |

### Window Management
| Binding | Action |
|---------|--------|
| `Super + Return` | Open terminal |
| `Super + Shift + Q` | Close focused window |
| `Super + F` | Toggle fullscreen |
| `Super + Shift + F` | Toggle floating |

### Emergency Exit
| Binding | Action |
|---------|--------|
| `Ctrl + Alt + Backspace` | Stop compositor immediately |
| `Super + Shift + E` | Stop compositor immediately |

### Focus & Movement (Vim-style)
| Binding | Action |
|---------|--------|
| `Super + H/J/K/L` | Focus left/down/up/right |
| `Super + Shift + H/J/K/L` | Swap window left/down/up/right |

### Workspaces (1-9)
| Binding | Action |
|---------|--------|
| `Super + 1-9` | Switch to workspace |
| `Super + Shift + 1-9` | Move window to workspace |

### Layout-Specific

**Tiling (Hyprland-style)**
| Binding | Action |
|---------|--------|
| `Super + Shift + =` | Resize main area larger |
| `Super + Shift + -` | Resize main area smaller |
| `Super + Shift + Space` | Toggle split direction |

**Scrolling (Niri-style columns)**
| Binding | Action |
|---------|--------|
| `Super + N` | New column |
| `Super + C` | Next column width |
| `Super + Shift + C` | Add window to column |

**Infinite (DriftWM-style 2D canvas)**
| Binding | Action |
|---------|--------|
| `Super + Arrow Keys` | Pan camera |
| `Super + = / -` | Zoom in/out |
| `Super + 0` | Reset view |

### System
| Binding | Action |
|---------|--------|
| `Super + Shift + R` | Reload config |
| `Super + Shift + Escape` | Quit compositor |

---

## 🖥 Layout Modes Explained

### 1. Tiling (BSP/Dwindle) — *Default*
Binary space partitioning with a main area and stack. Windows are recursively split to maximize screen usage.

```
┌─────────────────────────────────────┐
│              Main (60%)             │
├─────────────┬───────────────────────┤
│  Stack 1    │      Stack 2          │
│  (20%)      │       (20%)           │
└─────────────┴───────────────────────┘
```

### 2. Scrolling (Columns) — *Niri-style*
Horizontal infinite canvas of columns. Each column is a vertical stack. Smooth horizontal camera follows focus.

```
Column 1     Column 2     Column 3     ...
┌───────┐  ┌───────┐  ┌───────┐
│ Win 1 │  │ Win 3 │  │ Win 5 │  →  (pan right)
│ Win 2 │  │ Win 4 │  │ Win 6 │
└───────┘  └───────┘  └───────┘
```

### 3. Infinite (2D Canvas) — *DriftWM-style*
Infinite 2D plane with pan/zoom. Windows positioned freely in world coordinates.

```
          ↑ Pan Up
          │
← Pan Left    Pan Right →
          │
          ↓ Pan Down
         Zoom: +/- / Scroll
```

---

## 🔌 IPC & Integration

### NDJSON Unix Socket
Socket path: `$XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock`  
Also exported as `$SPARKLE_SOCKET` for child processes.

### CLI Client (`sparkle msg`)
```bash
# Query workspaces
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

# Focus window by ID
sparkle msg focus-window win-3

# Camera control (Scrolling/Infinite)
sparkle msg camera pan 100 0
sparkle msg camera zoom-in

# Subscribe to events (blocks, streams NDJSON)
sparkle msg subscribe
```

### Request/Response (NDJSON)
```json
{"type": "GetWorkspaces"}
→ {"type": "Workspaces", "workspaces": [{"id": 0, "name": "1: main", "active": true, "layout_mode": "Tiling", "window_count": 3}]}

{"type": "SetLayout", "mode": "Scrolling"}
→ {"type": "Ok"}

{"type": "Subscribe", "events": true}
→ {"type": "Event", "event": "WorkspaceChanged", "index": 1, "name": "2: web"}
```

### Event Stream
| Event | Payload |
|-------|---------|
| `WorkspaceChanged` | `{"index": 1, "name": "2: web"}` |
| `LayoutModeChanged` | `{"mode": "Scrolling"}` |
| `WindowOpened` | `{"window": {...}}` |
| `WindowClosed` | `{"id": "win-3"}` |
| `WindowFocused` | `{"id": "win-1"}` |
| `WindowTitleChanged` | `{"id": "win-1", "title": "New Title"}` |
| `ConfigReloaded` | `{}` |

---

## 🎨 Quickshell/Serpantinum Integration

Sparkle provides **first-class support** for Quickshell/Serpantinum panels via standard Wayland protocols:

- **`wlr-layer-shell-v1`** — Panels, bars, launchers (Background/Bottom/Top/Overlay layers)
- **`foreign-toplevel-list-v1`** — Window lists, taskbars, docks
- **`xdg-output-manager-v1`** — Correct logical monitor sizes for HiDPI

### Example: QML/JS Adapter
```javascript
// sparkle-ipc.js (see docs/SERPANTINUM.md for full example)
const SparkleIPC = {
  async sendCommand(cmd) { ... },
  onEvent: (eventName, callback) => { ... }
};

// In your Quickshell panel:
SparkleIPC.onEvent("WorkspaceChanged", (e) => updateWorkspaceIndicator(e.index));
SparkleIPC.sendCommand({type: "GetWorkspaces"}).then(updateUI);
```

See **[docs/SERPANTINUM.md](docs/SERPANTINUM.md)** for complete QML/JS adapter and Quickshell widget examples.

---

## ⚙️ Configuration

Configuration file: `~/.config/sparkle/config.luau` (Luau/Lua 5.1 syntax)

```lua
config = {
  layout_mode = "Tiling",     -- "Tiling" | "Scrolling" | "Infinite"
  mod_key = "Super",
  terminal = "foot",
  gap = 10,
  border_width = 2,
  focused_border_color = "#89b4fa",
  unfocused_border_color = "#313244",

  autostart = { "serpantinumd start" },

  keyboard = {
    layout = "us,ru",
    options = "grp:alt_shift_toggle,caps:escape",
  },

  experimental = {
    direct_scanout = true,
    damage_tracking = true,
  },
}
```

See **[examples/config.luau](examples/config.luau)** for fully documented example with all options.

---

## 📦 Distribution Packaging

| Distribution | Status | Location |
|--------------|--------|----------|
| **Void Linux** | ✅ Template | `packaging/void/template` |
| **Arch Linux** | ✅ PKGBUILD | `packaging/arch/PKGBUILD` |
| **Fedora** | ✅ RPM Spec | `packaging/fedora/sparkle.spec` |
| **NixOS** | ✅ Flake | `flake.nix` + `packaging/nix/flake.nix` |

### Building Packages
```bash
# Void Linux (xbps-src)
cd void-packages && ./xbps-src pkg sparkle

# Arch Linux
cd packaging/arch && makepkg -si

# Fedora
cd packaging/fedora && rpmbuild -ba sparkle.spec

# NixOS
nix build .#sparkle
# Or add to configuration.nix:
# { programs.sparkle.enable = true; }
```

---

## ✅ Verifying Releases

All releases are cryptographically signed with **ED25519** key.

### Public Key
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMrytpVdXoJOWNFDz6gMnthnCyBff4XZgMFoHprCTSnY sparkle-wm-agent
```
File: `sparkle_signing_key.pub` | Allowed signers: `allowed_signers`

### Verification
```bash
# 1. Download release artifacts + SHA256SUMS + SHA256SUMS.sig

# 2. Verify checksums
sha256sum -c SHA256SUMS

# 3. Verify signature
ssh-keygen -Y verify -f allowed_signers \
    -I sparkle-wm-agent -n file \
    -s SHA256SUMS.sig < SHA256SUMS
```

---

## 🛠 Development

### Building
```bash
# Debug build
cargo build --features udev,winit

# Release build
cargo build --release --features udev,winit --locked

# Tests
cargo test --features udev,winit --locked
```

### Requirements
- Rust 1.75+ (stable)
- Wayland protocols, libxkbcommon, libinput
- Mesa (EGL/GBM), libseat, libdisplay-info
- systemd/libseat (for TTY mode)

### Project Structure
```
src/
├── main.rs              # Entry point, backend selection
├── state.rs             # Compositor state, IPC handlers
├── backends/udev.rs     # UDEV/DRM/GBM/libseat backend
├── layout/              # Three layout engines
│   ├── mod.rs           # LayoutEngine trait
│   ├── tiling.rs        # BSP/Dwindle
│   ├── scrolling.rs     # Column-based
│   └── infinite.rs      # 2D canvas
├── ipc/                 # NDJSON IPC + CLI
├── config/luau.rs       # Luau config loader
└── cursor.rs            # Hardware cursor
```

---

## 📄 License

MIT License — see [LICENSE](LICENSE) for details.

---

## 🙏 Acknowledgments

- **Smithay** — Wayland compositor framework
- **Anvil** — Reference implementation
- **Niri/Hyprland/DriftWM** — Layout inspiration
- **Quickshell/Serpantinum** — Panel integration
- **Seatd/libseat** — Session management

---

## 🇷🇺 Русская версия

# Sparkle Wayland Композитор

**Быстрый, функциональный Wayland-композитор на Rust с тремя переключаемыми режимами раскладки.**

---

## 📖 Обзор

Sparkle — современный Wayland-композитор для пользователей, ценящих гибкость в управлении окнами. Особенности: **три режима раскладки** с переключением на лету, нативная интеграция с **Quickshell/Serpantinum** панелями и мощный **NDJSON IPC** интерфейс.

### ✨ Ключевые особенности

| Возможность | Описание |
|-------------|----------|
| **Три режима раскладки** | Tiling (Hyprland), Scrolling (Niri), Infinite (DriftWM) |
| **Горячее переключение** | `Super + Insert` циклически меняет режимы |
| **Quickshell/Serpantinum** | `wlr-layer-shell`, `foreign-toplevel`, `xdg-output` |
| **NDJSON IPC** | `sparkle msg` CLI + стриминг событий |
| **Мультимонитор** | Горизонтальная компоновка, независимые воркспейсы |
| **Direct Scanout** | Нулевое копирование для фуллскрин игр/видео |
| **Управление сессией** | `libseat` (seatd/elogind/systemd) |
| **Конфигурация** | Luau (Lua 5.1) с горячей перезагрузкой |

---

## 🚀 Быстрый старт

### Установка

#### Из исходников (Rust)
```bash
git clone https://github.com/stylishlasher/sparkle
cd sparkle

# Сборка со всеми фичами (TTY + вложенный)
cargo build --release --features udev,winit

# Только вложенный режим (по умолчанию)
cargo build --release
```

#### Пакеты дистрибутивов
Соберите локально из файлов в `packaging/`:

| Дистрибутив | Команда локальной сборки |
|-------------|--------------------------|
| **Void Linux** | `cd void-packages && ./xbps-src pkg sparkle` (шаблон: `packaging/void/template`) |
| **Arch Linux** | `cd packaging/arch && makepkg -si` |
| **Fedora** | `cd packaging/fedora && rpmbuild -ba sparkle.spec` |
| **NixOS** | `nix run github:stylishlasher/sparkle` |

### Запуск

```bash
# Автоопределение (TTY или вложенный)
sparkle

# Принудительно вложенный (внутри Wayland/X11)
sparkle --winit

# Голое железо TTY (нужен seatd/logind)
sparkle --tty
```

---

## ⌨️ Горячие клавиши (по умолчанию)

> **Mod:** `Super` (Win) | **Смена режима:** `Super + Insert`

### Режимы раскладки
| Клавиши | Действие |
|---------|----------|
| `Super + Insert` | Цикл: Tiling → Scrolling → Infinite |
| `Super + Ctrl + T` | Принудительно Tiling |
| `Super + Ctrl + S` | Принудительно Scrolling |
| `Super + Ctrl + I` | Принудительно Infinite |

### Управление окнами
| Клавиши | Действие |
|---------|----------|
| `Super + Return` | Терминал |
| `Super + Shift + Q` | Закрыть окно |
| `Super + F` | Полноэкранный режим |
| `Super + Shift + F` | Режим плавающего окна |

### Фокус и перемещение (Vim-style)
| Клавиши | Действие |
|---------|----------|
| `Super + H/J/K/L` | Фокус влево/вниз/вверх/вправо |
| `Super + Shift + H/J/K/L` | Переместить окно влево/вниз/вверх/вправо |

### Воркспейсы (1-9)
| Клавиши | Действие |
|---------|----------|
| `Super + 1-9` | Переключить воркспейс |
| `Super + Shift + 1-9` | Переместить окно на воркспейс |

### Специфичные для режимов

**Tiling (как Hyprland)**
| Клавиши | Действие |
|---------|----------|
| `Super + Shift + =` | Увеличить главную область |
| `Super + Shift + -` | Уменьшить главную область |
| `Super + Shift + Space` | Переключить направление split |

**Scrolling (как Niri)**
| Клавиши | Действие |
|---------|----------|
| `Super + N` | Новая колонка |
| `Super + C` | Следующая ширина колонки |
| `Super + Shift + C` | Добавить окно в колонку |

**Infinite (как DriftWM)**
| Клавиши | Действие |
|---------|----------|
| `Super + Стрелки` | Панорамирование камеры |
| `Super + = / -` | Зум in/out |
| `Super + 0` | Сброс вида |

### Система
| Клавиши | Действие |
|---------|----------|
| `Super + Shift + R` | Перезагрузить конфиг |
| `Super + Shift + Escape` | Выход из композитора |

---

## 🔌 IPC и интеграция

### NDJSON Unix сокет
Путь: `$XDG_RUNTIME_DIR/sparkle-$WAYLAND_DISPLAY.sock`  
Также экспортируется как `$SPARKLE_SOCKET` для дочерних процессов.

### CLI клиент (`sparkle msg`)
```bash
# Список воркспейсов
sparkle msg workspaces

# Текущий режим
sparkle msg layout

# Цикл режимов
sparkle msg cycle-layout

# Установить режим
sparkle msg set-layout Scrolling

# Список окон
sparkle msg windows

# Фокус воркспейса
sparkle msg focus-workspace 2

# Фокус окна по ID
sparkle msg focus-window win-3

# Камера (Scrolling/Infinite)
sparkle msg camera pan 100 0
sparkle msg camera zoom-in

# Подписка на события (блокирует, стримит NDJSON)
sparkle msg subscribe
```

### Запрос/Ответ (NDJSON)
```json
{"type": "GetWorkspaces"}
→ {"type": "Workspaces", "workspaces": [{"id": 0, "name": "1: main", "active": true, "layout_mode": "Tiling", "window_count": 3}]}

{"type": "SetLayout", "mode": "Scrolling"}
→ {"type": "Ok"}

{"type": "Subscribe", "events": true}
→ {"type": "Event", "event": "WorkspaceChanged", "index": 1, "name": "2: web"}
```

### Поток событий
| Событие | Данные |
|---------|--------|
| `WorkspaceChanged` | `{"index": 1, "name": "2: web"}` |
| `LayoutModeChanged` | `{"mode": "Scrolling"}` |
| `WindowOpened` | `{"window": {...}}` |
| `WindowClosed` | `{"id": "win-3"}` |
| `WindowFocused` | `{"id": "win-1"}` |
| `WindowTitleChanged` | `{"id": "win-1", "title": "New Title"}` |
| `ConfigReloaded` | `{}` |

---

## 🎨 Интеграция с Quickshell/Serpantinum

Sparkle обеспечивает **нативную поддержку** для панелей Quickshell/Serpantinum через стандартные Wayland-протоколы:

- **`wlr-layer-shell-v1`** — Панели, бары, лаунчеры (слои Background/Bottom/Top/Overlay)
- **`foreign-toplevel-list-v1`** — Списки окон, таскбары, доки
- **`xdg-output-manager-v1`** — Корректные логические размеры мониторов для HiDPI

### Пример QML/JS адаптера
```javascript
// sparkle-ipc.js (полный пример в docs/SERPANTINUM.md)
const SparkleIPC = {
  async sendCommand(cmd) { ... },
  onEvent: (eventName, callback) => { ... }
};

// В панели Quickshell:
SparkleIPC.onEvent("WorkspaceChanged", (e) => updateWorkspaceIndicator(e.index));
SparkleIPC.sendCommand({type: "GetWorkspaces"}).then(updateUI);
```

Полный пример см. в **[docs/SERPANTINUM.md](docs/SERPANTINUM.md)**.

---

## ⚙️ Конфигурация

Файл: `~/.config/sparkle/config.luau` (Luau/Lua 5.1)

```lua
config = {
  layout_mode = "Tiling",     -- "Tiling" | "Scrolling" | "Infinite"
  mod_key = "Super",
  terminal = "foot",
  gap = 10,
  border_width = 2,
  focused_border_color = "#89b4fa",
  unfocused_border_color = "#313244",

  autostart = { "serpantinumd start" },

  keyboard = {
    layout = "us,ru",
    options = "grp:alt_shift_toggle,caps:escape",
  },

  experimental = {
    direct_scanout = true,
    damage_tracking = true,
  },
}
```

Полный пример см. в **[examples/config.luau](examples/config.luau)**.

---

## 📦 Упаковка под дистрибутивы

| Дистрибутив | Статус | Путь |
|-------------|--------|------|
| **Void Linux** | ✅ Template | `packaging/void/template` |
| **Arch Linux** | ✅ PKGBUILD | `packaging/arch/PKGBUILD` |
| **Fedora** | ✅ RPM Spec | `packaging/fedora/sparkle.spec` |
| **NixOS** | ✅ Flake | `flake.nix` + `packaging/nix/flake.nix` |

### Сборка пакетов
```bash
# Void Linux (xbps-src)
cd void-packages && ./xbps-src pkg sparkle

# Arch Linux
cd packaging/arch && makepkg -si

# Fedora
cd packaging/fedora && rpmbuild -ba sparkle.spec

# NixOS
nix build .#sparkle
# Или в configuration.nix:
# { programs.sparkle.enable = true; }
```

---

## ✅ Верификация релизов

Все релизы подписаны **ED25519** ключом.

### Публичный ключ
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMrytpVdXoJOWNFDz6gMnthnCyBff4XZgMFoHprCTSnY sparkle-wm-agent
```
Файл: `sparkle_signing_key.pub` | Разрешенные подписанты: `allowed_signers`

### Проверка
```bash
# 1. Скачайте артефакты + SHA256SUMS + SHA256SUMS.sig

# 2. Проверьте чексуммы
sha256sum -c SHA256SUMS

# 3. Проверьте подпись
ssh-keygen -Y verify -f allowed_signers \
    -I sparkle-wm-agent -n file \
    -s SHA256SUMS.sig < SHA256SUMS
```

---

## 🛠 Разработка

### Сборка
```bash
# Debug
cargo build --features udev,winit

# Release
cargo build --release --features udev,winit --locked

# Тесты
cargo test --features udev,winit --locked
```

### Требования
- Rust 1.75+ (stable)
- Wayland protocols, libxkbcommon, libinput
- Mesa (EGL/GBM), libseat, libdisplay-info
- systemd/libseat (для TTY режима)

### Структура проекта
```
src/
├── main.rs              # Точка входа, выбор бэкенда
├── state.rs             # Состояние композитора, IPC
├── backends/udev.rs     # UDEV/DRM/GBM/libseat бэкенд
├── layout/              # Три движка раскладки
│   ├── mod.rs           # LayoutEngine trait
│   ├── tiling.rs        # BSP/Dwindle
│   ├── scrolling.rs     # Колонки
│   └── infinite.rs      # 2D холст
├── ipc/                 # NDJSON IPC + CLI
├── config/luau.rs       # Загрузчик Luau конфига
└── cursor.rs            # Аппаратный курсор
```

---

## 📄 Лицензия

MIT License — см. [LICENSE](LICENSE).

---

## 🙏 Благодарности

- **Smithay** — Wayland фреймворк для композиторов
- **Anvil** — Референсная реализация
- **Niri/Hyprland/DriftWM** — Вдохновение для режимов
- **Quickshell/Serpantinum** — Интеграция с панелями
- **Seatd/libseat** — Управление сессиями

---

*Sparkle — светящийся будущий Wayland-композитор для энтузиастов.* ✨
