{
  description = "Sparkle - Fast Wayland compositor with three layout modes";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils, ... }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs {
          inherit system;
          config = { allowUnfree = true; };
        };

        sparkle = pkgs.rustPlatform.buildRustPackage {
          pname = "sparkle";
          version = "0.1.0";
          src = self;
          cargoSha256 = "";  # Will be filled by cargo2nix or nix-prefetch
          nativeBuildInputs = with pkgs; [
            pkgconf
            rustc
            cargo
          ];
          buildInputs = with pkgs; [
            wayland
            wayland-protocols
            libxkbcommon
            libinput
            mesa
            libgbm
            libseat
            libdisplay-info
            xcursor
            libdisplay-info
          ];
          cargoFeatures = [ "udev" "winit" ];
          cargoLock.lockFile = ./Cargo.lock;
          # Skip vendored dependencies for faster builds
          cargoBuildFlags = [ "--locked" ];
        };

        devShell = pkgs.mkShell {
          name = "sparkle-dev";
          buildInputs = with pkgs; [
            rustc
            cargo
            rust-analyzer
            pkgconf
            wayland
            wayland-protocols
            libxkbcommon
            libinput
            mesa
            libgbm
            libseat
            libdisplay-info
            xcursor
            # For running in nested mode
            weston
          ];
          SHELL_HOOK = ''
            export RUSTUP_TOOLCHAIN=stable
            export CARGO_TARGET_DIR=target
            echo "Sparkle development environment ready"
            echo "Run 'cargo build --features udev,winit --locked' to build"
            echo "Run 'cargo test --features udev,winit --locked' to test"
            echo "Run 'sparkle --winit' for nested mode"
            echo "Run 'sparkle --tty' for bare-metal TTY mode (requires root/seatd)"
          '';
        };

        nixosModule = { config, pkgs, lib, ... }: {
          options = {
            programs.sparkle = {
              enable = lib.mkEnableOption "Sparkle Wayland compositor";
              configFile = lib.mkOption {
                type = lib.types.nullOr lib.types.path;
                default = null;
                description = "Path to custom config.luau file";
              };
              autostart = lib.mkOption {
                type = lib.types.listOf lib.types.str;
                default = [ "serpantinumd start" ];
                description = "Commands to run on compositor startup";
              };
            };
          };

          config = lib.mkIf config.programs.sparkle.enable {
            environment.systemPackages = [ self.packages.${system}.sparkle ];
            
            # Install example config if no custom config provided
            environment.etc."sparkle/config.luau.example".source = pkgs.writeText "config.luau" ''
              --[[ Sparkle Wayland Compositor Configuration ]]
              config = {
                layout_mode = "Tiling",
                mod_key = "Super",
                terminal = "foot",
                gap = 10,
                border_width = 2,
                focused_border_color = "#89b4fa",
                unfocused_border_color = "#313244",
                bindings = {
                  toggle_layout = "Super+Insert",
                  terminal = "Super+Return",
                  close = "Super+Shift+Q",
                  focus_left = "Super+H",
                  focus_down = "Super+J",
                  focus_up = "Super+K",
                  focus_right = "Super+L",
                  swap_left = "Super+Shift+H",
                  swap_down = "Super+Shift+J",
                  swap_up = "Super+Shift+K",
                  swap_right = "Super+Shift+L",
                  workspace_1 = "Super+1",
                  workspace_2 = "Super+2",
                  workspace_3 = "Super+3",
                  workspace_4 = "Super+4",
                  workspace_5 = "Super+5",
                  workspace_6 = "Super+6",
                  workspace_7 = "Super+7",
                  workspace_8 = "Super+8",
                  workspace_9 = "Super+9",
                  move_to_workspace_1 = "Super+Shift+1",
                  move_to_workspace_2 = "Super+Shift+2",
                  move_to_workspace_3 = "Super+Shift+3",
                  move_to_workspace_4 = "Super+Shift+4",
                  move_to_workspace_5 = "Super+Shift+5",
                  move_to_workspace_6 = "Super+Shift+6",
                  move_to_workspace_7 = "Super+Shift+7",
                  move_to_workspace_8 = "Super+Shift+8",
                  move_to_workspace_9 = "Super+Shift+9",
                  reload_config = "Super+Shift+R",
                },
                autostart = [ "serpantinumd start" ],
              }
              return config
            '';
          };
        };

      in {
        packages.sparkle = sparkle;
        devShells.default = devShell;
        nixosModules.default = nixosModule;
        defaultPackage = sparkle;
      };
    );
}