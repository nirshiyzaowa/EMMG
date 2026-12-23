//! Note representation and hold note state machine for gameplay simulation.

use crate::core::chart::{Note, NoteType};
use crate::core::judgment::Judgment;

/// State of an individual hold note during gameplay simulation.
#[derive(Debug, Clone, PartialEq)]
pub enum HoldState {
    /// Note has not yet been hit by the player.
    Pending,
    /// Player is currently holding down the key corresponding to this note.
    Holding {
        head_judgment: Judgment,
    },
    /// Player temporarily released the key within the 100ms grace window.
    GracePeriod {
        head_judgment: Judgment,
        release_time_ms: f64,
    },
    /// Hold note was successfully held until completion.
    Completed {
        final_judgment: Judgment,
    },
    /// Hold was dropped / released before completion past the grace period.
    Dropped,
}

/// Simulated note tracking state in the active playfield.
#[derive(Debug, Clone)]
pub struct SimNote {
    pub note: Note,
    pub hold_state: Option<HoldState>,
    pub judged: bool,
}

impl SimNote {
    /// Creates a new SimNote from a chart Note.
    pub fn new(note: Note) -> Self {
        let hold_state = match note.note_type {
            NoteType::Tap => None,
            NoteType::Hold { .. } => Some(HoldState::Pending),
        };
        Self {
            note,
            hold_state,
            judged: false,
        }
    }

    /// Returns whether the note is actively being held.
    pub fn is_held(&self) -> bool {
        matches!(self.hold_state, Some(HoldState::Holding { .. }))
    }

    /// Returns the progress ratio [0.0..1.0] of an active hold note.
    pub fn hold_progress(&self, current_time_ms: f64) -> f32 {
        if let NoteType::Hold { duration_ms } = self.note.note_type {
            if self.is_held() && current_time_ms > self.note.time_ms {
                return ((current_time_ms - self.note.time_ms) / duration_ms).clamp(0.0, 1.0) as f32;
            }
        }
        0.0
    }
}
