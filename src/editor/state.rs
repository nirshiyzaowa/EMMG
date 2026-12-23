//! Editor state management, cursor tracking, selection, and command execution.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use crate::core::chart::Chart;
use crate::core::timing::TimingMap;
use crate::editor::command::{EditorCommand, UndoStack};
use crate::editor::grid::GridDivision;
use crate::editor::test_play::TestPlayBridge;
use crate::editor::waveform::WaveformTrack;
use crate::engine::state::VerticalLaneState;

/// Timeline Chart Editor state machine.
pub struct EditorState {
    pub chart: Chart,
    pub cursor_time_ms: f64,
    pub selected_note_ids: HashSet<u64>,
    pub zoom_level: f32,
    pub active_division: GridDivision,
    pub undo_stack: UndoStack,
    pub waveform_track: WaveformTrack,
    pub is_playing: bool,
    pub playback_rate: f32,
    pub is_dirty: bool,
    pub source_path: Option<PathBuf>,
    pub audio_path: Option<PathBuf>,
}

/// Type alias for compatibility with test model conventions.
pub type EditorModel = EditorState;

impl EditorState {
    /// Creates a new editor state initialized with the given chart.
    pub fn new(chart: Chart) -> Self {
        Self {
            chart,
            cursor_time_ms: 0.0,
            selected_note_ids: HashSet::new(),
            zoom_level: 1.0,
            active_division: GridDivision::Sixteenth,
            undo_stack: UndoStack::new(),
            waveform_track: WaveformTrack::new(),
            is_playing: false,
            playback_rate: 1.0,
            is_dirty: false,
            source_path: None,
            audio_path: None,
        }
    }

    /// Attaches precomputed waveform track to the editor.
    pub fn with_waveform(mut self, waveform_track: WaveformTrack) -> Self {
        self.waveform_track = waveform_track;
        self
    }

    /// Executes an editor command and pushes it to the undo history.
    pub fn execute_command(&mut self, cmd: Box<dyn EditorCommand>) {
        self.undo_stack.execute(&mut self.chart, cmd);
        self.is_dirty = true;
    }

    /// Undoes the last editor command.
    pub fn undo(&mut self) -> bool {
        let undone = self.undo_stack.undo(&mut self.chart);
        if undone {
            self.is_dirty = true;
        }
        undone
    }

    /// Redoes the last undone editor command.
    pub fn redo(&mut self) -> bool {
        let redone = self.undo_stack.redo(&mut self.chart);
        if redone {
            self.is_dirty = true;
        }
        redone
    }

    /// Clears the dirty flag after saving the chart.
    pub fn mark_saved(&mut self) {
        self.is_dirty = false;
    }

    /// Checks whether a note at `(lane, start_ms, duration_ms)` can be placed without
    /// violating `Chart::validate()` lane bounds, finiteness/non-negativity, or per-lane overlap rules.
    pub fn can_place_note(
        &self,
        lane: u32,
        start_ms: f64,
        duration_ms: f64,
        ignore_note_id: Option<u64>,
    ) -> bool {
        let max_lane = match self.chart.metadata.mode.to_uppercase().as_str() {
            "4K" => 3,
            "7K" => 6,
            _ => return false,
        };
        if lane > max_lane {
            return false;
        }
        if !start_ms.is_finite() || start_ms < 0.0 {
            return false;
        }
        if !duration_ms.is_finite() || duration_ms < 0.0 {
            return false;
        }

        let end_ms = start_ms + duration_ms;
        if !end_ms.is_finite() {
            return false;
        }

        for note in &self.chart.notes {
            if note.lane != lane || Some(note.id) == ignore_note_id {
                continue;
            }
            let overlaps = if start_ms <= note.time_ms {
                if duration_ms > 0.0 {
                    note.time_ms < end_ms
                } else {
                    note.time_ms == start_ms
                }
            } else if note.is_hold() && note.duration_ms() > 0.0 {
                start_ms < note.end_time_ms()
            } else {
                false
            };

            if overlaps {
                return false;
            }
        }

        true
    }

    /// Returns the active BPM at `time_ms` based on the chart's timing points.
    pub fn active_bpm_at(&self, time_ms: f64) -> f64 {
        if self.chart.timing_points.is_empty() {
            return if self.chart.metadata.bpm.is_finite() && self.chart.metadata.bpm > 0.0 {
                self.chart.metadata.bpm
            } else {
                120.0
            };
        }
        let idx = self
            .chart
            .timing_points
            .partition_point(|tp| tp.time_ms <= time_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };
        self.chart.timing_points[seg_idx].bpm
    }

    /// Returns the active `(numerator, denominator)` time signature at `time_ms`.
    pub fn active_time_signature_at(&self, time_ms: f64) -> (u32, u32) {
        if self.chart.timing_points.is_empty() {
            return (4, 4);
        }
        let idx = self
            .chart
            .timing_points
            .partition_point(|tp| tp.time_ms <= time_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };
        self.chart.timing_points[seg_idx].time_signature
    }

    /// Quantizes a timestamp using the active grid division and chart timing points.
    pub fn quantize_time(&self, time_ms: f64) -> f64 {
        let timing_map = TimingMap::new(&self.chart.timing_points);
        self.active_division.quantize(time_ms, &timing_map)
    }

    /// Launches in-memory test play from cursor or start without disk I/O.
    pub fn start_test_play(&self, from_cursor: bool) -> (VerticalLaneState, f64) {
        let cursor_pos = if from_cursor { self.cursor_time_ms } else { 0.0 };
        let bridge = TestPlayBridge::launch_from_cursor(cursor_pos);
        bridge.create_simulation(&self.chart)
    }

    /// Saves the current chart state to a JSON file on disk.
    pub fn save_to_file(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(&self.chart)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, json)
    }

    /// Loads a chart from a JSON file and initializes a new EditorState.
    /// If the file belongs to a `package.toml` package, song and chart metadata
    /// (plus the resolved audio path) are automatically populated from the package catalog.
    pub fn load_from_file(path: &Path) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(resolved) = crate::core::package::resolve_chart_from_path(path) {
            let mut state = Self::new(resolved.chart);
            state.source_path = Some(path.to_path_buf());
            state.audio_path = Some(resolved.audio_path);
            return Ok(state);
        }

        let content = std::fs::read_to_string(path)?;
        let chart: Chart = serde_json::from_str(&content)?;
        chart.validate()?;
        let mut state = Self::new(chart);
        state.source_path = Some(path.to_path_buf());
        Ok(state)
    }

    /// Clears selected note set.
    pub fn clear_selection(&mut self) {
        self.selected_note_ids.clear();
    }

    /// Selects a note by id.
    pub fn select_note(&mut self, note_id: u64) {
        self.selected_note_ids.insert(note_id);
    }

    /// Deselects a note by id.
    pub fn deselect_note(&mut self, note_id: u64) {
        self.selected_note_ids.remove(&note_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chart::{Note, NoteType, SongMetadata};
    use crate::core::timing::TimingPoint;
    use crate::editor::command::AddNoteCommand;

    fn sample_chart(mode: &str) -> Chart {
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "State Test".to_string(),
                artist: "Artist".to_string(),
                charter: "Charter".to_string(),
                source: None,
                bpm: 120.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "jacket.png".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Hard".to_string(),
                difficulty_level: 10,
                mode: mode.to_string(),
            },
            timing_points: vec![
                TimingPoint {
                    time_ms: 0.0,
                    bpm: 120.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.0,
                },
                TimingPoint {
                    time_ms: 2000.0,
                    bpm: 160.0,
                    time_signature: (3, 4),
                    scroll_speed: 1.0,
                },
                TimingPoint {
                    time_ms: 5000.0,
                    bpm: 90.0,
                    time_signature: (6, 8),
                    scroll_speed: 1.0,
                },
            ],
            notes: vec![
                Note {
                    id: 1,
                    lane: 0,
                    time_ms: 1000.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                },
                Note {
                    id: 2,
                    lane: 1,
                    time_ms: 1000.0,
                    note_type: NoteType::Hold { duration_ms: 500.0 },
                    sound_effect: None,
                },
            ],
        }
    }

    #[test]
    fn test_is_dirty_lifecycle_and_paths() {
        let mut state = EditorState::new(sample_chart("4K"));
        assert!(!state.is_dirty);
        assert!(state.source_path.is_none());
        assert!(state.audio_path.is_none());

        // Empty undo/redo does not dirty state.
        assert!(!state.undo());
        assert!(!state.is_dirty);
        assert!(!state.redo());
        assert!(!state.is_dirty);

        // Execute sets dirty.
        state.execute_command(Box::new(AddNoteCommand::new(Note {
            id: 3,
            lane: 2,
            time_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        })));
        assert!(state.is_dirty);

        // mark_saved clears dirty.
        state.mark_saved();
        assert!(!state.is_dirty);

        // Undo sets dirty again.
        assert!(state.undo());
        assert!(state.is_dirty);
        state.mark_saved();
        assert!(!state.is_dirty);

        // Redo sets dirty again.
        assert!(state.redo());
        assert!(state.is_dirty);
    }

    #[test]
    fn test_can_place_note_bounds_and_overlaps() {
        let state_4k = EditorState::new(sample_chart("4K"));

        // Lane bounds for 4K (0..=3).
        assert!(state_4k.can_place_note(3, 1000.0, 0.0, None));
        assert!(!state_4k.can_place_note(4, 1000.0, 0.0, None));

        // Lane bounds for 7K (0..=6).
        let state_7k = EditorState::new(sample_chart("7K"));
        assert!(state_7k.can_place_note(6, 1000.0, 0.0, None));
        assert!(!state_7k.can_place_note(7, 1000.0, 0.0, None));

        // Finiteness & non-negativity checks.
        assert!(!state_4k.can_place_note(2, -1.0, 0.0, None));
        assert!(!state_4k.can_place_note(2, f64::NAN, 0.0, None));
        assert!(!state_4k.can_place_note(2, 500.0, -10.0, None));
        assert!(!state_4k.can_place_note(2, 500.0, f64::INFINITY, None));

        // Tap-on-tap same lane overlap vs chord on different lane.
        assert!(!state_4k.can_place_note(0, 1000.0, 0.0, None));
        assert!(state_4k.can_place_note(2, 1000.0, 0.0, None));
        // Ignore self allows editing in place.
        assert!(state_4k.can_place_note(0, 1000.0, 0.0, Some(1)));

        // Hold [1000, 1500] in lane 1: overlaps inside, allows touching ends.
        assert!(!state_4k.can_place_note(1, 1000.0, 0.0, None));
        assert!(!state_4k.can_place_note(1, 1250.0, 0.0, None));
        assert!(!state_4k.can_place_note(1, 800.0, 400.0, None));
        assert!(state_4k.can_place_note(1, 500.0, 500.0, None)); // [500, 1000] touches 1000
        assert!(state_4k.can_place_note(1, 1500.0, 0.0, None)); // touches 1500
        assert!(state_4k.can_place_note(1, 1500.0, 200.0, None)); // [1500, 1700] touches 1500

        // Extending hold id=2 (ignoring id=2) works, while overlapping note id=1 in lane 0 is rejected.
        assert!(state_4k.can_place_note(1, 1000.0, 800.0, Some(2)));
        assert!(!state_4k.can_place_note(0, 800.0, 400.0, Some(2)));

        // Tap at 1000.0 in lane 0 blocks a Hold spanning [900, 1100] in lane 0.
        assert!(!state_4k.can_place_note(0, 900.0, 200.0, None));
        assert!(state_4k.can_place_note(0, 800.0, 200.0, None)); // [800, 1000] touches 1000
    }

    #[test]
    fn test_active_bpm_and_time_signature_queries() {
        let state = EditorState::new(sample_chart("4K"));

        // Before / at first timing point.
        assert_eq!(state.active_bpm_at(-100.0), 120.0);
        assert_eq!(state.active_time_signature_at(-100.0), (4, 4));
        assert_eq!(state.active_bpm_at(0.0), 120.0);
        assert_eq!(state.active_time_signature_at(0.0), (4, 4));

        // First segment.
        assert_eq!(state.active_bpm_at(1999.9), 120.0);
        assert_eq!(state.active_time_signature_at(1999.9), (4, 4));

        // Exact second timing point boundary and mid-segment.
        assert_eq!(state.active_bpm_at(2000.0), 160.0);
        assert_eq!(state.active_time_signature_at(2000.0), (3, 4));
        assert_eq!(state.active_bpm_at(3500.0), 160.0);
        assert_eq!(state.active_time_signature_at(3500.0), (3, 4));

        // Third timing point and beyond.
        assert_eq!(state.active_bpm_at(5000.0), 90.0);
        assert_eq!(state.active_time_signature_at(5000.0), (6, 8));
        assert_eq!(state.active_bpm_at(25000.0), 90.0);
        assert_eq!(state.active_time_signature_at(25000.0), (6, 8));

        // Empty timing_points fallback.
        let mut empty_chart = sample_chart("4K");
        empty_chart.timing_points.clear();
        empty_chart.metadata.bpm = 145.0;
        let empty_state = EditorState::new(empty_chart);
        assert_eq!(empty_state.active_bpm_at(1000.0), 145.0);
        assert_eq!(empty_state.active_time_signature_at(1000.0), (4, 4));
    }
}
