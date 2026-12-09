use super::{LayoutEngine, LayoutMode, WindowGeometry};
use std::collections::HashMap;

#[derive(Debug)]
pub struct ScrollingLayout {
    windows: HashMap<String, WindowGeometry>,
    focused: Option<String>,
    camera_x: f32,
    column_width: u32,
    gap: u32,
}

impl ScrollingLayout {
    pub fn new() -> Self {
        Self {
            windows: HashMap::new(),
            focused: None,
            camera_x: 0.0,
            column_width: 800,
            gap: 10,
        }
    }

    fn calculate_layout(&self, output_size: (u32, u32), window_ids: &[String]) -> HashMap<String, WindowGeometry> {
        let mut result = HashMap::new();
        let (width, height) = output_size;
        let count = window_ids.len();

        if count == 0 {
            return result;
        }

        let total_content_width = count as u32 * self.column_width + (count.saturating_sub(1) as u32) * self.gap;
        let max_camera_x = (total_content_width as f32 - width as f32).max(0.0);
        let camera_x = self.camera_x.clamp(0.0, max_camera_x);

        for (i, id) in window_ids.iter().enumerate() {
            let x = (i as u32 * self.column_width + i as u32 * self.gap) as i32 - camera_x as i32;
            result.insert(id.clone(), WindowGeometry {
                x,
                y: 0,
                width: self.column_width,
                height,
            });
        }

        result
    }

    pub fn scroll_to_window(&mut self, window_index: usize, output_width: u32) {
        let target_x = window_index as f32 * (self.column_width + self.gap) as f32;
        let max_camera_x = (target_x + self.column_width as f32 - output_width as f32).max(0.0);
        self.camera_x = target_x.min(max_camera_x);
    }
}

impl Default for ScrollingLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine for ScrollingLayout {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)]) {
        let window_ids: Vec<String> = windows.iter().map(|(id, _)| id.to_string()).collect();
        let layout = self.calculate_layout(output_size, &window_ids);

        for (id, geom) in windows {
            if let Some(new_geom) = layout.get(*id) {
                **geom = new_geom.clone();
            }
        }
    }

    fn mode(&self) -> LayoutMode {
        LayoutMode::Scrolling
    }

    fn set_mode(&mut self, _mode: LayoutMode) {
        // No-op for same mode
    }

    fn add_window(&mut self, id: String, geometry: WindowGeometry) {
        self.windows.insert(id, geometry);
    }

    fn remove_window(&mut self, id: &str) {
        self.windows.remove(id);
        if self.focused.as_deref() == Some(id) {
            self.focused = None;
        }
    }

    fn focus_window(&mut self, id: Option<String>) {
        if let Some(ref id) = id {
            if let Some(index) = self.windows.keys().position(|k| k == id) {
                self.focused = Some(id.clone());
            }
        } else {
            self.focused = None;
        }
    }
}