// Wayland protocols for Sparkle compositor

pub mod layer_shell;
pub mod foreign_toplevel;
pub mod xdg_output;
pub mod screencopy;

/// Initialize all custom protocols
pub fn init_protocols() {
    layer_shell::init();
    foreign_toplevel::init();
    xdg_output::init();
    screencopy::init();
}