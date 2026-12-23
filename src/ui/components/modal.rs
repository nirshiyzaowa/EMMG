//! Modal dialogs and overlay models (pause menu, confirmation dialogs, key rebinding).

use serde::{Deserialize, Serialize};

/// Generic overlay modal dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Modal {
    pub title: String,
    pub message: String,
    pub is_open: bool,
    pub options: Vec<String>,
    pub selected_option_index: usize,
}

impl Modal {
    pub fn new(title: impl Into<String>, message: impl Into<String>, options: Vec<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            is_open: true,
            options,
            selected_option_index: 0,
        }
    }

    pub fn pause_menu() -> Self {
        Self::new(
            "PAUSED",
            "Game is paused. Select an option:",
            vec![
                "Resume".to_string(),
                "Restart".to_string(),
                "Settings".to_string(),
                "Exit to Song Select".to_string(),
            ],
        )
    }

    pub fn select_next(&mut self) {
        if !self.options.is_empty() {
            self.selected_option_index = (self.selected_option_index + 1) % self.options.len();
        }
    }

    pub fn select_prev(&mut self) {
        if !self.options.is_empty() {
            self.selected_option_index = if self.selected_option_index == 0 {
                self.options.len() - 1
            } else {
                self.selected_option_index - 1
            };
        }
    }

    pub fn current_selection(&self) -> Option<&str> {
        self.options.get(self.selected_option_index).map(|s| s.as_str())
    }
}
