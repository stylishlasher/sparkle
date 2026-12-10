use super::{KeyAction, LayoutEngine, LayoutMode, Rect, WindowGeometry, WorkspaceLayout};
use std::collections::HashMap;
use std::time::Duration;
use smithay::utils::{Logical, Rectangle};

#[derive(Debug)]
pub struct InfiniteLayout;

impl InfiniteLayout {
    pub fn new() -> Self {
        Self
    }

    fn world_to_screen(world: Rect, camera_x: f32, camera_y: f32, zoom: f32, output_size: (u32, u32)) -> Rect {
        let (width, height) = output_size;
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;

        Rect::new(
            (world.x - camera_x) * zoom + center_x,
            (world.y - camera_y) * zoom + center_y,
            world.width * zoom,
            world.height * zoom,
        )
    }

    fn screen_to_world(screen: Rect, camera_x: f32, camera_y: f32, zoom: f32, output_size: (u32, u32)) -> Rect {
        let (width, height) = output_size;
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;

        Rect::new(
            (screen.x - center_x) / zoom + camera_x,
            (screen.y - center_y) / zoom + camera_y,
            screen.width / zoom,
            screen.height / zoom,
        )
    }
}

impl LayoutEngine for InfiniteLayout {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)], workspace: &mut WorkspaceLayout, _gap: u32, usable_area: Option<Rectangle<i32, Logical>>) {
        let state = workspace.get_infinite_state();
        
        // Use usable_area if available, otherwise use full output_size
        let effective_size = if let Some(area) = usable_area {
            (area.size.w as u32, area.size.h as u32)
        } else {
            output_size
        };
        
        // Ensure all windows have world positions
        for (id, _) in windows.iter() {
            if !state.window_world_pos.contains_key(*id) {
                // Place new windows in a grid near origin
                let count = state.window_world_pos.len();
                let col = (count % 3) as f32;
                let row = (count / 3) as f32;
                let world = Rect::new(
                    col * 1000.0,
                    row * 800.0,
                    800.0,
                    600.0,
                );
                state.window_world_pos.insert(id.to_string(), world);
            }
        }
        
        // Calculate screen positions from world positions
        for (id, geom) in windows.iter_mut() {
            if let Some(world_pos) = state.window_world_pos.get(*id) {
                let screen_pos = Self::world_to_screen(
                    *world_pos,
                    state.camera_x,
                    state.camera_y,
                    state.zoom,
                    effective_size,
                );
                geom.set_target(screen_pos);
            }
        }
    }

    fn mode(&self) -> LayoutMode {
        LayoutMode::Infinite
    }

    fn set_mode(&mut self, _mode: LayoutMode) {
        // No-op for same mode
    }

    fn add_window(&mut self, id: String, geometry: WindowGeometry, workspace: &mut WorkspaceLayout) {
        workspace.windows.insert(id.clone(), geometry);
    }

    fn remove_window(&mut self, id: &str, workspace: &mut WorkspaceLayout) {
        workspace.windows.remove(id);
        if workspace.focused_window.as_deref() == Some(id) {
            workspace.focused_window = None;
        }
        let state = workspace.get_infinite_state();
        state.window_world_pos.remove(id);
    }

    fn focus_window(&mut self, id: Option<String>, workspace: &mut WorkspaceLayout) {
        workspace.focused_window = id;
    }

    fn handle_key(&mut self, key: KeyAction, output_size: (u32, u32), workspace: &mut WorkspaceLayout, _gap: u32) -> bool {
        let state = workspace.get_infinite_state();
        
        match key {
            KeyAction::PanLeft => {
                state.camera_x -= output_size.0 as f32 * 0.1 / state.zoom;
                return true;
            }
            KeyAction::PanRight => {
                state.camera_x += output_size.0 as f32 * 0.1 / state.zoom;
                return true;
            }
            KeyAction::PanUp => {
                state.camera_y -= output_size.1 as f32 * 0.1 / state.zoom;
                return true;
            }
            KeyAction::PanDown => {
                state.camera_y += output_size.1 as f32 * 0.1 / state.zoom;
                return true;
            }
            KeyAction::ZoomIn => {
                state.zoom = (state.zoom * 1.2).min(state.max_zoom);
                return true;
            }
            KeyAction::ZoomOut => {
                state.zoom = (state.zoom / 1.2).max(state.min_zoom);
                return true;
            }
            KeyAction::ResetView => {
                state.camera_x = 0.0;
                state.camera_y = 0.0;
                state.zoom = 1.0;
                return true;
            }
            _ => {}
        }
        false
    }

    fn animate(&mut self, windows: &mut [(&str, &mut WindowGeometry)], duration: Duration) -> bool {
        let mut any_animating = false;
        for (_, geom) in windows.iter_mut() {
            if geom.animate(duration) {
                any_animating = true;
            }
        }
        any_animating
    }
}

/// Helper functions for mouse-based panning and zoom at cursor
impl InfiniteLayout {
    /// Pan the camera by screen-space delta
    pub fn pan_by_screen_delta(state: &mut super::InfiniteState, delta_x: f32, delta_y: f32, zoom: f32) {
        state.camera_x += delta_x / zoom;
        state.camera_y += delta_y / zoom;
    }

    /// Zoom at a specific screen coordinate (cursor position)
    pub fn zoom_at_cursor(
        state: &mut super::InfiniteState,
        factor: f32,
        cursor_x: f32,
        cursor_y: f32,
        output_size: (u32, u32),
    ) {
        let (width, height) = output_size;
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;

        // Convert cursor to world coordinates before zoom
        let world_x = (cursor_x - center_x) / state.zoom + state.camera_x;
        let world_y = (cursor_y - center_y) / state.zoom + state.camera_y;

        // Apply zoom
        state.zoom = (state.zoom * factor).clamp(state.min_zoom, state.max_zoom);

        // Adjust camera so cursor stays on same world point
        state.camera_x = world_x - (cursor_x - center_x) / state.zoom;
        state.camera_y = world_y - (cursor_y - center_y) / state.zoom;
    }

    /// Start dragging a window (move its world position)
    pub fn start_window_drag(state: &mut super::InfiniteState, window_id: &str, screen_pos: (f32, f32), output_size: (u32, u32)) -> Option<Rect> {
        let world_pos = Self::screen_to_world(
            Rect::new(screen_pos.0, screen_pos.1, 1.0, 1.0),
            state.camera_x,
            state.camera_y,
            state.zoom,
            output_size,
        );
        state.window_world_pos.get(window_id).cloned()
    }

    /// Update window position during drag
    pub fn drag_window(state: &mut super::InfiniteState, window_id: &str, delta_screen: (f32, f32), zoom: f32) {
        if let Some(world_pos) = state.window_world_pos.get_mut(window_id) {
            world_pos.x += delta_screen.0 / zoom;
            world_pos.y += delta_screen.1 / zoom;
        }
    }
}