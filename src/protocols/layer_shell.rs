// zwlr_layer_shell_v1 protocol implementation for Quickshell/Serpantinum compatibility

use smithay::desktop::LayerMap;

pub fn init() {
    // Layer shell initialization will be done in state.rs
    // This module provides the protocol handlers
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Background = 0,
    Bottom = 1,
    Top = 2,
    Overlay = 3,
}

impl Layer {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Layer::Background),
            1 => Some(Layer::Bottom),
            2 => Some(Layer::Top),
            3 => Some(Layer::Overlay),
            _ => None,
        }
    }
}