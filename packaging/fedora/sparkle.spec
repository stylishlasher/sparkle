Name:           sparkle
Version:        0.1.0
Release:        1%{?dist}
Summary:        Fast Wayland compositor with three layout modes (Tiling, Scrolling, Infinite)

License:        MIT
URL:            https://github.com/stylishlasher/sparkle
Source0:        https://github.com/stylishlasher/sparkle/archive/refs/tags/v%{version}/sparkle-%{version}.tar.gz
Source1:        sparkle.desktop

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  wayland-devel
BuildRequires:  wayland-protocols-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  libinput-devel
BuildRequires:  mesa-libEGL-devel
BuildRequires:  mesa-libgbm-devel
BuildRequires:  libseat-devel
BuildRequires:  systemd-devel
BuildRequires:  clang
BuildRequires:  cmake
BuildRequires:  pkgconfig
BuildRequires:  libdisplay-info-devel
BuildRequires:  libxcursor-devel
BuildRequires:  rust-toolchain

Requires:       wayland
Requires:       wayland-protocols
Requires:       libxkbcommon
Requires:       libinput
Requires:       mesa-libEGL
Requires:       mesa-libgbm
Requires:       libseat
Requires:       libdisplay-info
Requires:       libxcursor

%description
Sparkle is a fast Wayland compositor written in Rust with three layout modes:
- Tiling: BSP/dwindle-style binary space partitioning (like Hyprland)
- Scrolling: Horizontal column-based layout with smooth camera (like Niri)
- Infinite: 2D canvas with pan/zoom (like DriftWM)

Features:
- Hot-switchable layout modes (Super + Insert)
- Native Quickshell/Serpantinum compatibility via wlr-layer-shell and foreign-toplevel
- NDJSON IPC socket for external tools (sparkle msg CLI)
- Multi-monitor support with horizontal layout
- Session management via libseat (seatd/elogind/systemd compatible)
- Direct scanout for fullscreen windows
- Hardware cursor support
- Configuration in Luau (Lua 5.1 compatible)

%prep
%autosetup -p1 -n sparkle-%{version}

# Prepare cargo for offline build
cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"

%build
export RUSTUP_TOOLCHAIN=stable
export CARGO_TARGET_DIR=target
cargo build --release --features udev,winit --locked

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}/%{_bindir}
mkdir -p %{buildroot}/%{_datadir}/wayland-sessions
mkdir -p %{buildroot}/%{_docdir}/sparkle

# Install binary
install -Dm755 target/release/sparkle %{buildroot}%{_bindir}/sparkle

# Install Wayland session desktop file
install -Dm644 resources/sparkle.desktop %{buildroot}%{_datadir}/wayland-sessions/sparkle.desktop

# Install example config
mkdir -p %{buildroot}%{_docdir}/sparkle
install -Dm644 examples/config.luau %{buildroot}%{_docdir}/sparkle/config.luau.example

# Install documentation
install -Dm644 README.md %{buildroot}%{_docdir}/sparkle/README.md
install -Dm644 docs/SERPANTINUM.md %{buildroot}%{_docdir}/sparkle/SERPANTINUM.md

# Install signing key for verification
install -Dm644 sparkle_signing_key.pub %{buildroot}%{_docdir}/sparkle/sparkle_signing_key.pub
install -Dm644 allowed_signers %{buildroot}%{_docdir}/sparkle/allowed_signers

%files
%license LICENSE
%{_bindir}/sparkle
%{_datadir}/wayland-sessions/sparkle.desktop
%doc README.md docs/SERPANTINUM.md
%{_docdir}/sparkle/config.luau.example
%{_docdir}/sparkle/sparkle_signing_key.pub
%{_docdir}/sparkle/allowed_signers

%changelog
* Sun Dec 13 2026 nsolovenko2@gmail.com - 0.1.0-1
- Initial release