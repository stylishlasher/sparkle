use super::{LayoutEngine, LayoutMode, WindowGeometry};
use std::collections::HashMap;

#[derive(Debug)]
pub struct InfiniteLayout {
    windows: HashMap<String, WindowGeometry>,
    focused: Option<String>,
    camera_x: f32,
    camera_y: f32,
    zoom: f32,
    min_zoom: f32,
    max_zoom: f32,
}

impl InfiniteLayout {
    pub fn new() -> Self {
        Self {
            windows: HashMap::new(),
            focused: None,
            camera_x: 0.0,
            camera_y: 0.0,
            zoom: 1.0,
            min_zoom: 0.25,
            max_zoom: 4.0,
        }
    }

    fn apply_transform(&self, geom: &WindowGeometry, output_size: (u32, u32)) -> WindowGeometry {
        let (width, height) = output_size;
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;

        let x = (geom.x as f32 - self.camera_x) * self.zoom + center_x;
        let y = (geom.y as f32 - self.camera_y) * self.zoom + center_y;
        let w = geom.width as f32 * self.zoom;
        let h = geom.height as f32 * self.zoom;

        WindowGeometry {
            x: x as i32,
            y: y as i32,
            width: w as u32,
            height: h as u32,
        }
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.camera_x += dx / self.zoom;
        self.camera_y += dy / self.zoom;
    }

    pub fn zoom_at(&mut self, factor: f32, cursor_x: f32, cursor_y: f32, output_size: (u32, u32)) {
        let (width, height) = output_size;
        let center_x = width as f32 / 2.0;
        let center_y = height as f32 / 2.0;

        let world_x = (cursor_x - center_x) / self.zoom + self.camera_x;
        let world_y = (cursor_y - center_y) / self.zoom + self.camera_y;

        self.zoom = (self.zoom * factor).clamp(self.min_zoom, self.max_zoom);

        self.camera_x = world_x - (cursor_x - center_x) / self.zoom;
        self.camera_y = world_y - (cursor_y - center_y) / self.zoom;
    }
}

impl Default for InfiniteLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine for InfiniteLayout {
    fn arrange(&mut self, output_size: (u32, u32), windows: &mut [(&str, &mut WindowGeometry)]) {
        for (_id, geom) in windows {
            let transformed = self.apply_transform(geom, output_size);
            **geom = transformed;
        }
    }

    fn mode(&self) -> LayoutMode {
        LayoutMode::Infinite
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
        self.focused = id;
    }
}