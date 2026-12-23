//! High-precision piecewise linear timing conversion and lookup map.

use serde::{Deserialize, Serialize};

/// Timing point representing tempo, meter, and visual scroll speed changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingPoint {
    /// Timestamp in milliseconds where this timing point takes effect.
    pub time_ms: f64,
    /// Beats per minute starting at this timestamp.
    pub bpm: f64,
    /// Time signature as (numerator, denominator), e.g., (4, 4) or (3, 4).
    #[serde(default = "default_time_signature")]
    pub time_signature: (u32, u32),
    /// Visual scroll speed multiplier (1.0 = standard speed).
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f64,
}

fn default_time_signature() -> (u32, u32) {
    (4, 4)
}

fn default_scroll_speed() -> f64 {
    1.0
}

/// Precomputed timing lookup table for sample-accurate O(log N) conversions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingMap {
    /// Chronologically sorted list of timing points.
    pub timing_points: Vec<TimingPoint>,
    /// Cumulative musical beat count at the start of each timing point.
    pub accumulated_beats: Vec<f64>,
    /// Cumulative visual scroll distance units at the start of each timing point.
    pub accumulated_distances: Vec<f64>,
}

impl TimingMap {
    /// Creates a new `TimingMap` from a slice of `TimingPoint`s.
    /// If empty, initializes with a fallback timing point at 0ms, 120 BPM.
    pub fn new(timing_points: &[TimingPoint]) -> Self {
        if timing_points.is_empty() {
            let default_tp = TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            };
            return Self {
                timing_points: vec![default_tp],
                accumulated_beats: vec![0.0],
                accumulated_distances: vec![0.0],
            };
        }

        let n = timing_points.len();
        let mut accumulated_beats = Vec::with_capacity(n);
        let mut accumulated_distances = Vec::with_capacity(n);

        accumulated_beats.push(0.0);
        accumulated_distances.push(0.0);

        let mut curr_beat = 0.0;
        let mut curr_dist = 0.0;

        for i in 1..n {
            let prev = &timing_points[i - 1];
            let next = &timing_points[i];
            let delta_ms = next.time_ms - prev.time_ms;

            curr_beat += delta_ms * (prev.bpm / 60000.0);
            curr_dist += delta_ms * prev.scroll_speed;

            accumulated_beats.push(curr_beat);
            accumulated_distances.push(curr_dist);
        }

        Self {
            timing_points: timing_points.to_vec(),
            accumulated_beats,
            accumulated_distances,
        }
    }

    /// Converts absolute time in milliseconds to continuous musical beat position.
    /// Time complexity: O(log N).
    pub fn ms_to_beat(&self, time_ms: f64) -> f64 {
        let n = self.timing_points.len();
        if n == 1 {
            let tp = &self.timing_points[0];
            return (time_ms - tp.time_ms) * (tp.bpm / 60000.0);
        }

        let idx = self.timing_points.partition_point(|tp| tp.time_ms <= time_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };

        let tp = &self.timing_points[seg_idx];
        let base_beat = self.accumulated_beats[seg_idx];
        let delta_ms = time_ms - tp.time_ms;

        base_beat + delta_ms * (tp.bpm / 60000.0)
    }

    /// Converts musical beat position to absolute time in milliseconds.
    /// Time complexity: O(log N).
    pub fn beat_to_ms(&self, target_beat: f64) -> f64 {
        let n = self.timing_points.len();
        if n == 1 {
            let tp = &self.timing_points[0];
            return tp.time_ms + target_beat * (60000.0 / tp.bpm);
        }

        let idx = self.accumulated_beats.partition_point(|&b| b <= target_beat);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };

        let tp = &self.timing_points[seg_idx];
        let base_beat = self.accumulated_beats[seg_idx];
        let delta_beat = target_beat - base_beat;

        tp.time_ms + delta_beat * (60000.0 / tp.bpm)
    }

    /// Computes cumulative visual scroll distance at timestamp `time_ms`.
    /// Time complexity: O(log N).
    pub fn time_to_visual_distance(&self, time_ms: f64) -> f64 {
        let n = self.timing_points.len();
        if n == 1 {
            let tp = &self.timing_points[0];
            return (time_ms - tp.time_ms) * tp.scroll_speed;
        }

        let idx = self.timing_points.partition_point(|tp| tp.time_ms <= time_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };

        let tp = &self.timing_points[seg_idx];
        let base_dist = self.accumulated_distances[seg_idx];
        let delta_ms = time_ms - tp.time_ms;

        base_dist + delta_ms * tp.scroll_speed
    }

    /// Returns the active timing point at `time_ms`.
    /// Time complexity: O(log N).
    pub fn active_timing_point_at_ms(&self, time_ms: f64) -> &TimingPoint {
        let idx = self.timing_points.partition_point(|tp| tp.time_ms <= time_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };
        &self.timing_points[seg_idx]
    }
}

/// Standalone helper converting a musical beat number into a millisecond timestamp using piecewise linear interpolation.
pub fn beat_to_ms(timing_points: &[TimingPoint], target_beat: f64, fallback_bpm: f64) -> f64 {
    if timing_points.is_empty() {
        let bpm = if fallback_bpm > 0.0 { fallback_bpm } else { 120.0 };
        return target_beat * (60000.0 / bpm);
    }
    let map = TimingMap::new(timing_points);
    map.beat_to_ms(target_beat)
}

/// Standalone helper converting a millisecond timestamp into a musical beat position.
pub fn ms_to_beat(timing_points: &[TimingPoint], target_ms: f64, fallback_bpm: f64) -> f64 {
    if timing_points.is_empty() {
        let bpm = if fallback_bpm > 0.0 { fallback_bpm } else { 120.0 };
        return target_ms / (60000.0 / bpm);
    }
    let map = TimingMap::new(timing_points);
    map.ms_to_beat(target_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_timing_point_conversions() {
        let tp = vec![TimingPoint {
            time_ms: 0.0,
            bpm: 120.0, // 1 beat = 500 ms
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }];
        let map = TimingMap::new(&tp);

        // Forward conversion (ms -> beat)
        assert_eq!(map.ms_to_beat(0.0), 0.0);
        assert_eq!(map.ms_to_beat(500.0), 1.0);
        assert_eq!(map.ms_to_beat(1000.0), 2.0);
        assert_eq!(map.ms_to_beat(-500.0), -1.0);

        // Inverse conversion (beat -> ms)
        assert_eq!(map.beat_to_ms(0.0), 0.0);
        assert_eq!(map.beat_to_ms(1.0), 500.0);
        assert_eq!(map.beat_to_ms(2.5), 1250.0);
        assert_eq!(map.beat_to_ms(-1.0), -500.0);

        // Roundtrip identity
        for test_beat in [-10.0, -1.5, 0.0, 0.25, 1.0, 3.5, 100.0] {
            let ms = map.beat_to_ms(test_beat);
            let roundtrip_beat = map.ms_to_beat(ms);
            assert!((test_beat - roundtrip_beat).abs() < 1e-9);
        }
    }

    #[test]
    fn test_multiple_bpm_timing_points_and_boundaries() {
        // P0: [0ms..1000ms] at 120 BPM (2.0 beats in 1000ms, 1 beat = 500ms)
        // P1: [1000ms..2000ms] at 240 BPM (4.0 beats in 1000ms, 1 beat = 250ms)
        // P2: [2000ms..] at 60 BPM (1 beat = 1000ms)
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 1000.0,
                bpm: 240.0,
                time_signature: (4, 4),
                scroll_speed: 1.5,
            },
            TimingPoint {
                time_ms: 2000.0,
                bpm: 60.0,
                time_signature: (3, 4),
                scroll_speed: 0.8,
            },
        ];
        let map = TimingMap::new(&tp);

        // Check cumulative beats at boundaries
        assert_eq!(map.accumulated_beats[0], 0.0);
        assert_eq!(map.accumulated_beats[1], 2.0);
        assert_eq!(map.accumulated_beats[2], 6.0); // 2.0 + 1000ms * (240/60000) = 6.0

        // Exact boundary checks
        assert_eq!(map.ms_to_beat(0.0), 0.0);
        assert_eq!(map.ms_to_beat(1000.0), 2.0);
        assert_eq!(map.ms_to_beat(2000.0), 6.0);

        assert_eq!(map.beat_to_ms(0.0), 0.0);
        assert_eq!(map.beat_to_ms(2.0), 1000.0);
        assert_eq!(map.beat_to_ms(6.0), 2000.0);

        // Mid-segment checks
        assert_eq!(map.ms_to_beat(500.0), 1.0);
        assert_eq!(map.ms_to_beat(1250.0), 3.0); // 2.0 + 250ms * (240/60000) = 3.0
        assert_eq!(map.ms_to_beat(3000.0), 7.0); // 6.0 + 1000ms * (60/60000) = 7.0

        // Roundtrip identity across all segments
        let test_beats = [-5.0, 0.0, 1.0, 2.0, 2.5, 5.9, 6.0, 7.5, 20.0];
        for b in test_beats {
            let ms = map.beat_to_ms(b);
            let b_rec = map.ms_to_beat(ms);
            assert!(
                (b - b_rec).abs() < 1e-9,
                "Failed for beat {}: ms={}, b_rec={}",
                b,
                ms,
                b_rec
            );
        }
    }

    #[test]
    fn test_non_zero_initial_timing_point() {
        let tp = vec![TimingPoint {
            time_ms: 1000.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }];
        let map = TimingMap::new(&tp);

        assert_eq!(map.ms_to_beat(1000.0), 0.0);
        assert_eq!(map.ms_to_beat(0.0), -2.0); // -1000ms * (120/60000) = -2.0 beats
        assert_eq!(map.beat_to_ms(0.0), 1000.0);
        assert_eq!(map.beat_to_ms(-2.0), 0.0);
    }

    #[test]
    fn test_negative_and_leadin_timestamps() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 1000.0,
                bpm: 180.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_eq!(map.ms_to_beat(-1000.0), -2.0);
        assert_eq!(map.beat_to_ms(-2.0), -1000.0);
    }

    #[test]
    fn test_visual_distance_calculation() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 1000.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 2.0,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_eq!(map.time_to_visual_distance(0.0), 0.0);
        assert_eq!(map.time_to_visual_distance(500.0), 500.0);
        assert_eq!(map.time_to_visual_distance(1000.0), 1000.0);
        assert_eq!(map.time_to_visual_distance(1500.0), 2000.0); // 1000 + 500 * 2.0 = 2000
    }

    #[test]
    fn test_active_timing_point_lookup() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 1000.0,
                bpm: 180.0,
                time_signature: (4, 4),
                scroll_speed: 1.5,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_eq!(map.active_timing_point_at_ms(-500.0).bpm, 120.0);
        assert_eq!(map.active_timing_point_at_ms(500.0).bpm, 120.0);
        assert_eq!(map.active_timing_point_at_ms(1000.0).bpm, 180.0);
        assert_eq!(map.active_timing_point_at_ms(2500.0).bpm, 180.0);
    }

    #[test]
    fn test_standalone_helpers_and_empty_fallback() {
        let tp: Vec<TimingPoint> = vec![];
        assert_eq!(beat_to_ms(&tp, 2.0, 120.0), 1000.0);
        assert_eq!(ms_to_beat(&tp, 1000.0, 120.0), 2.0);

        let default_map = TimingMap::new(&tp);
        assert_eq!(default_map.ms_to_beat(500.0), 1.0);
        assert_eq!(default_map.beat_to_ms(1.0), 500.0);
    }
}
