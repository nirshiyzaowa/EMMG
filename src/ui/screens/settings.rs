//! Settings screen, key binding configuration, volume sliders, and interactive offset calibration wizard.

use std::collections::HashSet;
use std::path::Path;
use serde::{Deserialize, Serialize};

/// Global user settings and preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsConfig {
    pub key_bindings_4k: Vec<String>,
    pub key_bindings_7k: Vec<String>,
    pub global_audio_offset_ms: f64,
    pub visual_offset_ms: f64,
    pub master_volume: f32,
    pub bgm_volume: f32,
    pub hitsound_volume: f32,
    pub hi_speed: f32,
}

impl Default for SettingsConfig {
    fn default() -> Self {
        Self {
            key_bindings_4k: vec![
                "D".to_string(),
                "F".to_string(),
                "J".to_string(),
                "K".to_string(),
            ],
            key_bindings_7k: vec![
                "S".to_string(),
                "D".to_string(),
                "F".to_string(),
                "Space".to_string(),
                "J".to_string(),
                "K".to_string(),
                "L".to_string(),
            ],
            global_audio_offset_ms: 0.0,
            visual_offset_ms: 0.0,
            master_volume: 1.0,
            bgm_volume: 0.8,
            hitsound_volume: 0.9,
            hi_speed: 2.0,
        }
    }
}

impl SettingsConfig {
    /// Saves settings configuration to a JSON file, creating parent directories if needed.
    pub fn save_to_file(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, json)
    }

    /// Loads settings configuration from a JSON file.
    pub fn load_from_file(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        serde_json::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Loads settings configuration from a JSON file, falling back to defaults if the file does not
    /// exist or cannot be parsed.
    pub fn load_or_default(path: &Path) -> Self {
        match Self::load_from_file(path) {
            Ok(config) => config,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                log::warn!(
                    "Failed to load settings from {:?} ({}); using defaults",
                    path,
                    err
                );
                Self::default()
            }
        }
    }

    /// Validates key bindings for duplicates.
    pub fn validate_keys(&self) -> bool {
        let unique_4k: HashSet<_> = self.key_bindings_4k.iter().collect();
        let unique_7k: HashSet<_> = self.key_bindings_7k.iter().collect();
        unique_4k.len() == 4 && unique_7k.len() == 7
    }
}

/// Recorded calibration tap entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationTap {
    pub target_beat_ms: f64,
    pub tap_time_ms: f64,
    pub error_ms: f64,
}

/// Statistical outcome of calibration analysis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationResult {
    pub raw_tap_count: usize,
    pub clean_tap_count: usize,
    pub mean_offset_ms: f64,
    pub std_dev_ms: f64,
    pub recommended_global_offset_ms: f64,
}

/// Computes calibrated offset after filtering >2-sigma outliers.
pub fn calculate_calibration_offset(taps: &[f64]) -> f64 {
    if taps.is_empty() {
        return 0.0;
    }
    let mean = taps.iter().sum::<f64>() / taps.len() as f64;
    let variance = taps.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / taps.len() as f64;
    let std_dev = variance.sqrt();

    let filtered: Vec<f64> = taps
        .iter()
        .cloned()
        .filter(|&x| (x - mean).abs() <= 2.0 * std_dev.max(1.0))
        .collect();

    if filtered.is_empty() {
        mean
    } else {
        filtered.iter().sum::<f64>() / filtered.len() as f64
    }
}

/// Interactive calibration wizard tracking metronome taps and filtering outliers.
#[derive(Debug, Default, Clone)]
pub struct CalibrationWizard {
    pub taps: Vec<CalibrationTap>,
}

impl CalibrationWizard {
    pub fn new() -> Self {
        Self { taps: Vec::new() }
    }

    pub fn record_tap(&mut self, target_beat_ms: f64, tap_time_ms: f64) {
        let error_ms = tap_time_ms - target_beat_ms;
        self.taps.push(CalibrationTap {
            target_beat_ms,
            tap_time_ms,
            error_ms,
        });
    }

    pub fn compute_calibration(&self) -> Option<CalibrationResult> {
        let n = self.taps.len();
        if n < 4 {
            return None;
        }

        let raw_mean: f64 = self.taps.iter().map(|t| t.error_ms).sum::<f64>() / n as f64;
        let variance: f64 = self
            .taps
            .iter()
            .map(|t| (t.error_ms - raw_mean).powi(2))
            .sum::<f64>()
            / n as f64;
        let std_dev = variance.sqrt();

        let threshold = 2.0 * std_dev;
        let clean_taps: Vec<&CalibrationTap> = self
            .taps
            .iter()
            .filter(|t| (t.error_ms - raw_mean).abs() <= threshold)
            .collect();

        let clean_n = clean_taps.len();
        if clean_n == 0 {
            return None;
        }

        let clean_mean: f64 = clean_taps.iter().map(|t| t.error_ms).sum::<f64>() / clean_n as f64;
        let clean_variance: f64 = clean_taps
            .iter()
            .map(|t| (t.error_ms - clean_mean).powi(2))
            .sum::<f64>()
            / clean_n as f64;

        Some(CalibrationResult {
            raw_tap_count: n,
            clean_tap_count: clean_n,
            mean_offset_ms: clean_mean,
            std_dev_ms: clean_variance.sqrt(),
            recommended_global_offset_ms: -clean_mean,
        })
    }

    pub fn reset(&mut self) {
        self.taps.clear();
    }
}

/// Settings screen tab navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Gameplay,
    Audio,
    KeyBindings,
    Calibration,
}

/// State model for the Settings screen.
#[derive(Debug, Clone)]
pub struct SettingsScreen {
    pub config: SettingsConfig,
    pub active_tab: SettingsTab,
    pub wizard: CalibrationWizard,
    pub awaiting_key_rebind: Option<(String, usize)>, // (mode "4K"/"7K", lane index)
}

impl SettingsScreen {
    pub fn new(config: SettingsConfig) -> Self {
        Self {
            config,
            active_tab: SettingsTab::Gameplay,
            wizard: CalibrationWizard::new(),
            awaiting_key_rebind: None,
        }
    }

    pub fn start_key_rebind(&mut self, mode: &str, lane: usize) {
        self.awaiting_key_rebind = Some((mode.to_string(), lane));
    }

    pub fn apply_key_rebind(&mut self, new_key: &str) -> bool {
        if let Some((mode, lane)) = self.awaiting_key_rebind.take() {
            let key = new_key.to_uppercase();
            if mode == "4K" {
                if lane < self.config.key_bindings_4k.len() {
                    self.config.key_bindings_4k[lane] = key;
                    return true;
                }
            } else if mode == "7K" && lane < self.config.key_bindings_7k.len() {
                self.config.key_bindings_7k[lane] = key;
                return true;
            }
        }
        false
    }
}
