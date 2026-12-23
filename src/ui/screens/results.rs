//! Results screen displaying score summary, grades, clear badges, and hit timing distribution.

use serde::{Deserialize, Serialize};
use crate::core::scoring::{ClearBadge, Grade, ScoreSummary};

/// Hit timing deviation statistics for scatter plot and Gaussian analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingStatistics {
    pub mean_error_ms: f64,
    pub std_dev_ms: f64,
    pub min_error_ms: f64,
    pub max_error_ms: f64,
    pub early_count: usize,
    pub late_count: usize,
    pub perfect_count: usize,
}

impl TimingStatistics {
    /// Computes timing deviation statistics from a list of millisecond offsets.
    pub fn compute(offsets: &[f64]) -> Self {
        if offsets.is_empty() {
            return Self {
                mean_error_ms: 0.0,
                std_dev_ms: 0.0,
                min_error_ms: 0.0,
                max_error_ms: 0.0,
                early_count: 0,
                late_count: 0,
                perfect_count: 0,
            };
        }

        let n = offsets.len() as f64;
        let sum: f64 = offsets.iter().sum();
        let mean = sum / n;

        let variance = offsets.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / n;
        let std_dev = variance.sqrt();

        let mut min_err = f64::INFINITY;
        let mut max_err = f64::NEG_INFINITY;
        let mut early = 0;
        let mut late = 0;
        let mut perfect = 0;

        for &x in offsets {
            if x < min_err { min_err = x; }
            if x > max_err { max_err = x; }
            if x < -5.0 {
                early += 1;
            } else if x > 5.0 {
                late += 1;
            } else {
                perfect += 1;
            }
        }

        Self {
            mean_error_ms: mean,
            std_dev_ms: std_dev,
            min_error_ms: min_err,
            max_error_ms: max_err,
            early_count: early,
            late_count: late,
            perfect_count: perfect,
        }
    }
}

/// State model for the stage Results screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultsScreen {
    pub song_title: String,
    pub artist: String,
    pub difficulty_name: String,
    pub difficulty_level: u32,
    pub jacket_file: String,
    pub summary: ScoreSummary,
    pub timing_stats: TimingStatistics,
}

impl ResultsScreen {
    /// Creates a new ResultsScreen from song metadata, score summary, and hit offsets.
    pub fn new(
        song_title: impl Into<String>,
        artist: impl Into<String>,
        difficulty_name: impl Into<String>,
        difficulty_level: u32,
        jacket_file: impl Into<String>,
        summary: ScoreSummary,
        hit_offsets: &[f64],
    ) -> Self {
        let timing_stats = TimingStatistics::compute(hit_offsets);
        Self {
            song_title: song_title.into(),
            artist: artist.into(),
            difficulty_name: difficulty_name.into(),
            difficulty_level,
            jacket_file: jacket_file.into(),
            summary,
            timing_stats,
        }
    }

    /// Returns the awarded grade.
    pub fn grade(&self) -> Grade {
        self.summary.grade
    }

    /// Returns the awarded clear badge.
    pub fn badge(&self) -> ClearBadge {
        self.summary.badge
    }

    /// Formatted 7-digit score.
    pub fn formatted_score(&self) -> String {
        format!("{:07}", self.summary.score)
    }

    /// Formatted accuracy percentage.
    pub fn formatted_accuracy(&self) -> String {
        format!("{:.2}%", self.summary.accuracy)
    }
}
