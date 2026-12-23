//! High-performance Canvas highway renderer and note coordinate projection.

use crate::core::chart::{Note, NoteType};
use crate::core::judgment::Judgment;

/// Computes the visual Y coordinate in pixels for a note at a given audio timestamp.
#[inline]
pub fn calculate_note_y(note_time_ms: f64, current_time_ms: f64, receptor_y: f32, scroll_speed: f32) -> f32 {
    receptor_y - ((note_time_ms - current_time_ms) as f32 * scroll_speed)
}

/// Viewport culling for notes sorted by `time_ms` whose span overlaps the visible window.
pub fn cull_visible_notes(
    notes: &[Note],
    current_time_ms: f64,
    visible_window_ms: f64,
) -> Vec<&Note> {
    let window_start = current_time_ms - 200.0;
    let window_end = current_time_ms + visible_window_ms;

    // `notes` is sorted by `time_ms` (start time), so the upper bound can be binary-searched.
    // `end_time_ms()` is not monotonic when a hold note spans past subsequent tap or shorter hold
    // notes, so we cannot binary-search the lower bound on `end_time_ms()`.
    let end_idx = notes.partition_point(|n| n.time_ms <= window_end);

    notes[..end_idx]
        .iter()
        .filter(|n| n.end_time_ms() >= window_start)
        .collect()
}

/// Render descriptor for a tap note on the highway.
#[derive(Debug, Clone, PartialEq)]
pub struct TapNoteRender {
    pub id: u64,
    pub lane: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color_rgba: (f32, f32, f32, f32),
}

/// Render descriptor for a hold note mesh on the highway.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldNoteRender {
    pub id: u64,
    pub lane: u32,
    pub x: f32,
    pub head_y: f32,
    pub tail_y: f32,
    pub width: f32,
    pub is_held: bool,
    pub hold_progress: f32,
    pub color_rgba: (f32, f32, f32, f32),
}

/// Render descriptor for a lane receptor line target.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceptorRender {
    pub lane: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub is_pressed: bool,
    pub key_label: String,
}

/// Render descriptor for an illuminated lane beam.
#[derive(Debug, Clone, PartialEq)]
pub struct LaserBeamRender {
    pub lane: u32,
    pub x: f32,
    pub width: f32,
    pub top_y: f32,
    pub bottom_y: f32,
    pub alpha: f32,
}

/// Visual judgment splash animation descriptor.
#[derive(Debug, Clone, PartialEq)]
pub struct JudgmentSplashAnimation {
    pub judgment: Judgment,
    pub offset_ms: f64,
    pub lane: u32,
    pub start_time_ms: f64,
    pub duration_ms: f64,
    pub alpha: f32,
    pub scale: f32,
}

impl JudgmentSplashAnimation {
    pub fn new(judgment: Judgment, offset_ms: f64, lane: u32, current_time_ms: f64) -> Self {
        Self {
            judgment,
            offset_ms,
            lane,
            start_time_ms: current_time_ms,
            duration_ms: 300.0,
            alpha: 1.0,
            scale: 1.2,
        }
    }

    pub fn update(&mut self, current_time_ms: f64) -> bool {
        let elapsed = current_time_ms - self.start_time_ms;
        if elapsed >= self.duration_ms || elapsed < 0.0 {
            self.alpha = 0.0;
            false
        } else {
            let progress = (elapsed / self.duration_ms) as f32;
            self.alpha = (1.0 - progress).max(0.0);
            self.scale = 1.0 + (0.2 * (1.0 - progress));
            true
        }
    }
}

/// Canvas highway layout configuration and rendering geometry.
#[derive(Debug, Clone)]
pub struct HighwayLayout {
    pub lane_count: usize,
    pub lane_width_px: f32,
    pub receptor_y_px: f32,
    pub highway_height_px: f32,
    pub scroll_speed: f32,
    pub hi_speed: f32,
    pub key_bindings: Vec<String>,
    /// Scale factor at the top of the highway (vanishing point).
    /// 1.0 = no perspective, 0.35 = top is 35% of the bottom width.
    pub vanishing_scale: f32,
}

impl HighwayLayout {
    pub fn new_4k(receptor_y: f32, height: f32, hi_speed: f32) -> Self {
        Self {
            lane_count: 4,
            lane_width_px: 80.0,
            receptor_y_px: receptor_y,
            highway_height_px: height,
            scroll_speed: 1.0,
            hi_speed,
            key_bindings: vec!["D".into(), "F".into(), "J".into(), "K".into()],
            vanishing_scale: 0.35,
        }
    }

    pub fn new_7k(receptor_y: f32, height: f32, hi_speed: f32) -> Self {
        Self {
            lane_count: 7,
            lane_width_px: 60.0,
            receptor_y_px: receptor_y,
            highway_height_px: height,
            scroll_speed: 1.0,
            hi_speed,
            key_bindings: vec!["S".into(), "D".into(), "F".into(), "Space".into(), "J".into(), "K".into(), "L".into()],
            vanishing_scale: 0.35,
        }
    }

    pub fn effective_scroll_speed(&self) -> f32 {
        self.scroll_speed * self.hi_speed
    }

    /// Returns the perspective scale factor at a given Y coordinate.
    /// At receptor_y (bottom) scale = 1.0; at y = 0 (top) scale = vanishing_scale.
    #[inline]
    pub fn perspective_scale_at_y(&self, y: f32) -> f32 {
        let t = (y / self.receptor_y_px).clamp(0.0, 1.0);
        self.vanishing_scale + (1.0 - self.vanishing_scale) * t
    }

    /// Returns the lane width in pixels at the given Y coordinate.
    #[inline]
    pub fn lane_width_at_y(&self, y: f32) -> f32 {
        self.lane_width_px * self.perspective_scale_at_y(y)
    }

    /// Returns the X coordinate of the left edge of a lane at a given Y coordinate,
    /// keeping the highway centered around center_x.
    #[inline]
    pub fn lane_x_at_y(&self, lane: u32, y: f32, center_x: f32) -> f32 {
        let w = self.lane_width_at_y(y);
        let total = w * self.lane_count as f32;
        let origin = center_x - total / 2.0;
        origin + lane as f32 * w
    }

    /// Returns the X coordinate of the highway origin (leftmost lane edge) at a given Y.
    #[inline]
    pub fn highway_origin_at_y(&self, y: f32, center_x: f32) -> f32 {
        let total = self.lane_width_at_y(y) * self.lane_count as f32;
        center_x - total / 2.0
    }

    pub fn lane_x(&self, lane: u32, origin_x: f32) -> f32 {
        origin_x + (lane as f32 * self.lane_width_px)
    }

    pub fn total_width(&self) -> f32 {
        self.lane_width_px * self.lane_count as f32
    }

    /// Color coding by lane for 4K / 7K modes.
    pub fn lane_color(&self, lane: u32) -> (f32, f32, f32, f32) {
        if self.lane_count == 4 {
            match lane {
                0 | 3 => (0.0, 0.941, 1.0, 1.0), // Cyan outer lanes
                1 | 2 => (1.0, 0.231, 0.588, 1.0), // Magenta inner lanes
                _ => (1.0, 1.0, 1.0, 1.0),
            }
        } else {
            match lane {
                0 | 6 => (1.0, 1.0, 1.0, 1.0), // White edge lanes
                1 | 5 => (0.0, 0.941, 1.0, 1.0), // Cyan lanes
                2 | 4 => (1.0, 0.231, 0.588, 1.0), // Magenta lanes
                3 => (1.0, 0.843, 0.0, 1.0), // Center Gold / Yellow lane
                _ => (1.0, 1.0, 1.0, 1.0),
            }
        }
    }

    /// Prepares tap note render list for active frame snapshot.
    pub fn prepare_tap_note(&self, note: &Note, current_time_ms: f64, origin_x: f32) -> TapNoteRender {
        let speed = self.effective_scroll_speed();
        let y = calculate_note_y(note.time_ms, current_time_ms, self.receptor_y_px, speed);
        let x = self.lane_x(note.lane, origin_x);
        TapNoteRender {
            id: note.id,
            lane: note.lane,
            x,
            y,
            width: self.lane_width_px,
            height: 16.0,
            color_rgba: self.lane_color(note.lane),
        }
    }

    /// Prepares hold note render list for active frame snapshot.
    pub fn prepare_hold_note(
        &self,
        note: &Note,
        current_time_ms: f64,
        origin_x: f32,
        is_held: bool,
        hold_progress: f32,
    ) -> HoldNoteRender {
        let speed = self.effective_scroll_speed();
        let head_y = if is_held && current_time_ms >= note.time_ms {
            self.receptor_y_px // Clamped to receptor during active hold
        } else {
            calculate_note_y(note.time_ms, current_time_ms, self.receptor_y_px, speed)
        };
        let duration_ms = match note.note_type {
            NoteType::Hold { duration_ms } => duration_ms,
            NoteType::Tap => 0.0,
        };
        let tail_y = calculate_note_y(note.time_ms + duration_ms, current_time_ms, self.receptor_y_px, speed);
        let x = self.lane_x(note.lane, origin_x);

        HoldNoteRender {
            id: note.id,
            lane: note.lane,
            x,
            head_y,
            tail_y,
            width: self.lane_width_px,
            is_held,
            hold_progress,
            color_rgba: self.lane_color(note.lane),
        }
    }
}
