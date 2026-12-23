//! Application screen views and interaction state machines.

pub mod editor;
pub mod gameplay;
pub mod results;
pub mod settings;
pub mod song_select;

pub use editor::{
    ClipboardNote, DragOperation, EditorLayoutMetrics, EditorScreen, EditorTool, HoverTarget,
    InspectorTab, LayoutRect, TimelineViewport,
};
pub use gameplay::{format_accuracy_hud, format_score_hud, GameplayScreen};
pub use results::{ResultsScreen, TimingStatistics};
pub use settings::{
    calculate_calibration_offset, CalibrationResult, CalibrationTap, CalibrationWizard,
    SettingsConfig, SettingsScreen, SettingsTab,
};
pub use song_select::{
    FALLBACK_PNG_BYTES, JacketLoader, LibraryScanner, SongLibraryEntry, SongSelectScreen,
};
