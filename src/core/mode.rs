//! Modular GameMode, GameState, Playfield trait definitions, input events, and rendering snapshots.

use serde::{Deserialize, Serialize};
use crate::core::chart::Chart;
use crate::core::judgment::JudgmentResult;
use crate::core::scoring::ScoreTracker;

/// Identifies an input key action (Press or Release).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyAction {
    Press,
    Release,
}

/// Discrete keyboard or controller input event passed to the rhythm engine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InputEvent {
    /// Zero-indexed lane identifier (e.g., 0..3 for 4K, 0..6 for 7K).
    pub lane: u32,
    /// Press or Release action.
    pub action: KeyAction,
    /// Monotonic timestamp in milliseconds when the event was captured.
    pub timestamp_ms: f64,
}

impl InputEvent {
    /// Creates a new Press event for the specified lane at timestamp.
    pub fn new_press(lane: u32, timestamp_ms: f64) -> Self {
        Self {
            lane,
            action: KeyAction::Press,
            timestamp_ms,
        }
    }

    /// Creates a new Release event for the specified lane at timestamp.
    pub fn new_release(lane: u32, timestamp_ms: f64) -> Self {
        Self {
            lane,
            action: KeyAction::Release,
            timestamp_ms,
        }
    }
}

/// Visual snapshot of an individual active note for high-framerate GPUI Canvas painting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteRenderSnapshot {
    /// Unique note identifier.
    pub id: u64,
    /// Lane index.
    pub lane: u32,
    /// Note target hit timestamp in ms.
    pub target_time_ms: f64,
    /// Duration of hold in ms (None for instant Tap notes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
    /// Whether this note is currently being actively held down.
    pub is_held: bool,
    /// Hold completion progress from 0.0 to 1.0.
    pub hold_progress: f32,
    /// Normalized screen Y position (e.g., 0.0 = top of screen, 1.0 = receptor line).
    pub visual_y: f32,
}

/// Read-only snapshot of the complete gameplay state rendered per display frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameSnapshot {
    /// Sample-accurate audio playback timestamp in ms.
    pub current_time_ms: f64,
    /// Current total score [0..1,000,000].
    pub score: u32,
    /// Current combo streak.
    pub combo: u32,
    /// Peak combo achieved in the current play.
    pub max_combo: u32,
    /// Current accuracy percentage (0.0% to 100.0%).
    pub accuracy: f64,
    /// List of visible notes to render on the highway.
    pub active_notes: Vec<NoteRenderSnapshot>,
    /// Recent judgment splash events to animate.
    pub recent_judgments: Vec<JudgmentResult>,
    /// Boolean vector of current physical key pressed state per lane.
    pub lane_pressed: Vec<bool>,
}

/// Playfield geometric coordinate mapper and layout manager.
pub trait Playfield: Send + Sync {
    /// Number of distinct vertical lanes.
    fn lane_count(&self) -> usize;
    /// Width of a specified lane in pixels.
    fn lane_width(&self, lane: u32) -> f32;
    /// Receptor line Y position on the GPUI Canvas.
    fn receptor_y(&self) -> f32;
    /// Calculates visual Y coordinate for a note at a given timestamp.
    fn calculate_note_y(&self, note_time_ms: f64, current_time_ms: f64, scroll_speed: f64) -> f32;
}

/// Factory and configuration trait for a rhythm game mode (4K, 7K, etc.).
pub trait GameMode: Send + Sync {
    /// Mode identifier ("4K", "7K", etc.).
    fn mode_id(&self) -> &str;
    /// Number of distinct input lanes.
    fn lane_count(&self) -> usize;
    /// Default keyboard key bindings for each lane.
    fn default_key_bindings(&self) -> Vec<String>;
    /// Instantiates a new gameplay simulation instance for the provided chart.
    fn create_state(&self, chart: &Chart) -> Box<dyn GameState>;
}

/// Active gameplay state machine executing the deterministic simulation loop.
pub trait GameState: Send {
    /// Advances game time, evaluates auto-misses and hold notes, returning newly triggered judgments.
    fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult>;

    /// Handles a discrete keyboard press/release event, returning any immediate judgment result.
    fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult>;

    /// Generates a read-only snapshot for GPUI Canvas rendering.
    fn generate_snapshot(&self, current_time_ms: f64, speed_multiplier: f32) -> FrameSnapshot;

    /// Returns true if all notes have been judged and gameplay has completed.
    fn is_finished(&self) -> bool;

    /// Returns a reference to the active score tracker.
    fn score_tracker(&self) -> &ScoreTracker;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chart::SongMetadata;
    use crate::core::timing::TimingPoint;
    use crate::core::judgment::Judgment;

    #[test]
    fn test_input_event_helpers() {
        let press = InputEvent::new_press(1, 1050.0);
        assert_eq!(press.lane, 1);
        assert_eq!(press.action, KeyAction::Press);
        assert_eq!(press.timestamp_ms, 1050.0);

        let release = InputEvent::new_release(3, 1550.0);
        assert_eq!(release.lane, 3);
        assert_eq!(release.action, KeyAction::Release);
        assert_eq!(release.timestamp_ms, 1550.0);
    }

    #[test]
    fn test_note_render_snapshot_serde() {
        let snapshot = NoteRenderSnapshot {
            id: 10,
            lane: 2,
            target_time_ms: 2000.0,
            duration_ms: Some(500.0),
            is_held: true,
            hold_progress: 0.5,
            visual_y: 0.8,
        };
        let json_str = serde_json::to_string(&snapshot).expect("Serialization failed");
        let deserialized: NoteRenderSnapshot =
            serde_json::from_str(&json_str).expect("Deserialization failed");
        assert_eq!(snapshot, deserialized);
    }

    #[test]
    fn test_frame_snapshot_serde() {
        let snapshot = FrameSnapshot {
            current_time_ms: 2500.0,
            score: 950_000,
            combo: 45,
            max_combo: 45,
            accuracy: 98.5,
            active_notes: vec![NoteRenderSnapshot {
                id: 1,
                lane: 0,
                target_time_ms: 3000.0,
                duration_ms: None,
                is_held: false,
                hold_progress: 0.0,
                visual_y: 0.25,
            }],
            recent_judgments: vec![JudgmentResult {
                note_id: 0,
                lane: 1,
                judgment: Judgment::Marvelous,
                offset_ms: 2.5,
                sound_effect: None,
            }],
            lane_pressed: vec![false, true, false, false],
        };
        let json_str = serde_json::to_string(&snapshot).expect("Serialization failed");
        let deserialized: FrameSnapshot =
            serde_json::from_str(&json_str).expect("Deserialization failed");
        assert_eq!(snapshot, deserialized);
    }

    struct MockState {
        tracker: ScoreTracker,
    }

    impl GameState for MockState {
        fn update(&mut self, _current_time_ms: f64) -> Vec<JudgmentResult> {
            Vec::new()
        }
        fn handle_input(&mut self, _event: InputEvent) -> Option<JudgmentResult> {
            None
        }
        fn generate_snapshot(&self, current_time_ms: f64, _speed_multiplier: f32) -> FrameSnapshot {
            FrameSnapshot {
                current_time_ms,
                score: self.tracker.current_score(),
                combo: self.tracker.current_combo(),
                max_combo: self.tracker.max_combo(),
                accuracy: self.tracker.accuracy_percentage(),
                active_notes: Vec::new(),
                recent_judgments: Vec::new(),
                lane_pressed: vec![false; 4],
            }
        }
        fn is_finished(&self) -> bool {
            true
        }
        fn score_tracker(&self) -> &ScoreTracker {
            &self.tracker
        }
    }

    struct MockMode;

    impl GameMode for MockMode {
        fn mode_id(&self) -> &str {
            "4K"
        }
        fn lane_count(&self) -> usize {
            4
        }
        fn default_key_bindings(&self) -> Vec<String> {
            vec![
                "D".to_string(),
                "F".to_string(),
                "J".to_string(),
                "K".to_string(),
            ]
        }
        fn create_state(&self, _chart: &Chart) -> Box<dyn GameState> {
            Box::new(MockState {
                tracker: ScoreTracker::new(10),
            })
        }
    }

    #[test]
    fn test_mock_mode_and_state_trait_safety() {
        let chart = Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "Mock Song".to_string(),
                artist: "Mock Artist".to_string(),
                charter: "Mock Charter".to_string(),
                source: None,
                bpm: 120.0,
                audio_file: "mock.wav".to_string(),
                jacket_file: "mock.png".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 5000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Normal".to_string(),
                difficulty_level: 1,
                mode: "4K".to_string(),
            },
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: Vec::new(),
        };

        let mode: Box<dyn GameMode> = Box::new(MockMode);
        assert_eq!(mode.mode_id(), "4K");
        assert_eq!(mode.lane_count(), 4);
        assert_eq!(mode.default_key_bindings().len(), 4);

        let mut state = mode.create_state(&chart);
        assert!(state.is_finished());
        assert_eq!(state.update(1000.0).len(), 0);
        let snapshot = state.generate_snapshot(1000.0, 1.0);
        assert_eq!(snapshot.current_time_ms, 1000.0);
    }
}
