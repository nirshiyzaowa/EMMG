//! # EMMG Editor Subsystem
//!
//! Provides the in-app timeline chart editor, musical grid division snapping,
//! command pattern undo/redo engine, audio waveform peak caching, and seamless test-play bridge.

pub mod command;
pub mod grid;
pub mod state;
pub mod test_play;
pub mod waveform;

pub use command::{
    AddNoteCommand, AddTimingPointCommand, BatchCommand, DeleteNoteCommand,
    DeleteTimingPointCommand, EditorCommand, MoveNoteCommand, ResizeHoldCommand, UndoStack,
    UpdateChartMetadataCommand, UpdateNoteSoundCommand, UpdateTimingPointCommand,
};
pub use grid::GridDivision;
pub use state::{EditorModel, EditorState};
pub use test_play::TestPlayBridge;
pub use waveform::WaveformTrack;
