//! Musical grid divisions, color-coding, and timeline quantization.

use serde::{Deserialize, Serialize};
use crate::core::timing::TimingMap;

/// Quantization grid division denominators and color-coding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GridDivision {
    /// 1/1 measure (Pure White)
    Whole,
    /// 1/2 beat (Golden Yellow)
    Half,
    /// 1/4 beat (Crimson Red)
    Quarter,
    /// 1/8 beat (Cobalt Blue)
    Eighth,
    /// 1/12 triplet (Royal Purple)
    TripletEighth,
    /// 1/16 division (Electric Orange)
    Sixteenth,
    /// 1/24 triplet (Neon Cyan)
    Triplet16th,
    /// 1/32 division (Coral Deep Orange)
    ThirtySecond,
    /// 1/48 triplet (Magenta Pink)
    Triplet32nd,
    /// 1/64 division (Emerald Green)
    SixtyFourth,
    /// Free / unquantized (Translucent Gray)
    Free,
}

impl GridDivision {
    /// Returns the fractional denominator of the division (0 for Free).
    pub fn denominator(self) -> u32 {
        match self {
            GridDivision::Whole => 1,
            GridDivision::Half => 2,
            GridDivision::Quarter => 4,
            GridDivision::Eighth => 8,
            GridDivision::TripletEighth => 12,
            GridDivision::Sixteenth => 16,
            GridDivision::Triplet16th => 24,
            GridDivision::ThirtySecond => 32,
            GridDivision::Triplet32nd => 48,
            GridDivision::SixtyFourth => 64,
            GridDivision::Free => 0,
        }
    }

    /// Display name of the grid division.
    pub fn name(self) -> &'static str {
        match self {
            GridDivision::Whole => "1/1",
            GridDivision::Half => "1/2",
            GridDivision::Quarter => "1/4",
            GridDivision::Eighth => "1/8",
            GridDivision::TripletEighth => "1/12",
            GridDivision::Sixteenth => "1/16",
            GridDivision::Triplet16th => "1/24",
            GridDivision::ThirtySecond => "1/32",
            GridDivision::Triplet32nd => "1/48",
            GridDivision::SixtyFourth => "1/64",
            GridDivision::Free => "Free",
        }
    }

    /// Millisecond interval between grid lines at a constant BPM.
    pub fn interval_ms(self, bpm: f64) -> f64 {
        let d = self.denominator();
        if d == 0 || bpm <= 0.0 {
            0.0
        } else {
            240_000.0 / (bpm * d as f64)
        }
    }

    /// Color representation as (R, G, B, A) floats in range [0.0, 1.0].
    pub fn color_rgba(self) -> (f32, f32, f32, f32) {
        match self {
            GridDivision::Whole => (1.0, 1.0, 1.0, 1.0),        // #FFFFFF White
            GridDivision::Half => (1.0, 0.843, 0.0, 1.0),       // #FFD700 Yellow
            GridDivision::Quarter => (1.0, 0.231, 0.188, 1.0),   // #FF3B30 Red
            GridDivision::Eighth => (0.0, 0.478, 1.0, 1.0),      // #007AFF Blue
            GridDivision::TripletEighth => (0.686, 0.322, 0.871, 1.0), // #AF52DE Purple
            GridDivision::Sixteenth => (1.0, 0.584, 0.0, 1.0),   // #FF9500 Orange
            GridDivision::Triplet16th => (0.353, 0.784, 0.980, 1.0), // #5AC8FA Cyan
            GridDivision::ThirtySecond => (1.0, 0.392, 0.227, 1.0),  // #FF643A Coral
            GridDivision::Triplet32nd => (1.0, 0.176, 0.333, 1.0),   // #FF2D55 Magenta
            GridDivision::SixtyFourth => (0.204, 0.780, 0.349, 1.0), // #34C759 Green
            GridDivision::Free => (0.557, 0.557, 0.576, 0.5),   // #8E8E93 Gray
        }
    }

    /// Quantizes a timestamp in milliseconds to the nearest division line using a TimingMap.
    pub fn quantize(self, time_ms: f64, timing_map: &TimingMap) -> f64 {
        let d = self.denominator();
        if d == 0 {
            return time_ms;
        }

        let beat = timing_map.ms_to_beat(time_ms);
        let step = 4.0 / d as f64; // In 4/4 time, 1/4 note is 1 beat -> step = 1.0
        let snapped_beat = (beat / step).round() * step;
        timing_map.beat_to_ms(snapped_beat)
    }

    /// Directly quantizes a timestamp given a constant BPM without a full timing map.
    pub fn quantize_direct(self, time_ms: f64, bpm: f64) -> f64 {
        let d = self.denominator();
        if d == 0 || bpm <= 0.0 {
            return time_ms;
        }

        let interval = self.interval_ms(bpm);
        if interval <= 0.0 {
            return time_ms;
        }

        (time_ms / interval).round() * interval
    }
}
