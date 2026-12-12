use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use smithay::utils::{Logical, Rectangle};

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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub fn from_ints(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            height: height as f32,
        }
    }

    pub fn to_ints(&self) -> (i32, i32, u32, u32) {
        (self.x as i32, self.y as i32, self.width as u32, self.height as u32)
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.width
            && self.x + self.width > other.x
            && self.y < other.y + other.height
            && self.y + self.height > other.y
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    pub target: Option<Rect>,
    #[serde(skip)]
    pub anim_start: Option<Instant>,
    #[serde(skip)]
    pub animating: bool,
}

impl WindowGeometry {
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            target: None,
            anim_start: None,
            animating: false,
        }
    }

    pub fn rect(&self) -> Rect {
        Rect::from_ints(self.x, self.y, self.width, self.height)
    }

    pub fn set_target(&mut self, target: Rect) {
        self.target = Some(target);
        self.anim_start = Some(Instant::now());
        self.animating = true;
    }

    pub fn animate(&mut self, duration: Duration) -> bool {
        if let Some(start) = self.anim_start {
            let elapsed = start.elapsed();
            if elapsed >= duration {
                if let Some(target) = self.target {
                    self.x = target.x as i32;
                    self.y = target.y as i32;
                    self.width = target.width as u32;
                    self.height = target.height as u32;
                    self.animating = false;
                    self.target = None;
                    self.anim_start = None;
                    return false; // Animation complete
                }
            } else {
                let t = elapsed.as_secs_f32() / duration.as_secs_f32();
                let eased = ease_out_cubic(t);
                if let Some(target) = self.target {
                    let current = self.rect();
                    let new_x = current.x + (target.x - current.x) * eased;
                    let new_y = current.y + (target.y - current.y) * eased;
                    let new_w = current.width + (target.width - current.width) * eased;
                    let new_h = current.height + (target.height - current.height) * eased;
                    self.x = new_x as i32;
                    self.y = new_y as i32;
                    self.width = new_w as u32;
                    self.height = new_h as u32;
                    return true; // Still animating
                }
            }
        }
        false
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub mode: LayoutMode,
    pub windows: HashMap<String, WindowGeometry>,
    pub focused_window: Option<String>,
    #[serde(skip)]
    pub tiling_state: Option<TilingState>,
    #[serde(skip)]
    pub scrolling_state: Option<ScrollingState>,
    #[serde(skip)]
    pub infinite_state: Option<InfiniteState>,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Tiling,
            windows: HashMap::new(),
            focused_window: None,
            tiling_state: Some(TilingState::new()),
            scrolling_state: Some(ScrollingState::new()),
            infinite_state: Some(InfiniteState::new()),
        }
    }
}

impl WorkspaceLayout {
    pub fn get_tiling_state(&mut self) -> &mut TilingState {
        self.tiling_state.get_or_insert_with(TilingState::new)
    }

    pub fn get_scrolling_state(&mut self) -> &mut ScrollingState {
        self.scrolling_state.get_or_insert_with(ScrollingState::new)
    }

    pub fn get_infinite_state(&mut self) -> &mut InfiniteState {
        self.infinite_state.get_or_insert_with(InfiniteState::new)
    }
}

pub trait LayoutEngine: Send + Sync {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)], workspace: &mut WorkspaceLayout, gap: u32, usable_area: Option<Rectangle<i32, Logical>>);
    fn mode(&self) -> LayoutMode;
    fn set_mode(&mut self, mode: LayoutMode);
    fn add_window(&mut self, id: String, geometry: WindowGeometry, workspace: &mut WorkspaceLayout);
    fn remove_window(&mut self, id: &str, workspace: &mut WorkspaceLayout);
    fn focus_window(&mut self, id: Option<String>, workspace: &mut WorkspaceLayout);
    fn handle_key(&mut self, key: KeyAction, output_size: (u32, u32), workspace: &mut WorkspaceLayout, gap: u32) -> bool;
    fn animate(&mut self, windows: &mut [(&str, &mut WindowGeometry)], duration: Duration) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyAction {
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    SwapLeft,
    SwapRight,
    SwapUp,
    SwapDown,
    ResizeMainLarger,
    ResizeMainSmaller,
    ToggleSplit,
    NewColumn,
    AddToColumn,
    NextColumnWidth,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    ZoomIn,
    ZoomOut,
    ResetView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TilingState {
    pub root: Option<TilingNode>,
    pub focused_leaf: Option<String>,
    pub main_ratio: f32,
}

impl TilingState {
    pub fn new() -> Self {
        Self {
            root: None,
            focused_leaf: None,
            main_ratio: 0.6,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TilingNode {
    pub id: Option<String>,
    pub rect: Rect,
    pub left: Option<Box<TilingNode>>,
    pub right: Option<Box<TilingNode>>,
    pub split_horizontal: bool,
    pub ratio: f32,
}

impl TilingNode {
    pub fn leaf(id: String, rect: Rect) -> Self {
        Self {
            id: Some(id),
            rect,
            left: None,
            right: None,
            split_horizontal: false,
            ratio: 0.5,
        }
    }

    pub fn collect_leaves(&self, leaves: &mut Vec<(String, Rect)>) {
        if let Some(id) = &self.id {
            leaves.push((id.clone(), self.rect));
        }
        if let Some(left) = &self.left {
            left.collect_leaves(leaves);
        }
        if let Some(right) = &self.right {
            right.collect_leaves(leaves);
        }
    }

    pub fn find_leaf(&self, id: &str) -> Option<&TilingNode> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        if let Some(left) = &self.left {
            if let Some(found) = left.find_leaf(id) {
                return Some(found);
            }
        }
        if let Some(right) = &self.right {
            if let Some(found) = right.find_leaf(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_leaf_mut(&mut self, id: &str) -> Option<&mut TilingNode> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        if let Some(left) = &mut self.left {
            if let Some(found) = left.find_leaf_mut(id) {
                return Some(found);
            }
        }
        if let Some(right) = &mut self.right {
            if let Some(found) = right.find_leaf_mut(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn swap_ids(&mut self, id1: &str, id2: &str) -> bool {
        // Find both nodes first
        let mut found1 = false;
        let mut found2 = false;
        let mut id1_ptr: Option<*mut TilingNode> = None;
        let mut id2_ptr: Option<*mut TilingNode> = None;
        
        self.find_leaf_ptrs(id1, id2, &mut id1_ptr, &mut id2_ptr);
        
        if let (Some(ptr1), Some(ptr2)) = (id1_ptr, id2_ptr) {
            unsafe {
                if let (Some(n1), Some(n2)) = (ptr1.as_mut(), ptr2.as_mut()) {
                    std::mem::swap(&mut n1.id, &mut n2.id);
                    return true;
                }
            }
        }
        false
    }
    
    fn find_leaf_ptrs(&mut self, id1: &str, id2: &str, out1: &mut Option<*mut TilingNode>, out2: &mut Option<*mut TilingNode>) {
        if out1.is_some() && out2.is_some() {
            return;
        }
        
        if self.id.as_deref() == Some(id1) && out1.is_none() {
            *out1 = Some(self as *mut TilingNode);
        } else if self.id.as_deref() == Some(id2) && out2.is_none() {
            *out2 = Some(self as *mut TilingNode);
        }
        
        if let Some(left) = &mut self.left {
            left.find_leaf_ptrs(id1, id2, out1, out2);
        }
        if let Some(right) = &mut self.right {
            right.find_leaf_ptrs(id1, id2, out1, out2);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrollingState {
    pub columns: Vec<ScrollingColumn>,
    pub camera_x: f32,
    pub column_width: f32,
    pub gap: u32,
}

impl ScrollingState {
    pub fn new() -> Self {
        Self {
            columns: Vec::new(),
            camera_x: 0.0,
            column_width: 1.0 / 3.0,
            gap: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrollingColumn {
    pub windows: Vec<String>,
    pub x: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfiniteState {
    pub camera_x: f32,
    pub camera_y: f32,
    pub zoom: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub window_world_pos: HashMap<String, Rect>,
}

impl InfiniteState {
    pub fn new() -> Self {
        Self {
            camera_x: 0.0,
            camera_y: 0.0,
            zoom: 1.0,
            min_zoom: 0.25,
            max_zoom: 4.0,
            window_world_pos: HashMap::new(),
        }
    }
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