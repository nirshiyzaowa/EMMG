//! Command pattern undo/redo engine for reversible chart mutations.

use std::fmt::Debug;
use crate::core::chart::{Chart, Note, NoteType, SongMetadata, SoundEffect};
use crate::core::timing::TimingPoint;

/// Trait for reversible chart editing operations.
pub trait EditorCommand: Debug + Send {
    /// Executes the mutation on the chart.
    fn execute(&mut self, chart: &mut Chart);
    /// Inverts the mutation, restoring previous chart state.
    fn undo(&mut self, chart: &mut Chart);
}

/// Command: Add a note.
#[derive(Debug, Clone)]
pub struct AddNoteCommand {
    pub note: Note,
}

impl AddNoteCommand {
    pub fn new(note: Note) -> Self {
        Self { note }
    }
}

impl EditorCommand for AddNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        chart.notes.push(self.note.clone());
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap_or(std::cmp::Ordering::Equal));
    }

    fn undo(&mut self, chart: &mut Chart) {
        chart.notes.retain(|n| n.id != self.note.id);
    }
}

/// Command: Delete a note.
#[derive(Debug, Clone)]
pub struct DeleteNoteCommand {
    pub note_id: u64,
    pub deleted_note: Option<Note>,
}

impl DeleteNoteCommand {
    pub fn new(note_id: u64) -> Self {
        Self {
            note_id,
            deleted_note: None,
        }
    }
}

impl EditorCommand for DeleteNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(pos) = chart.notes.iter().position(|n| n.id == self.note_id) {
            self.deleted_note = Some(chart.notes.remove(pos));
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = &self.deleted_note {
            chart.notes.push(note.clone());
            chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap_or(std::cmp::Ordering::Equal));
        }
    }
}

/// Command: Move a note in time and/or lane.
#[derive(Debug, Clone)]
pub struct MoveNoteCommand {
    pub note_id: u64,
    pub old_lane: u32,
    pub new_lane: u32,
    pub old_time_ms: f64,
    pub new_time_ms: f64,
}

impl MoveNoteCommand {
    pub fn new(note_id: u64, old_lane: u32, new_lane: u32, old_time_ms: f64, new_time_ms: f64) -> Self {
        Self {
            note_id,
            old_lane,
            new_lane,
            old_time_ms,
            new_time_ms,
        }
    }
}

impl EditorCommand for MoveNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.lane = self.new_lane;
            n.time_ms = self.new_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap_or(std::cmp::Ordering::Equal));
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.lane = self.old_lane;
            n.time_ms = self.old_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap_or(std::cmp::Ordering::Equal));
    }
}

/// Command: Resize a hold note's duration.
#[derive(Debug, Clone)]
pub struct ResizeHoldCommand {
    pub note_id: u64,
    pub old_duration_ms: f64,
    pub new_duration_ms: f64,
}

impl ResizeHoldCommand {
    pub fn new(note_id: u64, old_duration_ms: f64, new_duration_ms: f64) -> Self {
        Self {
            note_id,
            old_duration_ms,
            new_duration_ms,
        }
    }
}

impl EditorCommand for ResizeHoldCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.note_type = NoteType::Hold {
                duration_ms: self.new_duration_ms,
            };
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.note_type = NoteType::Hold {
                duration_ms: self.old_duration_ms,
            };
        }
    }
}

/// Command: Add a timing point (BPM change or meter change).
#[derive(Debug, Clone)]
pub struct AddTimingPointCommand {
    pub timing_point: TimingPoint,
}

impl AddTimingPointCommand {
    pub fn new(timing_point: TimingPoint) -> Self {
        Self { timing_point }
    }
}

impl EditorCommand for AddTimingPointCommand {
    fn execute(&mut self, chart: &mut Chart) {
        chart.timing_points.push(self.timing_point.clone());
        chart.timing_points.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap_or(std::cmp::Ordering::Equal));
    }

    fn undo(&mut self, chart: &mut Chart) {
        chart.timing_points.retain(|tp| (tp.time_ms - self.timing_point.time_ms).abs() > 1e-4);
    }
}

/// Command: Execute multiple editor commands atomically as a single undoable step.
#[derive(Debug)]
pub struct BatchCommand {
    pub label: String,
    pub commands: Vec<Box<dyn EditorCommand>>,
}

impl BatchCommand {
    /// Creates a new batch command with a human-readable label and ordered sub-commands.
    pub fn new(label: impl Into<String>, commands: Vec<Box<dyn EditorCommand>>) -> Self {
        Self {
            label: label.into(),
            commands,
        }
    }
}

impl EditorCommand for BatchCommand {
    fn execute(&mut self, chart: &mut Chart) {
        for cmd in &mut self.commands {
            cmd.execute(chart);
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        for cmd in self.commands.iter_mut().rev() {
            cmd.undo(chart);
        }
    }
}

fn mode_lane_count(mode: &str) -> Option<u32> {
    match mode.to_uppercase().as_str() {
        "4K" => Some(4),
        "7K" => Some(7),
        _ => None,
    }
}

/// Command: Update chart metadata with lane-count guard when switching to fewer lanes.
#[derive(Debug, Clone)]
pub struct UpdateChartMetadataCommand {
    pub old_metadata: SongMetadata,
    pub new_metadata: SongMetadata,
    pub old_notes: Option<Vec<Note>>,
}

impl UpdateChartMetadataCommand {
    /// Creates a new metadata update command.
    pub fn new(old_metadata: SongMetadata, new_metadata: SongMetadata) -> Self {
        Self {
            old_metadata,
            new_metadata,
            old_notes: None,
        }
    }
}

impl EditorCommand for UpdateChartMetadataCommand {
    fn execute(&mut self, chart: &mut Chart) {
        let Some(new_lanes) = mode_lane_count(&self.new_metadata.mode) else {
            return;
        };
        if let Some(old_lanes) = mode_lane_count(&chart.metadata.mode) {
            if new_lanes < old_lanes && chart.notes.iter().any(|n| n.lane >= new_lanes) {
                // Reject/no-op when switching to a lower lane count would orphan existing notes.
                return;
            }
        }
        chart.metadata = self.new_metadata.clone();
    }

    fn undo(&mut self, chart: &mut Chart) {
        if chart.metadata == self.new_metadata {
            chart.metadata = self.old_metadata.clone();
            if let Some(ref notes) = self.old_notes {
                chart.notes = notes.clone();
            }
        }
    }
}

/// Command: Update an existing timing point by index and re-sort chronologically.
#[derive(Debug, Clone)]
pub struct UpdateTimingPointCommand {
    pub index: usize,
    pub new_timing_point: TimingPoint,
    pub old_timing_points: Option<Vec<TimingPoint>>,
}

impl UpdateTimingPointCommand {
    /// Creates a new timing point update command for the given index.
    pub fn new(index: usize, new_timing_point: TimingPoint) -> Self {
        Self {
            index,
            new_timing_point,
            old_timing_points: None,
        }
    }
}

impl EditorCommand for UpdateTimingPointCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if self.index >= chart.timing_points.len() {
            return;
        }
        let tp = &self.new_timing_point;
        if !tp.bpm.is_finite()
            || tp.bpm <= 0.0
            || tp.time_signature.0 == 0
            || tp.time_signature.1 == 0
            || !tp.time_ms.is_finite()
        {
            return;
        }
        let has_collision = chart
            .timing_points
            .iter()
            .enumerate()
            .any(|(i, other)| i != self.index && (other.time_ms - tp.time_ms).abs() < 1.0);
        if has_collision {
            return;
        }

        self.old_timing_points = Some(chart.timing_points.clone());
        chart.timing_points[self.index] = tp.clone();
        chart.timing_points.sort_by(|a, b| {
            a.time_ms
                .partial_cmp(&b.time_ms)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(old_tps) = self.old_timing_points.take() {
            chart.timing_points = old_tps;
        }
    }
}

/// Command: Delete a timing point by index while preserving at least one timing point.
#[derive(Debug, Clone)]
pub struct DeleteTimingPointCommand {
    pub index: usize,
    pub old_timing_points: Option<Vec<TimingPoint>>,
}

impl DeleteTimingPointCommand {
    /// Creates a new timing point deletion command for the given index.
    pub fn new(index: usize) -> Self {
        Self {
            index,
            old_timing_points: None,
        }
    }
}

impl EditorCommand for DeleteTimingPointCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if chart.timing_points.len() <= 1 || self.index >= chart.timing_points.len() {
            return;
        }
        self.old_timing_points = Some(chart.timing_points.clone());
        chart.timing_points.remove(self.index);
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(old_tps) = self.old_timing_points.take() {
            chart.timing_points = old_tps;
        }
    }
}

/// Command: Update or toggle the hitsound effect on a note.
#[derive(Debug, Clone)]
pub struct UpdateNoteSoundCommand {
    pub note_id: u64,
    pub old_sound: Option<SoundEffect>,
    pub new_sound: Option<SoundEffect>,
}

impl UpdateNoteSoundCommand {
    /// Creates a new note hitsound update command.
    pub fn new(
        note_id: u64,
        old_sound: Option<SoundEffect>,
        new_sound: Option<SoundEffect>,
    ) -> Self {
        Self {
            note_id,
            old_sound,
            new_sound,
        }
    }
}

impl EditorCommand for UpdateNoteSoundCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            note.sound_effect = self.new_sound.clone();
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            note.sound_effect = self.old_sound.clone();
        }
    }
}

/// Command history stack supporting unlimited undo and redo operations.
#[derive(Default)]
pub struct UndoStack {
    undo_stack: Vec<Box<dyn EditorCommand>>,
    redo_stack: Vec<Box<dyn EditorCommand>>,
}

impl UndoStack {
    /// Creates a new empty UndoStack.
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Executes a command on the chart and records it to the undo stack, clearing redo.
    pub fn execute(&mut self, chart: &mut Chart, mut cmd: Box<dyn EditorCommand>) {
        cmd.execute(chart);
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
    }

    /// Undoes the top command on the stack.
    pub fn undo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut cmd) = self.undo_stack.pop() {
            cmd.undo(chart);
            self.redo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    /// Redoes the top previously undone command.
    pub fn redo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut cmd) = self.redo_stack.pop() {
            cmd.execute(chart);
            self.undo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    /// Returns whether undo is currently available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns whether redo is currently available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the number of commands in the undo history.
    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }

    /// Returns the number of commands in the redo history.
    pub fn redo_count(&self) -> usize {
        self.redo_stack.len()
    }

    /// Clears both undo and redo stacks.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_chart(mode: &str) -> Chart {
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "Test Song".to_string(),
                artist: "Artist".to_string(),
                charter: "Charter".to_string(),
                source: None,
                bpm: 120.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "jacket.png".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Normal".to_string(),
                difficulty_level: 5,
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
                    time_ms: 4000.0,
                    bpm: 150.0,
                    time_signature: (3, 4),
                    scroll_speed: 1.2,
                },
            ],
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
                    lane: 1,
                    time_ms: 1000.0,
                    note_type: NoteType::Hold { duration_ms: 500.0 },
                    sound_effect: Some(SoundEffect {
                        sample: "tap.wav".to_string(),
                        volume: 0.8,
                    }),
                },
            ],
        }
    }

    #[test]
    fn test_batch_command_order_and_undo_redo() {
        let mut chart = sample_chart("4K");
        let original = chart.clone();
        let mut stack = UndoStack::new();

        // Execute delete then add on the same note id=1 in forward order, so undo reverses it cleanly.
        let batch = BatchCommand::new(
            "Batch Edit",
            vec![
                Box::new(DeleteNoteCommand::new(1)),
                Box::new(AddNoteCommand::new(Note {
                    id: 3,
                    lane: 2,
                    time_ms: 750.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                })),
                Box::new(MoveNoteCommand::new(3, 2, 3, 750.0, 900.0)),
            ],
        );

        stack.execute(&mut chart, Box::new(batch));
        assert_eq!(chart.notes.len(), 2);
        assert!(chart.notes.iter().all(|n| n.id != 1));
        let moved = chart.notes.iter().find(|n| n.id == 3).unwrap();
        assert_eq!(moved.lane, 3);
        assert_eq!(moved.time_ms, 900.0);

        assert!(stack.undo(&mut chart));
        assert_eq!(chart, original);

        assert!(stack.redo(&mut chart));
        assert!(chart.notes.iter().all(|n| n.id != 1));
        let redone = chart.notes.iter().find(|n| n.id == 3).unwrap();
        assert_eq!(redone.lane, 3);
        assert_eq!(redone.time_ms, 900.0);
    }

    #[test]
    fn test_update_chart_metadata_and_7k_to_4k_guard() {
        let mut chart = sample_chart("7K");
        chart.notes.push(Note {
            id: 10,
            lane: 5,
            time_ms: 2000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        let original = chart.clone();
        let mut stack = UndoStack::new();

        let mut invalid_4k_meta = chart.metadata.clone();
        invalid_4k_meta.mode = "4K".to_string();
        invalid_4k_meta.title = "Should Not Apply".to_string();

        // Guard should reject/no-op 7K -> 4K when lane >= 4 exists.
        let old_meta = chart.metadata.clone();
        stack.execute(
            &mut chart,
            Box::new(UpdateChartMetadataCommand::new(old_meta, invalid_4k_meta)),
        );
        assert_eq!(chart, original);

        // Undo of a rejected command must also be a safe no-op.
        assert!(stack.undo(&mut chart));
        assert_eq!(chart, original);

        // Remove lane 5 note, then 7K -> 4K succeeds and undoes cleanly.
        chart.notes.retain(|n| n.lane < 4);
        let mut valid_4k_meta = chart.metadata.clone();
        valid_4k_meta.mode = "4K".to_string();
        valid_4k_meta.title = "Converted 4K".to_string();
        let pre_convert = chart.clone();

        let old_meta = chart.metadata.clone();
        stack.execute(
            &mut chart,
            Box::new(UpdateChartMetadataCommand::new(
                old_meta,
                valid_4k_meta.clone(),
            )),
        );
        assert_eq!(chart.metadata, valid_4k_meta);
        assert!(chart.validate().is_ok());

        assert!(stack.undo(&mut chart));
        assert_eq!(chart, pre_convert);
        assert!(stack.redo(&mut chart));
        assert_eq!(chart.metadata, valid_4k_meta);
    }

    #[test]
    fn test_update_chart_metadata_restores_old_notes_snapshot() {
        let mut chart = sample_chart("7K");
        let original_notes = chart.notes.clone();
        let original_meta = chart.metadata.clone();
        let mut new_meta = original_meta.clone();
        new_meta.title = "Snapshot Test".to_string();

        let mut cmd = UpdateChartMetadataCommand {
            old_metadata: original_meta.clone(),
            new_metadata: new_meta.clone(),
            old_notes: Some(original_notes.clone()),
        };

        cmd.execute(&mut chart);
        assert_eq!(chart.metadata, new_meta);
        chart.notes.clear();
        cmd.undo(&mut chart);
        assert_eq!(chart.metadata, original_meta);
        assert_eq!(chart.notes, original_notes);
    }

    #[test]
    fn test_update_timing_point_validation_collision_and_resort_undo() {
        let mut chart = sample_chart("4K");
        chart.timing_points.push(TimingPoint {
            time_ms: 8000.0,
            bpm: 180.0,
            time_signature: (4, 4),
            scroll_speed: 1.5,
        });
        let original_tps = chart.timing_points.clone();
        let mut stack = UndoStack::new();

        // Invalid BPM (<= 0 or NaN) -> no-op.
        stack.execute(
            &mut chart,
            Box::new(UpdateTimingPointCommand::new(
                1,
                TimingPoint {
                    time_ms: 4000.0,
                    bpm: 0.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.0,
                },
            )),
        );
        assert_eq!(chart.timing_points, original_tps);
        assert!(stack.undo(&mut chart));
        assert_eq!(chart.timing_points, original_tps);

        // Invalid time signature -> no-op.
        stack.execute(
            &mut chart,
            Box::new(UpdateTimingPointCommand::new(
                1,
                TimingPoint {
                    time_ms: 4000.0,
                    bpm: 140.0,
                    time_signature: (0, 4),
                    scroll_speed: 1.0,
                },
            )),
        );
        assert_eq!(chart.timing_points, original_tps);

        // Non-finite timestamp -> no-op.
        stack.execute(
            &mut chart,
            Box::new(UpdateTimingPointCommand::new(
                1,
                TimingPoint {
                    time_ms: f64::NAN,
                    bpm: 140.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.0,
                },
            )),
        );
        assert_eq!(chart.timing_points, original_tps);

        // Collision within < 1.0 ms of another timing point (index 2 at 8000.0ms) -> no-op.
        stack.execute(
            &mut chart,
            Box::new(UpdateTimingPointCommand::new(
                1,
                TimingPoint {
                    time_ms: 8000.5,
                    bpm: 160.0,
                    time_signature: (4, 4),
                    scroll_speed: 1.0,
                },
            )),
        );
        assert_eq!(chart.timing_points, original_tps);

        // Valid update that re-orders timing points (move index 1 from 4000ms to 9500ms).
        let updated_tp = TimingPoint {
            time_ms: 9500.0,
            bpm: 200.0,
            time_signature: (6, 8),
            scroll_speed: 1.8,
        };
        stack.execute(
            &mut chart,
            Box::new(UpdateTimingPointCommand::new(1, updated_tp.clone())),
        );
        assert_eq!(chart.timing_points.len(), 3);
        assert_eq!(chart.timing_points[0].time_ms, 0.0);
        assert_eq!(chart.timing_points[1].time_ms, 8000.0);
        assert_eq!(chart.timing_points[2], updated_tp);
        assert!(chart.validate().is_ok());

        // Undo restores exact pre-edit order and values.
        assert!(stack.undo(&mut chart));
        assert_eq!(chart.timing_points, original_tps);

        // Redo re-applies update and sorting.
        assert!(stack.redo(&mut chart));
        assert_eq!(chart.timing_points[2], updated_tp);
    }

    #[test]
    fn test_delete_timing_point_guard_and_undo_redo() {
        let mut chart = sample_chart("4K");
        let original_tps = chart.timing_points.clone();
        let mut stack = UndoStack::new();

        // Delete index 1 (allowed because len == 2 > 1).
        stack.execute(&mut chart, Box::new(DeleteTimingPointCommand::new(1)));
        assert_eq!(chart.timing_points.len(), 1);
        assert_eq!(chart.timing_points[0], original_tps[0]);

        // Attempt to delete the last remaining timing point -> must reject/no-op.
        stack.execute(&mut chart, Box::new(DeleteTimingPointCommand::new(0)));
        assert_eq!(chart.timing_points.len(), 1);
        assert_eq!(chart.timing_points[0], original_tps[0]);

        // Undo the no-op delete (still 1), then undo the actual delete (restores both).
        assert!(stack.undo(&mut chart));
        assert_eq!(chart.timing_points.len(), 1);
        assert!(stack.undo(&mut chart));
        assert_eq!(chart.timing_points, original_tps);

        // Redo deletes index 1 again.
        assert!(stack.redo(&mut chart));
        assert_eq!(chart.timing_points.len(), 1);
    }

    #[test]
    fn test_update_note_sound_command_undo_redo() {
        let mut chart = sample_chart("4K");
        let mut stack = UndoStack::new();
        let clap = SoundEffect {
            sample: "clap.wav".to_string(),
            volume: 1.0,
        };

        stack.execute(
            &mut chart,
            Box::new(UpdateNoteSoundCommand::new(1, None, Some(clap.clone()))),
        );
        assert_eq!(chart.notes[0].sound_effect, Some(clap.clone()));

        assert!(stack.undo(&mut chart));
        assert_eq!(chart.notes[0].sound_effect, None);

        assert!(stack.redo(&mut chart));
        assert_eq!(chart.notes[0].sound_effect, Some(clap));
    }
}
