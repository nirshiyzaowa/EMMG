//! 1,000,000 max score, combo multiplier, accuracy, grade, and badge calculations.

use serde::{Deserialize, Serialize};
use crate::core::judgment::{Judgment, JudgmentResult};

/// Performance evaluation grade based on final score and accuracy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Grade {
    SS,
    S,
    A,
    B,
    C,
    D,
    F,
}

impl Grade {
    /// Determines grade from a total score value.
    pub fn from_score(score: u32) -> Self {
        if score >= 980_000 {
            Grade::SS
        } else if score >= 950_000 {
            Grade::S
        } else if score >= 900_000 {
            Grade::A
        } else if score >= 800_000 {
            Grade::B
        } else if score >= 700_000 {
            Grade::C
        } else if score >= 600_000 {
            Grade::D
        } else {
            Grade::F
        }
    }

    /// Determines grade from both score and accuracy percentage.
    pub fn from_score_and_accuracy(score: u32, accuracy: f64) -> Self {
        if score >= 980_000 && accuracy >= 98.0 {
            Grade::SS
        } else if score >= 950_000 && accuracy >= 95.0 {
            Grade::S
        } else if score >= 900_000 {
            Grade::A
        } else if score >= 800_000 {
            Grade::B
        } else if score >= 700_000 {
            Grade::C
        } else if score >= 600_000 {
            Grade::D
        } else {
            Grade::F
        }
    }

    /// Returns the human-readable display name.
    pub fn name(&self) -> &'static str {
        match self {
            Grade::SS => "SS",
            Grade::S => "S",
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
            Grade::D => "D",
            Grade::F => "F",
        }
    }
}

/// Clear achievement badge for a completed play session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ClearBadge {
    AllMarvelous,
    FullCombo,
    Clear,
    Failed,
}

impl ClearBadge {
    pub fn name(&self) -> &'static str {
        match self {
            ClearBadge::AllMarvelous => "All Marvelous",
            ClearBadge::FullCombo => "Full Combo",
            ClearBadge::Clear => "Clear",
            ClearBadge::Failed => "Failed",
        }
    }
}

/// Summary snapshot for the Results screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreSummary {
    pub score: u32,
    pub accuracy: f64,
    pub grade: Grade,
    pub badge: ClearBadge,
    pub max_combo: u32,
    pub total_notes: u32,
    pub marvelous_count: u32,
    pub great_count: u32,
    pub good_count: u32,
    pub bad_count: u32,
    pub miss_count: u32,
}

/// State machine tracking real-time score, combo, accuracy, and judgment counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreTracker {
    pub total_notes: u32,
    pub judged_count: u32,
    pub marvelous_count: u32,
    pub great_count: u32,
    pub good_count: u32,
    pub bad_count: u32,
    pub miss_count: u32,
    pub current_combo: u32,
    pub max_combo: u32,
    pub weighted_acc_sum: f64,
    pub combo_bonus_sum: f64,
    pub max_possible_combo_sum: f64,
}

impl Default for ScoreTracker {
    fn default() -> Self {
        Self::new(0)
    }
}

/// Helper trait allowing flexible parameter passing to `record_judgment`.
pub trait AsJudgment {
    fn as_judgment(&self) -> Judgment;
}

impl AsJudgment for Judgment {
    #[inline]
    fn as_judgment(&self) -> Judgment {
        *self
    }
}

impl AsJudgment for &Judgment {
    #[inline]
    fn as_judgment(&self) -> Judgment {
        **self
    }
}

impl AsJudgment for JudgmentResult {
    #[inline]
    fn as_judgment(&self) -> Judgment {
        self.judgment
    }
}

impl AsJudgment for &JudgmentResult {
    #[inline]
    fn as_judgment(&self) -> Judgment {
        self.judgment
    }
}

impl ScoreTracker {
    /// Creates a new ScoreTracker initialized for a chart with `total_notes`.
    pub fn new(total_notes: u32) -> Self {
        let max_combo_sum = Self::compute_max_combo_sum(total_notes);
        Self {
            total_notes,
            judged_count: 0,
            marvelous_count: 0,
            great_count: 0,
            good_count: 0,
            bad_count: 0,
            miss_count: 0,
            current_combo: 0,
            max_combo: 0,
            weighted_acc_sum: 0.0,
            combo_bonus_sum: 0.0,
            max_possible_combo_sum: max_combo_sum,
        }
    }

    /// Computes the maximum possible combo sum C_max = sum_{k=1}^N m(k).
    pub fn compute_max_combo_sum(total_notes: u32) -> f64 {
        let safe_total = total_notes.max(1);
        let sum: f64 = (1..=safe_total).map(Self::combo_multiplier).sum();
        if sum <= 0.0 { 1.0 } else { sum }
    }

    /// Computes the combo multiplier m(c) = min(1.0 + floor(c / 20) * 0.1, 2.0).
    #[inline]
    pub fn combo_multiplier(combo: u32) -> f64 {
        let mult = 1.0 + (combo / 20) as f64 * 0.1;
        mult.min(2.0)
    }

    /// Records a note judgment (accepts Judgment, &Judgment, JudgmentResult, &JudgmentResult) and updates all internal metrics.
    pub fn record_judgment<J: AsJudgment>(&mut self, res: J) {
        self.record_judgment_type(res.as_judgment());
    }

    /// Records a raw judgment tier and updates all internal metrics.
    pub fn record_judgment_type(&mut self, judgment: Judgment) {
        self.judged_count += 1;

        let weight = match judgment {
            Judgment::Marvelous => {
                self.marvelous_count += 1;
                self.current_combo += 1;
                1.0
            }
            Judgment::Great => {
                self.great_count += 1;
                self.current_combo += 1;
                0.8
            }
            Judgment::Good => {
                self.good_count += 1;
                self.current_combo += 1;
                0.5
            }
            Judgment::Bad => {
                self.bad_count += 1;
                self.current_combo = 0;
                0.0
            }
            Judgment::Miss => {
                self.miss_count += 1;
                self.current_combo = 0;
                0.0
            }
        };

        if self.current_combo > self.max_combo {
            self.max_combo = self.current_combo;
        }

        self.weighted_acc_sum += weight;
        if judgment.is_hit() {
            self.combo_bonus_sum += weight * Self::combo_multiplier(self.current_combo);
        }
    }

    /// Calculates the base accuracy score (out of 900,000).
    #[inline]
    pub fn base_score(&self) -> f64 {
        if self.total_notes == 0 {
            return 0.0;
        }
        900_000.0 * (self.weighted_acc_sum / self.total_notes as f64)
    }

    /// Calculates the combo bonus score (out of 100,000).
    #[inline]
    pub fn combo_score(&self) -> f64 {
        if self.total_notes == 0 {
            return 0.0;
        }
        100_000.0 * (self.combo_bonus_sum / self.max_possible_combo_sum)
    }

    /// Returns the total current score in [0, 1,000,000].
    #[inline]
    pub fn current_score(&self) -> u32 {
        let total = (self.base_score() + self.combo_score()).round();
        (total as u32).min(1_000_000)
    }

    /// Returns the current active combo.
    #[inline]
    pub fn current_combo(&self) -> u32 {
        self.current_combo
    }

    /// Returns the peak combo achieved in this session.
    #[inline]
    pub fn max_combo(&self) -> u32 {
        self.max_combo
    }

    /// Calculates accuracy percentage (0.0% to 100.0%).
    #[inline]
    pub fn accuracy_percentage(&self) -> f64 {
        if self.judged_count == 0 {
            return 100.0;
        }
        (self.weighted_acc_sum / self.judged_count as f64) * 100.0
    }

    /// Computes the final grade.
    pub fn final_grade(&self) -> Grade {
        Grade::from_score_and_accuracy(self.current_score(), self.accuracy_percentage())
    }

    /// Computes the clear badge achievement.
    pub fn clear_badge(&self) -> ClearBadge {
        if self.judged_count == 0 || self.judged_count < self.total_notes {
            return ClearBadge::Failed;
        }

        if self.miss_count == 0
            && self.bad_count == 0
            && self.good_count == 0
            && self.great_count == 0
            && self.marvelous_count == self.total_notes
            && self.total_notes > 0
        {
            ClearBadge::AllMarvelous
        } else if self.miss_count == 0 && self.bad_count == 0 && self.total_notes > 0 {
            ClearBadge::FullCombo
        } else if self.final_grade() != Grade::F {
            ClearBadge::Clear
        } else {
            ClearBadge::Failed
        }
    }

    /// Generates a comprehensive summary snapshot for the results screen.
    pub fn summary(&self) -> ScoreSummary {
        ScoreSummary {
            score: self.current_score(),
            accuracy: self.accuracy_percentage(),
            grade: self.final_grade(),
            badge: self.clear_badge(),
            max_combo: self.max_combo(),
            total_notes: self.total_notes,
            marvelous_count: self.marvelous_count,
            great_count: self.great_count,
            good_count: self.good_count,
            bad_count: self.bad_count,
            miss_count: self.miss_count,
        }
    }

    /// Resets all counters for a new chart with `total_notes`.
    pub fn reset(&mut self, total_notes: u32) {
        *self = Self::new(total_notes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_combo_multiplier_curve() {
        assert_eq!(ScoreTracker::combo_multiplier(0), 1.0);
        assert_eq!(ScoreTracker::combo_multiplier(19), 1.0);
        assert_eq!(ScoreTracker::combo_multiplier(20), 1.1);
        assert_eq!(ScoreTracker::combo_multiplier(39), 1.1);
        assert_eq!(ScoreTracker::combo_multiplier(40), 1.2);
        assert_eq!(ScoreTracker::combo_multiplier(199), 1.9);
        assert_eq!(ScoreTracker::combo_multiplier(200), 2.0);
        assert_eq!(ScoreTracker::combo_multiplier(500), 2.0);
    }

    #[test]
    fn test_all_marvelous_perfect_play() {
        let mut tracker = ScoreTracker::new(100);
        for i in 1..=100 {
            tracker.record_judgment_type(Judgment::Marvelous);
            assert_eq!(tracker.current_combo(), i);
        }
        assert_eq!(tracker.current_score(), 1_000_000);
        assert_eq!(tracker.accuracy_percentage(), 100.0);
        assert_eq!(tracker.final_grade(), Grade::SS);
        assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
    }

    #[test]
    fn test_all_great_play() {
        let mut tracker = ScoreTracker::new(100);
        for _ in 0..100 {
            tracker.record_judgment_type(Judgment::Great);
        }
        assert_eq!(tracker.current_score(), 800_000);
        assert!((tracker.accuracy_percentage() - 80.0).abs() < 1e-9);
        assert_eq!(tracker.final_grade(), Grade::B);
        assert_eq!(tracker.clear_badge(), ClearBadge::FullCombo);
    }

    #[test]
    fn test_all_good_play() {
        let mut tracker = ScoreTracker::new(100);
        for _ in 0..100 {
            tracker.record_judgment_type(Judgment::Good);
        }
        assert_eq!(tracker.current_score(), 500_000);
        assert_eq!(tracker.accuracy_percentage(), 50.0);
        assert_eq!(tracker.final_grade(), Grade::F);
        assert_eq!(tracker.clear_badge(), ClearBadge::FullCombo);
    }

    #[test]
    fn test_all_miss_play() {
        let mut tracker = ScoreTracker::new(100);
        for _ in 0..100 {
            tracker.record_judgment_type(Judgment::Miss);
        }
        assert_eq!(tracker.current_score(), 0);
        assert_eq!(tracker.accuracy_percentage(), 0.0);
        assert_eq!(tracker.final_grade(), Grade::F);
        assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
    }

    #[test]
    fn test_combo_break_on_bad() {
        let mut tracker = ScoreTracker::new(100);
        for _ in 0..50 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        assert_eq!(tracker.current_combo(), 50);

        tracker.record_judgment_type(Judgment::Bad);
        assert_eq!(tracker.current_combo(), 0);
        assert_eq!(tracker.max_combo(), 50);

        for _ in 0..49 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        assert_eq!(tracker.current_combo(), 49);
        assert_eq!(tracker.max_combo(), 50);
        assert!(tracker.current_score() < 1_000_000);
        assert_eq!(tracker.clear_badge(), ClearBadge::Clear);
    }

    #[test]
    fn test_grade_thresholds() {
        assert_eq!(Grade::from_score(980_000), Grade::SS);
        assert_eq!(Grade::from_score(950_000), Grade::S);
        assert_eq!(Grade::from_score(900_000), Grade::A);
        assert_eq!(Grade::from_score(800_000), Grade::B);
        assert_eq!(Grade::from_score(700_000), Grade::C);
        assert_eq!(Grade::from_score(600_000), Grade::D);
        assert_eq!(Grade::from_score(599_999), Grade::F);

        assert_eq!(Grade::from_score_and_accuracy(985_000, 99.0), Grade::SS);
        assert_eq!(Grade::from_score_and_accuracy(985_000, 97.0), Grade::S);
    }

    #[test]
    fn test_single_note_chart() {
        let mut tracker = ScoreTracker::new(1);
        tracker.record_judgment_type(Judgment::Marvelous);
        assert_eq!(tracker.current_score(), 1_000_000);
        assert_eq!(tracker.final_grade(), Grade::SS);
        assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);

        let mut tracker_miss = ScoreTracker::new(1);
        tracker_miss.record_judgment_type(Judgment::Miss);
        assert_eq!(tracker_miss.current_score(), 0);
        assert_eq!(tracker_miss.final_grade(), Grade::F);
        assert_eq!(tracker_miss.clear_badge(), ClearBadge::Failed);
    }

    #[test]
    fn test_zero_notes_edge_case() {
        let tracker = ScoreTracker::new(0);
        assert_eq!(tracker.current_score(), 0);
        assert_eq!(tracker.accuracy_percentage(), 100.0);
        assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
    }

    #[test]
    fn test_score_summary_generation() {
        let mut tracker = ScoreTracker::new(10);
        for _ in 0..8 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        tracker.record_judgment_type(Judgment::Great);
        tracker.record_judgment_type(Judgment::Good);

        let summary = tracker.summary();
        assert_eq!(summary.total_notes, 10);
        assert_eq!(summary.marvelous_count, 8);
        assert_eq!(summary.great_count, 1);
        assert_eq!(summary.good_count, 1);
        assert_eq!(summary.bad_count, 0);
        assert_eq!(summary.miss_count, 0);
        assert_eq!(summary.max_combo, 10);
        assert_eq!(summary.badge, ClearBadge::FullCombo);
    }

    #[test]
    fn test_score_tracker_reset() {
        let mut tracker = ScoreTracker::new(50);
        tracker.record_judgment_type(Judgment::Marvelous);
        assert_eq!(tracker.judged_count, 1);

        tracker.reset(20);
        assert_eq!(tracker.total_notes, 20);
        assert_eq!(tracker.judged_count, 0);
        assert_eq!(tracker.current_combo(), 0);
    }
}
