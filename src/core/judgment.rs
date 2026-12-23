//! Hit judgment windows, evaluation types, and timing engine.

use serde::{Deserialize, Serialize};
use crate::core::chart::SoundEffect;

/// Discrete timing judgment tier for a rhythm note hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Judgment {
    Marvelous,
    Great,
    Good,
    Bad,
    Miss,
}

/// Backwards compatibility alias for `Judgment`.
pub type HitJudgment = Judgment;

impl Judgment {
    /// Returns the accuracy weighting factor in [0.0, 1.0].
    #[inline]
    pub fn accuracy_weight(&self) -> f64 {
        match self {
            Judgment::Marvelous => 1.0,
            Judgment::Great => 0.8,
            Judgment::Good => 0.5,
            Judgment::Bad => 0.0,
            Judgment::Miss => 0.0,
        }
    }

    /// Score weight associated with this judgment (alias for accuracy_weight).
    #[inline]
    pub fn score_weight(self) -> f64 {
        self.accuracy_weight()
    }

    /// Returns true if this judgment counts as a successful note hit.
    #[inline]
    pub fn is_hit(&self) -> bool {
        matches!(self, Judgment::Marvelous | Judgment::Great | Judgment::Good)
    }

    /// Whether this judgment preserves or increases combo (alias for is_hit).
    #[inline]
    pub fn increases_combo(self) -> bool {
        self.is_hit()
    }

    /// Returns true if this judgment breaks the active combo streak.
    #[inline]
    pub fn breaks_combo(&self) -> bool {
        matches!(self, Judgment::Bad | Judgment::Miss)
    }

    /// Returns the human-readable display name.
    #[inline]
    pub fn name(&self) -> &'static str {
        match self {
            Judgment::Marvelous => "Marvelous",
            Judgment::Great => "Great",
            Judgment::Good => "Good",
            Judgment::Bad => "Bad",
            Judgment::Miss => "Miss",
        }
    }
}

/// Standard hit windows in milliseconds.
pub const MARVELOUS_WINDOW_MS: f64 = 22.5;
pub const GREAT_WINDOW_MS: f64 = 45.0;
pub const GOOD_WINDOW_MS: f64 = 90.0;
pub const BAD_WINDOW_MS: f64 = 135.0;
pub const HOLD_GRACE_PERIOD_MS: f64 = 100.0;

/// Millisecond thresholds for judgment windows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TimingWindows {
    pub marvelous_ms: f64,
    pub great_ms: f64,
    pub good_ms: f64,
    pub bad_ms: f64,
}

impl TimingWindows {
    /// Standard timing windows according to the EMMG specification:
    /// - Marvelous: ±22.5 ms
    /// - Great: ±45.0 ms
    /// - Good: ±90.0 ms
    /// - Bad: ±135.0 ms
    pub fn standard() -> Self {
        Self {
            marvelous_ms: MARVELOUS_WINDOW_MS,
            great_ms: GREAT_WINDOW_MS,
            good_ms: GOOD_WINDOW_MS,
            bad_ms: BAD_WINDOW_MS,
        }
    }

    /// Validates that all timing windows are strictly positive and monotonically non-decreasing.
    pub fn is_valid(&self) -> bool {
        self.marvelous_ms > 0.0
            && self.marvelous_ms <= self.great_ms
            && self.great_ms <= self.good_ms
            && self.good_ms <= self.bad_ms
    }
}

impl Default for TimingWindows {
    fn default() -> Self {
        Self::standard()
    }
}

/// Result payload emitted when a note is judged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JudgmentResult {
    /// Unique identifier of the judged note.
    pub note_id: u64,
    /// Lane index where the note was located.
    pub lane: u32,
    /// Evaluated judgment tier.
    pub judgment: Judgment,
    /// Timing deviation in milliseconds (negative = early, positive = late, 0.0 = exact).
    pub offset_ms: f64,
    /// Optional hitsound audio effect to play upon judgment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_effect: Option<SoundEffect>,
}

/// Timing judgment evaluation engine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JudgmentEngine {
    pub windows: TimingWindows,
}

impl JudgmentEngine {
    /// Creates a new judgment engine with custom timing windows.
    pub fn new(windows: TimingWindows) -> Self {
        Self { windows }
    }

    /// Creates a judgment engine with standard EMMG timing windows.
    pub fn standard() -> Self {
        Self {
            windows: TimingWindows::standard(),
        }
    }

    /// Returns a reference to the active timing windows.
    pub fn windows(&self) -> &TimingWindows {
        &self.windows
    }

    /// Returns true if an absolute timing difference falls within the hittable window (|diff| <= bad_ms).
    #[inline]
    pub fn is_in_hit_window(&self, abs_diff_ms: f64) -> bool {
        abs_diff_ms <= self.windows.bad_ms
    }

    /// Returns true if current time has passed beyond the late miss threshold (current_time > note_time + bad_ms).
    #[inline]
    pub fn is_past_miss_window(&self, note_time_ms: f64, current_time_ms: f64) -> bool {
        current_time_ms > note_time_ms + self.windows.bad_ms
    }

    /// Evaluates a signed timing offset (input_time - note_time) into a discrete Judgment tier.
    #[inline]
    pub fn evaluate_offset(&self, diff_ms: f64) -> Judgment {
        let abs_diff = diff_ms.abs();
        if abs_diff <= self.windows.marvelous_ms {
            Judgment::Marvelous
        } else if abs_diff <= self.windows.great_ms {
            Judgment::Great
        } else if abs_diff <= self.windows.good_ms {
            Judgment::Good
        } else if abs_diff <= self.windows.bad_ms {
            Judgment::Bad
        } else {
            Judgment::Miss
        }
    }
}

impl Default for JudgmentEngine {
    fn default() -> Self {
        Self::standard()
    }
}

/// Convenience standalone function to evaluate a hit offset with standard timing windows.
pub fn evaluate_hit(offset_ms: f64) -> Judgment {
    let engine = JudgmentEngine::standard();
    engine.evaluate_offset(offset_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_timing_windows_standard() {
        let windows = TimingWindows::standard();
        assert_eq!(windows.marvelous_ms, 22.5);
        assert_eq!(windows.great_ms, 45.0);
        assert_eq!(windows.good_ms, 90.0);
        assert_eq!(windows.bad_ms, 135.0);
        assert!(windows.is_valid());
    }

    #[test]
    fn test_timing_windows_validation() {
        let invalid1 = TimingWindows {
            marvelous_ms: -1.0,
            great_ms: 45.0,
            good_ms: 90.0,
            bad_ms: 135.0,
        };
        assert!(!invalid1.is_valid());

        let invalid2 = TimingWindows {
            marvelous_ms: 50.0,
            great_ms: 45.0,
            good_ms: 90.0,
            bad_ms: 135.0,
        };
        assert!(!invalid2.is_valid());
    }

    #[test]
    fn test_judgment_properties() {
        assert_eq!(Judgment::Marvelous.accuracy_weight(), 1.0);
        assert_eq!(Judgment::Great.accuracy_weight(), 0.8);
        assert_eq!(Judgment::Good.accuracy_weight(), 0.5);
        assert_eq!(Judgment::Bad.accuracy_weight(), 0.0);
        assert_eq!(Judgment::Miss.accuracy_weight(), 0.0);

        assert!(Judgment::Marvelous.is_hit());
        assert!(Judgment::Great.is_hit());
        assert!(Judgment::Good.is_hit());
        assert!(!Judgment::Bad.is_hit());
        assert!(!Judgment::Miss.is_hit());

        assert!(!Judgment::Marvelous.breaks_combo());
        assert!(!Judgment::Great.breaks_combo());
        assert!(!Judgment::Good.breaks_combo());
        assert!(Judgment::Bad.breaks_combo());
        assert!(Judgment::Miss.breaks_combo());

        assert_eq!(Judgment::Marvelous.name(), "Marvelous");
        assert_eq!(Judgment::Great.name(), "Great");
        assert_eq!(Judgment::Good.name(), "Good");
        assert_eq!(Judgment::Bad.name(), "Bad");
        assert_eq!(Judgment::Miss.name(), "Miss");
    }

    #[test]
    fn test_exact_boundaries_positive() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(0.0), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(22.5), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(22.5001), Judgment::Great);
        assert_eq!(engine.evaluate_offset(45.0), Judgment::Great);
        assert_eq!(engine.evaluate_offset(45.0001), Judgment::Good);
        assert_eq!(engine.evaluate_offset(90.0), Judgment::Good);
        assert_eq!(engine.evaluate_offset(90.0001), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(135.0), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(135.0001), Judgment::Miss);
    }

    #[test]
    fn test_exact_boundaries_negative() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(-22.5), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(-22.5001), Judgment::Great);
        assert_eq!(engine.evaluate_offset(-45.0), Judgment::Great);
        assert_eq!(engine.evaluate_offset(-45.0001), Judgment::Good);
        assert_eq!(engine.evaluate_offset(-90.0), Judgment::Good);
        assert_eq!(engine.evaluate_offset(-90.0001), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(-135.0), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(-135.0001), Judgment::Miss);
    }

    #[test]
    fn test_hit_window_check() {
        let engine = JudgmentEngine::standard();
        assert!(engine.is_in_hit_window(0.0));
        assert!(engine.is_in_hit_window(22.5));
        assert!(engine.is_in_hit_window(135.0));
        assert!(!engine.is_in_hit_window(135.01));
    }

    #[test]
    fn test_past_miss_window_check() {
        let engine = JudgmentEngine::standard();
        assert!(!engine.is_past_miss_window(1000.0, 1000.0));
        assert!(!engine.is_past_miss_window(1000.0, 1135.0));
        assert!(engine.is_past_miss_window(1000.0, 1135.1));
    }

    #[test]
    fn test_judgment_serde_roundtrip() {
        let result = JudgmentResult {
            note_id: 42,
            lane: 2,
            judgment: Judgment::Great,
            offset_ms: 32.1,
            sound_effect: None,
        };
        let json_str = serde_json::to_string(&result).expect("Serialization failed");
        let deserialized: JudgmentResult =
            serde_json::from_str(&json_str).expect("Deserialization failed");
        assert_eq!(result, deserialized);
    }

    #[test]
    fn test_standalone_evaluate_hit() {
        assert_eq!(evaluate_hit(10.0), Judgment::Marvelous);
        assert_eq!(evaluate_hit(30.0), Judgment::Great);
        assert_eq!(evaluate_hit(60.0), Judgment::Good);
        assert_eq!(evaluate_hit(100.0), Judgment::Bad);
        assert_eq!(evaluate_hit(200.0), Judgment::Miss);
    }
}
