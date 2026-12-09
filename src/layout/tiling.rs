use super::{LayoutEngine, LayoutMode, WindowGeometry};
use std::collections::HashMap;

#[derive(Debug)]
pub struct TilingLayout {
    windows: HashMap<String, WindowGeometry>,
    focused: Option<String>,
    main_ratio: f32,
    main_count: usize,
}

impl TilingLayout {
    pub fn new() -> Self {
        Self {
            windows: HashMap::new(),
            focused: None,
            main_ratio: 0.6,
            main_count: 1,
        }
    }

    fn calculate_layout(&self, output_size: (u32, u32), window_ids: &[String]) -> HashMap<String, WindowGeometry> {
        let mut result = HashMap::new();
        let (width, height) = output_size;
        let count = window_ids.len();

        if count == 0 {
            return result;
        }

        if count == 1 {
            let id = &window_ids[0];
            result.insert(id.clone(), WindowGeometry {
                x: 0,
                y: 0,
                width,
                height,
            });
            return result;
        }

        let main_count = self.main_count.min(count);
        let main_width = (width as f32 * self.main_ratio) as u32;
        let stack_width = width - main_width;

        // Main area windows
        let main_height = height / main_count as u32;
        for (i, id) in window_ids.iter().take(main_count).enumerate() {
            result.insert(id.clone(), WindowGeometry {
                x: 0,
                y: (i as u32 * main_height) as i32,
                width: main_width,
                height: main_height,
            });
        }

        // Stack area windows
        let stack_count = count - main_count;
        if stack_count > 0 {
            let stack_height = height / stack_count as u32;
            for (i, id) in window_ids.iter().skip(main_count).enumerate() {
                result.insert(id.clone(), WindowGeometry {
                    x: main_width as i32,
                    y: (i as u32 * stack_height) as i32,
                    width: stack_width,
                    height: stack_height,
                });
            }
        }

        result
    }
}

impl Default for TilingLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine for TilingLayout {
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
        LayoutMode::Tiling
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