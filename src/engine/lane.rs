//! Vertical lane geometry, configuration, and layout helpers.

use serde::{Deserialize, Serialize};

/// Lane configuration defining key mappings and display parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaneConfig {
    pub lane_count: usize,
    pub key_bindings: Vec<String>,
    pub lane_width_px: f32,
    pub receptor_y_px: f32,
}

impl LaneConfig {
    /// Standard 4K lane configuration (D, F, J, K).
    pub fn default_4k() -> Self {
        Self {
            lane_count: 4,
            key_bindings: vec![
                "D".to_string(),
                "F".to_string(),
                "J".to_string(),
                "K".to_string(),
            ],
            lane_width_px: 80.0,
            receptor_y_px: 600.0,
        }
    }

    /// Standard 7K lane configuration (S, D, F, Space, J, K, L).
    pub fn default_7k() -> Self {
        Self {
            lane_count: 7,
            key_bindings: vec![
                "S".to_string(),
                "D".to_string(),
                "F".to_string(),
                "Space".to_string(),
                "J".to_string(),
                "K".to_string(),
                "L".to_string(),
            ],
            lane_width_px: 60.0,
            receptor_y_px: 600.0,
        }
    }

    /// Resolves a key code or key name to a lane index if mapped.
    pub fn key_to_lane(&self, key: &str) -> Option<usize> {
        let key_upper = key.to_uppercase();
        self.key_bindings
            .iter()
            .position(|k| k.to_uppercase() == key_upper)
    }

    /// Validates whether a lane index is within valid bounds.
    pub fn is_valid_lane(&self, lane: usize) -> bool {
        lane < self.lane_count
    }

    /// Total playfield width in pixels.
    pub fn total_width_px(&self) -> f32 {
        self.lane_width_px * self.lane_count as f32
    }
}
