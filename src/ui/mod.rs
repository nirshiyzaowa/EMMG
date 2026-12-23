//! # EMMG UI Subsystem (GPUI Presentation Layer)
//!
//! Provides the GPUI application routing, highway canvas renderer, components,
//! and screens for Song Select, Gameplay HUD, Timeline Editor, Results, and Settings.

pub mod app;
pub mod canvas;
pub mod components;
pub mod editor_view;
pub mod screens;

pub use app::{AppRouter, Screen};
pub use canvas::{
    calculate_note_y, cull_visible_notes, HighwayLayout, HoldNoteRender,
    JudgmentSplashAnimation, LaserBeamRender, ReceptorRender, TapNoteRender,
};
pub use components::{Button, ButtonState, ButtonStyle, Modal, Slider};
pub use screens::{
    calculate_calibration_offset, format_accuracy_hud, format_score_hud,
    CalibrationResult, CalibrationTap, CalibrationWizard, ClipboardNote, DragOperation,
    EditorLayoutMetrics, EditorScreen, EditorTool, FALLBACK_PNG_BYTES, GameplayScreen,
    HoverTarget, InspectorTab,
    JacketLoader, LayoutRect, LibraryScanner, ResultsScreen, SettingsConfig, SettingsScreen,
    SettingsTab, SongLibraryEntry, SongSelectScreen, TimelineViewport, TimingStatistics,
};
