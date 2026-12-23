//! UI button component data structures and state tracking.

use serde::{Deserialize, Serialize};

/// Button interaction state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonState {
    Idle,
    Hovered,
    Pressed,
    Disabled,
}

/// Visual styling configuration for buttons.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ButtonStyle {
    pub bg_color: (f32, f32, f32, f32),
    pub border_color: (f32, f32, f32, f32),
    pub text_color: (f32, f32, f32, f32),
    pub border_radius_px: f32,
}

impl Default for ButtonStyle {
    fn default() -> Self {
        Self {
            bg_color: (0.12, 0.14, 0.22, 0.95),
            border_color: (0.0, 0.941, 1.0, 0.8),
            text_color: (1.0, 1.0, 1.0, 1.0),
            border_radius_px: 6.0,
        }
    }
}

/// Reusable UI button model.
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: String,
    pub shortcut: Option<String>,
    pub state: ButtonState,
    pub style: ButtonStyle,
    pub width: f32,
    pub height: f32,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            state: ButtonState::Idle,
            style: ButtonStyle::default(),
            width: 140.0,
            height: 40.0,
        }
    }

    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn with_dimensions(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn is_enabled(&self) -> bool {
        self.state != ButtonState::Disabled
    }

    pub fn set_state(&mut self, state: ButtonState) {
        self.state = state;
    }
}
