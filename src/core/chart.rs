//! Chart JSON schema, metadata, notes, and validation engine.

use std::collections::HashSet;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::core::timing::{TimingMap, TimingPoint};

/// Root chart structure representing a playable song chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    /// Schema version for backward/forward compatibility (e.g. "1.0.0").
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    /// Metadata describing the song, audio, jacket art, and difficulty.
    /// May be omitted in chart JSON files when supplied by `package.toml`.
    #[serde(default)]
    pub metadata: SongMetadata,
    /// Chronologically ordered list of timing points (BPM, meter, scroll speed).
    pub timing_points: Vec<TimingPoint>,
    /// List of rhythm notes in the chart.
    pub notes: Vec<Note>,
}

fn default_schema_version() -> String {
    "1.0.0".to_string()
}

/// Metadata describing song properties, assets, and chart difficulty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SongMetadata {
    /// Song title.
    pub title: String,
    /// Song artist / composer.
    pub artist: String,
    /// Chart creator / charter.
    pub charter: String,
    /// Optional song source or album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Display / base BPM for UI presentation.
    pub bpm: f64,
    /// Relative path to audio file (e.g. "audio.wav", "audio.ogg").
    pub audio_file: String,
    /// Relative path to jacket cover image (e.g. "jacket.png").
    pub jacket_file: String,
    /// Timestamp in ms where preview audio playback begins.
    #[serde(default)]
    pub preview_start_ms: f64,
    /// Duration in ms for preview playback loop.
    #[serde(default = "default_preview_duration")]
    pub preview_duration_ms: f64,
    /// Song audio offset / lead-in adjustment in ms (positive = notes shift earlier).
    #[serde(default)]
    pub song_offset_ms: f64,
    /// Difficulty descriptor name ("Easy", "Normal", "Hard", "Expert", "Master").
    pub difficulty_name: String,
    /// Numerical difficulty level rating (e.g. 1 to 20).
    pub difficulty_level: u32,
    /// Target game mode identifier (e.g. "4K", "7K").
    #[serde(default = "default_mode")]
    pub mode: String,
}

impl Default for SongMetadata {
    fn default() -> Self {
        Self {
            title: String::new(),
            artist: String::new(),
            charter: String::new(),
            source: None,
            bpm: 120.0,
            audio_file: String::new(),
            jacket_file: String::new(),
            preview_start_ms: 0.0,
            preview_duration_ms: default_preview_duration(),
            song_offset_ms: 0.0,
            difficulty_name: "Normal".to_string(),
            difficulty_level: 1,
            mode: default_mode(),
        }
    }
}

fn default_preview_duration() -> f64 {
    10000.0
}

fn default_mode() -> String {
    "4K".to_string()
}

/// Note representation in a chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Unique identifier for the note within the chart.
    pub id: u64,
    /// Target lane index (0-indexed: 0..=3 for 4K, 0..=6 for 7K).
    pub lane: u32,
    /// Target hit timestamp in milliseconds.
    pub time_ms: f64,
    /// Note type payload (Tap or Hold).
    pub note_type: NoteType,
    /// Optional hitsound effect triggered on note hit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_effect: Option<SoundEffect>,
}

impl Note {
    /// Returns the end timestamp of the note in milliseconds.
    /// For a Tap note, this equals `time_ms`.
    /// For a Hold note, this equals `time_ms + duration_ms`.
    pub fn end_time_ms(&self) -> f64 {
        match self.note_type {
            NoteType::Tap => self.time_ms,
            NoteType::Hold { duration_ms } => self.time_ms + duration_ms,
        }
    }

    /// Returns the duration of the note in milliseconds (0.0 for Tap notes).
    pub fn duration_ms(&self) -> f64 {
        match self.note_type {
            NoteType::Tap => 0.0,
            NoteType::Hold { duration_ms } => duration_ms,
        }
    }

    /// Returns true if this note is a Hold note.
    pub fn is_hold(&self) -> bool {
        matches!(self.note_type, NoteType::Hold { .. })
    }
}

/// Distinguishes instant Tap notes from sustained Hold notes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum NoteType {
    /// Instant single-tap note.
    Tap,
    /// Sustained hold note with a designated duration in milliseconds.
    Hold {
        /// Duration of the hold in milliseconds.
        duration_ms: f64,
    },
}

/// Hitsound audio trigger configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundEffect {
    /// Sample sound file path or identifier (e.g. "hit_kick.wav", "clap.ogg").
    pub sample: String,
    /// Hitsound playback volume multiplier (0.0 to 1.0).
    #[serde(default = "default_volume")]
    pub volume: f32,
}

fn default_volume() -> f32 {
    1.0
}

/// Validation errors that can occur when verifying chart data integrity.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ChartValidationError {
    #[error("Chart must contain at least one timing point")]
    EmptyTimingPoints,

    #[error("Invalid BPM {0}: BPM must be finite and strictly positive (> 0.0)")]
    InvalidBpm(f64),

    #[error("Timing points must be sorted chronologically with strictly increasing timestamps: time {time_ms}ms <= previous {prev_time_ms}ms")]
    UnsortedTimingPoints { time_ms: f64, prev_time_ms: f64 },

    #[error("Invalid time signature {0}/{1}: numerator and denominator must be non-zero")]
    InvalidTimeSignature(u32, u32),

    #[error("Invalid lane index {lane} for mode '{mode}' (expected 0..={max_lane})")]
    InvalidLaneIndex {
        lane: u32,
        max_lane: u32,
        mode: String,
    },

    #[error("Invalid hold duration {duration_ms}ms on note ID {note_id}: duration must be finite and non-negative (>= 0.0)")]
    InvalidNoteDuration { duration_ms: f64, note_id: u64 },

    #[error("Invalid note timestamp {time_ms}ms on note ID {note_id}: timestamp must be finite")]
    InvalidNoteTime { time_ms: f64, note_id: u64 },

    #[error("Duplicate note ID {0}")]
    DuplicateNoteId(u64),

    #[error("Overlapping notes in lane {lane}: earlier note ID {earlier_id} [time {earlier_start_ms}ms..{earlier_end_ms}ms] overlaps with later note ID {later_id} [time {later_start_ms}ms]")]
    OverlappingNotes {
        lane: u32,
        earlier_id: u64,
        earlier_start_ms: f64,
        earlier_end_ms: f64,
        later_id: u64,
        later_start_ms: f64,
    },

    #[error("Invalid sound effect volume {volume} on note ID {note_id}: volume must be between 0.0 and 1.0")]
    InvalidSoundVolume { volume: f32, note_id: u64 },

    #[error("Unsupported game mode: '{0}' (expected '4K' or '7K')")]
    UnsupportedMode(String),
}

impl Chart {
    /// Performs comprehensive structural and semantic validation on the chart.
    pub fn validate(&self) -> Result<(), ChartValidationError> {
        // 1. Timing points validation
        if self.timing_points.is_empty() {
            return Err(ChartValidationError::EmptyTimingPoints);
        }

        if !self.metadata.bpm.is_finite() || self.metadata.bpm <= 0.0 {
            return Err(ChartValidationError::InvalidBpm(self.metadata.bpm));
        }

        let mut prev_time: Option<f64> = None;
        for tp in &self.timing_points {
            if !tp.bpm.is_finite() || tp.bpm <= 0.0 {
                return Err(ChartValidationError::InvalidBpm(tp.bpm));
            }
            if tp.time_signature.0 == 0 || tp.time_signature.1 == 0 {
                return Err(ChartValidationError::InvalidTimeSignature(
                    tp.time_signature.0,
                    tp.time_signature.1,
                ));
            }
            if let Some(prev) = prev_time {
                if tp.time_ms <= prev {
                    return Err(ChartValidationError::UnsortedTimingPoints {
                        time_ms: tp.time_ms,
                        prev_time_ms: prev,
                    });
                }
            }
            prev_time = Some(tp.time_ms);
        }

        // 2. Mode and lane bound validation
        let max_lane = match self.metadata.mode.to_uppercase().as_str() {
            "4K" => 3,
            "7K" => 6,
            other => return Err(ChartValidationError::UnsupportedMode(other.to_string())),
        };

        // 3. Note ID uniqueness check & note payload validation
        let mut seen_ids = HashSet::with_capacity(self.notes.len());
        for note in &self.notes {
            if !seen_ids.insert(note.id) {
                return Err(ChartValidationError::DuplicateNoteId(note.id));
            }
            if !note.time_ms.is_finite() {
                return Err(ChartValidationError::InvalidNoteTime {
                    time_ms: note.time_ms,
                    note_id: note.id,
                });
            }
            if note.lane > max_lane {
                return Err(ChartValidationError::InvalidLaneIndex {
                    lane: note.lane,
                    max_lane,
                    mode: self.metadata.mode.clone(),
                });
            }
            if let NoteType::Hold { duration_ms } = note.note_type {
                if !duration_ms.is_finite() || duration_ms < 0.0 {
                    return Err(ChartValidationError::InvalidNoteDuration {
                        duration_ms,
                        note_id: note.id,
                    });
                }
            }
            if let Some(sfx) = &note.sound_effect {
                if !sfx.volume.is_finite() || sfx.volume < 0.0 || sfx.volume > 1.0 {
                    return Err(ChartValidationError::InvalidSoundVolume {
                        volume: sfx.volume,
                        note_id: note.id,
                    });
                }
            }
        }

        // 4. Overlap detection per lane
        let mut notes_by_lane: Vec<Vec<&Note>> = vec![Vec::new(); (max_lane + 1) as usize];
        for note in &self.notes {
            notes_by_lane[note.lane as usize].push(note);
        }

        for (lane_idx, lane_notes) in notes_by_lane.iter_mut().enumerate() {
            lane_notes.sort_by(|a, b| {
                a.time_ms
                    .partial_cmp(&b.time_ms)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

            for i in 0..lane_notes.len() {
                let curr = lane_notes[i];
                let curr_end = curr.end_time_ms();

                for &next in lane_notes.iter().skip(i + 1) {

                    // For Tap notes (duration 0): overlap occurs if next.time_ms == curr.time_ms
                    // For Hold notes (duration > 0): overlap occurs if next.time_ms < curr_end
                    let is_overlap = if curr.is_hold() && curr.duration_ms() > 0.0 {
                        next.time_ms < curr_end
                    } else {
                        next.time_ms == curr.time_ms
                    };

                    if is_overlap {
                        return Err(ChartValidationError::OverlappingNotes {
                            lane: lane_idx as u32,
                            earlier_id: curr.id,
                            earlier_start_ms: curr.time_ms,
                            earlier_end_ms: curr_end,
                            later_id: next.id,
                            later_start_ms: next.time_ms,
                        });
                    }

                    if next.time_ms >= curr_end {
                        break;
                    }
                }
            }
        }

        Ok(())
    }

    /// Constructs an optimized `TimingMap` from the chart's timing points.
    pub fn timing_map(&self) -> TimingMap {
        TimingMap::new(&self.timing_points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_valid_chart_4k() -> Chart {
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "Test Song".to_string(),
                artist: "Test Artist".to_string(),
                charter: "Tester".to_string(),
                source: Some("Test Album".to_string()),
                bpm: 120.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "jacket.png".to_string(),
                preview_start_ms: 10000.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Normal".to_string(),
                difficulty_level: 5,
                mode: "4K".to_string(),
            },
            timing_points: vec![
                TimingPoint {
                    time_ms: 0.0,
                    bpm: 120.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.0,
                },
                TimingPoint {
                    time_ms: 10000.0,
                    bpm: 180.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.2,
                },
            ],
            notes: vec![
                Note {
                    id: 1,
                    lane: 0,
                    time_ms: 1000.0,
                    note_type: NoteType::Tap,
                    sound_effect: Some(SoundEffect {
                        sample: "kick.wav".to_string(),
                        volume: 1.0,
                    }),
                },
                Note {
                    id: 2,
                    lane: 1,
                    time_ms: 1500.0,
                    note_type: NoteType::Hold {
                        duration_ms: 500.0,
                    },
                    sound_effect: None,
                },
            ],
        }
    }

    #[test]
    fn test_chart_serde_roundtrip() {
        let chart = sample_valid_chart_4k();
        let json_str = serde_json::to_string_pretty(&chart).expect("Serialization failed");
        let deserialized: Chart = serde_json::from_str(&json_str).expect("Deserialization failed");
        assert_eq!(chart, deserialized);
        assert!(deserialized.validate().is_ok());
    }

    #[test]
    fn test_validation_empty_timing_points() {
        let mut chart = sample_valid_chart_4k();
        chart.timing_points.clear();
        assert_eq!(
            chart.validate(),
            Err(ChartValidationError::EmptyTimingPoints)
        );
    }

    #[test]
    fn test_validation_invalid_bpm() {
        let mut chart = sample_valid_chart_4k();
        chart.timing_points[0].bpm = -120.0;
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidBpm(_))
        ));

        let mut chart2 = sample_valid_chart_4k();
        chart2.metadata.bpm = 0.0;
        assert!(matches!(
            chart2.validate(),
            Err(ChartValidationError::InvalidBpm(_))
        ));
    }

    #[test]
    fn test_validation_unsorted_timing_points() {
        let mut chart = sample_valid_chart_4k();
        chart.timing_points[1].time_ms = -50.0;
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::UnsortedTimingPoints { .. })
        ));
    }

    #[test]
    fn test_validation_invalid_time_signature() {
        let mut chart = sample_valid_chart_4k();
        chart.timing_points[0].time_signature = (0, 4);
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidTimeSignature(0, 4))
        ));
    }

    #[test]
    fn test_validation_lane_out_of_bounds() {
        let mut chart = sample_valid_chart_4k();
        chart.notes[0].lane = 4; // Max lane for 4K is 3
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidLaneIndex { .. })
        ));
    }

    #[test]
    fn test_validation_negative_hold_duration() {
        let mut chart = sample_valid_chart_4k();
        chart.notes[1].note_type = NoteType::Hold {
            duration_ms: -100.0,
        };
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidNoteDuration { .. })
        ));
    }

    #[test]
    fn test_validation_overlapping_notes_in_same_lane() {
        let mut chart = sample_valid_chart_4k();
        // Lane 1 has Hold from 1500 to 2000
        // Add note in Lane 1 at 1700
        chart.notes.push(Note {
            id: 3,
            lane: 1,
            time_ms: 1700.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::OverlappingNotes { .. })
        ));
    }

    #[test]
    fn test_validation_tap_tap_same_lane_overlap() {
        let mut chart = sample_valid_chart_4k();
        chart.notes.push(Note {
            id: 3,
            lane: 0,
            time_ms: 1000.0, // Same timestamp as Note 1 in lane 0
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::OverlappingNotes { .. })
        ));
    }

    #[test]
    fn test_validation_chord_in_different_lanes_is_valid() {
        let mut chart = sample_valid_chart_4k();
        chart.notes.push(Note {
            id: 3,
            lane: 2,         // Different lane
            time_ms: 1000.0, // Same timestamp as Note 1 (Lane 0)
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_validation_duplicate_note_id() {
        let mut chart = sample_valid_chart_4k();
        chart.notes[1].id = 1; // Duplicate ID with note 0
        assert_eq!(
            chart.validate(),
            Err(ChartValidationError::DuplicateNoteId(1))
        );
    }

    #[test]
    fn test_validation_invalid_sound_volume() {
        let mut chart = sample_valid_chart_4k();
        chart.notes[0].sound_effect = Some(SoundEffect {
            sample: "kick.wav".to_string(),
            volume: 1.5,
        });
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidSoundVolume { .. })
        ));
    }

    #[test]
    fn test_validation_unsupported_mode() {
        let mut chart = sample_valid_chart_4k();
        chart.metadata.mode = "9K".to_string();
        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::UnsupportedMode(_))
        ));
    }

    #[test]
    fn test_note_helpers() {
        let tap = Note {
            id: 1,
            lane: 0,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        };
        assert_eq!(tap.end_time_ms(), 1000.0);
        assert_eq!(tap.duration_ms(), 0.0);
        assert!(!tap.is_hold());

        let hold = Note {
            id: 2,
            lane: 1,
            time_ms: 1000.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        };
        assert_eq!(hold.end_time_ms(), 1500.0);
        assert_eq!(hold.duration_ms(), 500.0);
        assert!(hold.is_hold());
    }

    #[test]
    fn test_7k_chart_validation() {
        let chart = Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "7K Track".to_string(),
                artist: "Artist".to_string(),
                charter: "Charter".to_string(),
                source: None,
                bpm: 150.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "jacket.png".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Expert".to_string(),
                difficulty_level: 15,
                mode: "7K".to_string(),
            },
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 150.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: vec![
                Note {
                    id: 1,
                    lane: 0,
                    time_ms: 500.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                },
                Note {
                    id: 2,
                    lane: 6, // Lane 6 is valid in 7K
                    time_ms: 1000.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                },
            ],
        };
        assert!(chart.validate().is_ok());
    }
}
