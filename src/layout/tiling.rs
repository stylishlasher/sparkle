use super::{KeyAction, LayoutEngine, LayoutMode, Rect, TilingNode, WindowGeometry, WorkspaceLayout};
use std::time::Duration;
use smithay::utils::{Logical, Rectangle};

#[derive(Debug)]
pub struct TilingLayout;

impl TilingLayout {
    pub fn new() -> Self {
        Self
    }

    /// Build or update the BSP tree for the given windows
    fn build_tree(window_ids: &[String], output_size: (u32, u32), gap: u32) -> TilingNode {
        let (width, height) = output_size;
        let gap_f = gap as f32;
        
        if window_ids.is_empty() {
            return TilingNode::leaf(String::new(), Rect::new(0.0, 0.0, 0.0, 0.0));
        }

        // Start with first window as root
        let mut root = TilingNode::leaf(
            window_ids[0].clone(),
            Rect::new(gap_f / 2.0, gap_f / 2.0, width as f32 - gap_f, height as f32 - gap_f),
        );

        // Insert remaining windows
        for id in &window_ids[1..] {
            root = Self::insert_window(root, id.clone(), gap_f);
        }

        root
    }

    /// Insert a window into the BSP tree by splitting the largest leaf
    fn insert_window(mut node: TilingNode, new_id: String, gap: f32) -> TilingNode {
        // Find the leaf with the largest area to split
        let mut leaves = Vec::new();
        node.collect_leaves(&mut leaves);
        
        if leaves.is_empty() {
            return TilingNode::leaf(new_id, Rect::new(0.0, 0.0, 0.0, 0.0));
        }

        // Find leaf with largest area
        let largest_idx = leaves.iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                (a.1.width * a.1.height).partial_cmp(&(b.1.width * b.1.height)).unwrap()
            })
            .map(|(i, _)| i)
            .unwrap_or(0);

        let (target_id, target_rect) = leaves[largest_idx].clone();
        
        // Split the leaf - split along the longer axis
        let horizontal = target_rect.width > target_rect.height;
        let ratio = 0.5;
        
        let mut new_leaf = TilingNode::leaf(new_id.clone(), Rect::new(0.0, 0.0, 0.0, 0.0));
        
        if horizontal {
            // Split horizontally (top/bottom)
            let top_h = target_rect.height * ratio;
            let bottom_h = target_rect.height - top_h;
            
            // Adjust for gap
            let top_h = top_h - gap / 2.0;
            let bottom_h = bottom_h - gap / 2.0;
            
            if let Some(leaf) = node.find_leaf_mut(&target_id) {
                leaf.rect.height = top_h.max(1.0);
                new_leaf.rect = Rect::new(
                    leaf.rect.x,
                    leaf.rect.y + top_h + gap,
                    leaf.rect.width,
                    bottom_h.max(1.0),
                );
            }
        } else {
            // Split vertically (left/right)
            let left_w = target_rect.width * ratio;
            let right_w = target_rect.width - left_w;
            
            // Adjust for gap
            let left_w = left_w - gap / 2.0;
            let right_w = right_w - gap / 2.0;
            
            if let Some(leaf) = node.find_leaf_mut(&target_id) {
                leaf.rect.width = left_w.max(1.0);
                new_leaf.rect = Rect::new(
                    leaf.rect.x + left_w + gap,
                    leaf.rect.y,
                    right_w.max(1.0),
                    leaf.rect.height,
                );
            }
        }

        // Create parent node
        TilingNode {
            id: None,
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            left: Some(Box::new(node)),
            right: Some(Box::new(new_leaf)),
            split_horizontal: horizontal,
            ratio,
        }
    }

    /// Update the tree to match current window set (for mode switching)
    fn update_tree(root: &mut Option<TilingNode>, window_ids: &[String], output_size: (u32, u32), gap: u32) {
        if window_ids.is_empty() {
            *root = None;
            return;
        }

        let gap_f = gap as f32;
        let (width, height) = output_size;
        
        // Collect existing window IDs in the tree
        let mut existing_ids = Vec::new();
        if let Some(r) = root {
            r.collect_leaves(&mut existing_ids);
        }
        
        let existing_set: std::collections::HashSet<_> = existing_ids.iter().map(|(id, _)| id.clone()).collect();
        let current_set: std::collections::HashSet<_> = window_ids.iter().cloned().collect();
        
        // If sets match, just update geometry
        if existing_set == current_set && root.is_some() {
            Self::update_geometry(root.as_mut().unwrap(), output_size, gap_f);
            return;
        }
        
        // Otherwise rebuild tree (for simplicity - could be optimized)
        *root = Some(Self::build_tree(window_ids, output_size, gap));
    }
    
    fn update_geometry(node: &mut TilingNode, output_size: (u32, u32), gap: f32) {
        let (width, height) = output_size;
        
        // Update root bounds
        if node.id.is_none() && node.left.is_some() && node.right.is_some() {
            // This is an internal node, recurse
            if let Some(left) = &mut node.left {
                Self::update_geometry(left, output_size, gap);
            }
            if let Some(right) = &mut node.right {
                Self::update_geometry(right, output_size, gap);
            }
        } else if node.id.is_some() {
            // Leaf node - update its rect to fill available space
            node.rect = Rect::new(gap / 2.0, gap / 2.0, width as f32 - gap, height as f32 - gap);
        }
    }
}

impl LayoutEngine for TilingLayout {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)], workspace: &mut WorkspaceLayout, gap: u32, usable_area: Option<Rectangle<i32, Logical>>) {
        let window_ids: Vec<String> = windows.iter().map(|(id, _)| id.to_string()).collect();
        
        if window_ids.is_empty() {
            let state = workspace.get_tiling_state();
            state.root = None;
            return;
        }

        // Use usable_area if available, otherwise use full output_size
        let effective_size = if let Some(area) = usable_area {
            (area.size.w as u32, area.size.h as u32)
        } else {
            output_size
        };
        
        let mut state = workspace.get_tiling_state();
        
        // Update or build tree
        Self::update_tree(&mut state.root, &window_ids, effective_size, gap);
        
        // If tree was None, build it
        if state.root.is_none() {
            state.root = Some(Self::build_tree(&window_ids, effective_size, gap));
        }
        
        // Collect leaf rectangles and animate windows to them
        if let Some(root) = &state.root {
            let mut leaves = Vec::new();
            root.collect_leaves(&mut leaves);
            
            for (id, rect) in leaves {
                if let Some((_, geom)) = windows.iter_mut().find(|(w_id, _)| *w_id == id) {
                    geom.set_target(rect);
                }
            }
        }
    }

    fn mode(&self) -> LayoutMode {
        LayoutMode::Tiling
    }

    fn set_mode(&mut self, _mode: LayoutMode) {
        // No-op for same mode
    }

    fn add_window(&mut self, id: String, geometry: WindowGeometry, workspace: &mut WorkspaceLayout) {
        workspace.windows.insert(id, geometry);
    }

    fn remove_window(&mut self, id: &str, workspace: &mut WorkspaceLayout) {
        workspace.windows.remove(id);
        if workspace.focused_window.as_deref() == Some(id) {
            workspace.focused_window = None;
        }
        let state = workspace.get_tiling_state();
        state.focused_leaf = None;
    }

    fn focus_window(&mut self, id: Option<String>, workspace: &mut WorkspaceLayout) {
        workspace.focused_window = id.clone();
        let state = workspace.get_tiling_state();
        state.focused_leaf = id;
    }

    fn handle_key(&mut self, key: KeyAction, output_size: (u32, u32), workspace: &mut WorkspaceLayout, gap: u32) -> bool {
        let focused = workspace.focused_window.clone();
        let Some(focused_id) = focused else { return false; };
        
        let state = workspace.get_tiling_state();
        let Some(root) = &mut state.root else { return false; };
        
        let (direction, is_focus, is_swap, is_resize) = match key {
            KeyAction::FocusLeft => (Direction::Left, true, false, false),
            KeyAction::FocusRight => (Direction::Right, true, false, false),
            KeyAction::FocusUp => (Direction::Up, true, false, false),
            KeyAction::FocusDown => (Direction::Down, true, false, false),
            KeyAction::SwapLeft => (Direction::Left, false, true, false),
            KeyAction::SwapRight => (Direction::Right, false, true, false),
            KeyAction::SwapUp => (Direction::Up, false, true, false),
            KeyAction::SwapDown => (Direction::Down, false, true, false),
            KeyAction::ResizeMainLarger => (Direction::Left, false, false, true), // dummy
            KeyAction::ResizeMainSmaller => (Direction::Left, false, false, true), // dummy
            _ => (Direction::Left, false, false, false),
        };
        
        if is_focus {
            // Find sibling first, then drop state borrow before modifying workspace
            let sibling = Self::find_sibling(root, &focused_id, direction);
            drop(state);
            if let Some(sibling) = sibling {
                workspace.focused_window = Some(sibling.clone());
                let state = workspace.get_tiling_state();
                state.focused_leaf = Some(sibling);
                return true;
            }
        } else if is_swap {
            if let Some(sibling) = Self::find_sibling(root, &focused_id, direction) {
                root.swap_ids(&sibling, &focused_id);
                return true;
            }
        } else if is_resize {
            if key == KeyAction::ResizeMainLarger {
                state.main_ratio = (state.main_ratio + 0.05).min(0.9);
            } else {
                state.main_ratio = (state.main_ratio - 0.05).max(0.1);
            }
            return true;
        }
        
        false
    }

    fn animate(&mut self, windows: &mut [(&str, &mut WindowGeometry)], duration: Duration) -> bool {
        let mut any_animating = false;
        for (_, geom) in windows {
            if geom.animate(duration) {
                any_animating = true;
            }
        }
        any_animating
    }
}

#[derive(Debug, Clone, Copy)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl TilingLayout {
    fn find_sibling(node: &TilingNode, target_id: &str, direction: Direction) -> Option<String> {
        let mut leaves = Vec::new();
        node.collect_leaves(&mut leaves);
        
        if let Some(idx) = leaves.iter().position(|(id, _)| *id == target_id) {
            match direction {
                Direction::Left => {
                    let (_, target_rect) = leaves[idx];
                    leaves.iter()
                        .filter(|(_, r)| r.y < target_rect.y + target_rect.height && r.y + r.height > target_rect.y)
                        .filter(|(_, r)| r.x + r.width <= target_rect.x + 1.0)
                        .max_by(|a, b| a.1.x.partial_cmp(&b.1.x).unwrap())
                        .map(|(id, _)| id.clone())
                }
                Direction::Right => {
                    let (_, target_rect) = leaves[idx];
                    leaves.iter()
                        .filter(|(_, r)| r.y < target_rect.y + target_rect.height && r.y + r.height > target_rect.y)
                        .filter(|(_, r)| r.x >= target_rect.x + target_rect.width - 1.0)
                        .min_by(|a, b| a.1.x.partial_cmp(&b.1.x).unwrap())
                        .map(|(id, _)| id.clone())
                }
                Direction::Up => {
                    let (_, target_rect) = leaves[idx];
                    leaves.iter()
                        .filter(|(_, r)| r.x < target_rect.x + target_rect.width && r.x + r.width > target_rect.x)
                        .filter(|(_, r)| r.y + r.height <= target_rect.y + 1.0)
                        .max_by(|a, b| a.1.y.partial_cmp(&b.1.y).unwrap())
                        .map(|(id, _)| id.clone())
                }
                Direction::Down => {
                    let (_, target_rect) = leaves[idx];
                    leaves.iter()
                        .filter(|(_, r)| r.x < target_rect.x + target_rect.width && r.x + r.width > target_rect.x)
                        .filter(|(_, r)| r.y >= target_rect.y + target_rect.height - 1.0)
                        .min_by(|a, b| a.1.y.partial_cmp(&b.1.y).unwrap())
                        .map(|(id, _)| id.clone())
                }
            }
        } else {
            None
        }
    }
}