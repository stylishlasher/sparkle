use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutMode {
    Tiling,
    Scrolling,
    Infinite,
}

impl LayoutMode {
    pub fn next(self) -> Self {
        match self {
            LayoutMode::Tiling => LayoutMode::Scrolling,
            LayoutMode::Scrolling => LayoutMode::Infinite,
            LayoutMode::Infinite => LayoutMode::Tiling,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            LayoutMode::Tiling => "Tiling",
            LayoutMode::Scrolling => "Scrolling",
            LayoutMode::Infinite => "Infinite",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub mode: LayoutMode,
    pub windows: HashMap<String, WindowGeometry>,
    pub focused_window: Option<String>,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Tiling,
            windows: HashMap::new(),
            focused_window: None,
        }
    }
}

pub trait LayoutEngine {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)]);
    fn mode(&self) -> LayoutMode;
    fn set_mode(&mut self, mode: LayoutMode);
    fn add_window(&mut self, id: String, geometry: WindowGeometry);
    fn remove_window(&mut self, id: &str);
    fn focus_window(&mut self, id: Option<String>);
}

mod tiling;
mod scrolling;
mod infinite;

pub use tiling::TilingLayout;
pub use scrolling::ScrollingLayout;
pub use infinite::InfiniteLayout;

pub fn create_layout(mode: LayoutMode) -> Box<dyn LayoutEngine> {
    match mode {
        LayoutMode::Tiling => Box::new(TilingLayout::new()),
        LayoutMode::Scrolling => Box::new(ScrollingLayout::new()),
        LayoutMode::Infinite => Box::new(InfiniteLayout::new()),
    }
}