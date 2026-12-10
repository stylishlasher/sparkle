use super::{KeyAction, LayoutEngine, LayoutMode, Rect, ScrollingColumn, ScrollingState, WindowGeometry, WorkspaceLayout};
use std::time::Duration;
use smithay::utils::{Logical, Rectangle};

#[derive(Debug)]
pub struct ScrollingLayout;

impl ScrollingLayout {
    pub fn new() -> Self {
        Self
    }

    const COLUMN_WIDTHS: [f32; 4] = [1.0 / 3.0, 1.0 / 2.0, 2.0 / 3.0, 1.0];

    fn get_window_column(state: &ScrollingState, window_id: &str) -> Option<usize> {
        state.columns.iter().position(|c| c.windows.contains(&window_id.to_string()))
    }

    fn ensure_window_in_column(state: &mut ScrollingState, window_id: &str) {
        if Self::get_window_column(state, window_id).is_none() {
            // Add to first column or create new
            if state.columns.is_empty() {
                state.columns.push(ScrollingColumn {
                    windows: vec![window_id.to_string()],
                    x: 0.0,
                });
            } else {
                state.columns[0].windows.push(window_id.to_string());
            }
        }
    }
}

impl LayoutEngine for ScrollingLayout {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)], workspace: &mut WorkspaceLayout, gap: u32, usable_area: Option<Rectangle<i32, Logical>>) {
        let window_ids: Vec<String> = windows.iter().map(|(id, _)| id.to_string()).collect();
        
        if window_ids.is_empty() {
            return;
        }

        let mut state = workspace.get_scrolling_state();
        state.gap = gap;
        
        // Ensure all windows are in columns
        for id in &window_ids {
            Self::ensure_window_in_column(state, id);
        }
        
        // Use usable_area if available, otherwise use full output_size
        let effective_size = if let Some(area) = usable_area {
            (area.size.w as u32, area.size.h as u32)
        } else {
            output_size
        };
        
        // Calculate column width from focused window's column or use default
        let (width, height) = effective_size;
        let gap_f = gap as f32;
        let col_width = width as f32 * state.column_width;
        
        // Position columns - account for usable_area offset
        let x_offset = usable_area.map(|a| a.loc.x as f32).unwrap_or(0.0);
        let y_offset = usable_area.map(|a| a.loc.y as f32).unwrap_or(0.0);
        
        let mut x = x_offset + gap_f / 2.0;
        for column in &mut state.columns {
            column.x = x;
            
            // Position windows in this column vertically
            let mut y = y_offset + gap_f / 2.0;
            for win_id in &column.windows {
                if let Some((_, geom)) = windows.iter_mut().find(|(w_id, _)| *w_id == win_id) {
                    let target = Rect::new(
                        x - state.camera_x,
                        y,
                        col_width - gap_f,
                        height as f32 - gap_f,
                    );
                    geom.set_target(target);
                    y += height as f32 - gap_f + gap_f;
                }
            }
            x += col_width + gap_f;
        }
        
        // Auto-scroll to focused window - get focused_id before mutable borrow
        let focused_id = workspace.focused_window.clone();
        if let Some(focused_id) = focused_id {
            let state = workspace.get_scrolling_state();
            if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                let target_camera = state.columns[col_idx].x - (width as f32 - col_width) / 2.0;
                let max_camera = x - width as f32;
                state.camera_x = target_camera.clamp(0.0, max_camera.max(0.0));
            }
        }
    }

    fn mode(&self) -> LayoutMode {
        LayoutMode::Scrolling
    }

    fn set_mode(&mut self, _mode: LayoutMode) {
        // No-op for same mode
    }

    fn add_window(&mut self, id: String, geometry: WindowGeometry, workspace: &mut WorkspaceLayout) {
        workspace.windows.insert(id.clone(), geometry);
        let state = workspace.get_scrolling_state();
        Self::ensure_window_in_column(state, &id);
    }

    fn remove_window(&mut self, id: &str, workspace: &mut WorkspaceLayout) {
        workspace.windows.remove(id);
        if workspace.focused_window.as_deref() == Some(id) {
            workspace.focused_window = None;
        }
        let state = workspace.get_scrolling_state();
        for column in &mut state.columns {
            column.windows.retain(|w| w != id);
        }
        // Remove empty columns
        state.columns.retain(|c| !c.windows.is_empty());
    }

    fn focus_window(&mut self, id: Option<String>, workspace: &mut WorkspaceLayout) {
        workspace.focused_window = id.clone();
        if let Some(id) = id {
            let state = workspace.get_scrolling_state();
            Self::ensure_window_in_column(state, &id);
        }
    }

    fn handle_key(&mut self, key: KeyAction, output_size: (u32, u32), workspace: &mut WorkspaceLayout, _gap: u32) -> bool {
        // Get focused window first without borrowing state
        let focused = workspace.focused_window.clone();
        
        // Now get state mutably
        let state = workspace.get_scrolling_state();
        
        match key {
            KeyAction::FocusLeft => {
                if let Some(focused_id) = focused {
                    if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                        if col_idx > 0 {
                            if let Some(next_win) = state.columns[col_idx - 1].windows.last() {
                                workspace.focused_window = Some(next_win.clone());
                                return true;
                            }
                        }
                    }
                }
            }
            KeyAction::FocusRight => {
                if let Some(focused_id) = focused {
                    if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                        if col_idx + 1 < state.columns.len() {
                            if let Some(next_win) = state.columns[col_idx + 1].windows.first() {
                                workspace.focused_window = Some(next_win.clone());
                                return true;
                            }
                        }
                    }
                }
            }
            KeyAction::FocusUp => {
                if let Some(focused_id) = focused {
                    if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                        let column = &state.columns[col_idx];
                        if let Some(idx) = column.windows.iter().position(|w| w == &focused_id) {
                            if idx > 0 {
                                workspace.focused_window = Some(column.windows[idx - 1].clone());
                                return true;
                            }
                        }
                    }
                }
            }
            KeyAction::FocusDown => {
                if let Some(focused_id) = focused {
                    if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                        let column = &state.columns[col_idx];
                        if let Some(idx) = column.windows.iter().position(|w| w == &focused_id) {
                            if idx + 1 < column.windows.len() {
                                workspace.focused_window = Some(column.windows[idx + 1].clone());
                                return true;
                            }
                        }
                    }
                }
            }
            KeyAction::NewColumn => {
                if let Some(focused_id) = focused {
                    if let Some(col_idx) = Self::get_window_column(state, &focused_id) {
                        // Find position first to avoid borrow issues
                        let pos = state.columns[col_idx].windows.iter().position(|w| w == &focused_id);
                        if let Some(pos) = pos {
                            let win = state.columns[col_idx].windows.remove(pos);
                            state.columns.push(ScrollingColumn {
                                windows: vec![win],
                                x: 0.0,
                            });
                            return true;
                        }
                    }
                }
            }
            KeyAction::AddToColumn => {
                // Already handled by focus - new windows go to current column
            }
            KeyAction::NextColumnWidth => {
                let current = state.column_width;
                let idx = Self::COLUMN_WIDTHS.iter().position(|&w| (w - current).abs() < 0.001).unwrap_or(0);
                state.column_width = Self::COLUMN_WIDTHS[(idx + 1) % Self::COLUMN_WIDTHS.len()];
                return true;
            }
            KeyAction::PanLeft => {
                state.camera_x = (state.camera_x - output_size.0 as f32 * 0.1).max(0.0);
                return true;
            }
            KeyAction::PanRight => {
                let max_camera = state.columns.last().map(|c| c.x).unwrap_or(0.0);
                state.camera_x = (state.camera_x + output_size.0 as f32 * 0.1).min(max_camera);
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