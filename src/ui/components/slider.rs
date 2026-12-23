//! UI range slider component for volume, offsets, and scroll speeds.

use serde::{Deserialize, Serialize};

/// Continuous range slider model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slider {
    pub label: String,
    pub min_value: f64,
    pub max_value: f64,
    pub current_value: f64,
    pub step: f64,
    pub unit: String,
}

impl Slider {
    /// Creates a new Slider with bounds and step.
    pub fn new(label: impl Into<String>, min: f64, max: f64, current: f64, step: f64, unit: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            min_value: min,
            max_value: max,
            current_value: current.clamp(min, max),
            step,
            unit: unit.into(),
        }
    }

    /// Returns normalized progress ratio in [0.0, 1.0].
    pub fn progress_ratio(&self) -> f64 {
        if self.max_value <= self.min_value {
            0.0
        } else {
            ((self.current_value - self.min_value) / (self.max_value - self.min_value)).clamp(0.0, 1.0)
        }
    }

    /// Sets current value with step snapping and bounds clamping.
    pub fn set_value(&mut self, val: f64) {
        if self.step > 0.0 {
            let steps = ((val - self.min_value) / self.step).round();
            self.current_value = (self.min_value + steps * self.step).clamp(self.min_value, self.max_value);
        } else {
            self.current_value = val.clamp(self.min_value, self.max_value);
        }
    }

    /// Formats the current value with unit as a display string.
    pub fn formatted_value(&self) -> String {
        if self.step >= 1.0 {
            format!("{:.0}{}", self.current_value, self.unit)
        } else if self.step >= 0.1 {
            format!("{:.1}{}", self.current_value, self.unit)
        } else {
            format!("{:.2}{}", self.current_value, self.unit)
        }
    }
}
