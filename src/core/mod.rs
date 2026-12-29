//! Core data models, chart schema, timing, judgment, and scoring.

pub mod chart;
pub mod import;
pub mod judgment;
pub mod mode;
pub mod package;
pub mod paths;
pub mod scoring;
pub mod timing;

// Re-export chart types
pub use chart::{Chart, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect};

// Re-export zip import types
pub use import::{
    import_song_packages_from_zip, sanitize_zip_entry_path, ImportedPackageInfo, ZipImportError,
    ZipImportReport, MAX_ARCHIVE_ENTRIES, MAX_MANIFEST_BYTES, MAX_SINGLE_FILE_BYTES,
    MAX_TOTAL_EXTRACTED_BYTES,
};

// Re-export package types
pub use package::{
    resolve_chart_from_path, resolve_package_relative_path, validate_id_segment,
    ChartManifestEntry, ContentId, LoadedPackage, PackageCatalog, PackageDiagnostic, PackageError,
    PackageManifest, PackageMetadata, ResolvedChart, ResolvedSong, SongManifestEntry,
    PACKAGE_MANIFEST_FILENAME,
};

// Re-export path resolution types
pub use paths::{
    find_dev_assets_dir, resolve_app_data_dir, AppPaths, PathEnv, Platform, APP_DIR_NAME,
    SETTINGS_FILENAME, SONGS_DIR_NAME,
};

// Re-export timing types
pub use timing::{beat_to_ms, ms_to_beat, TimingMap, TimingPoint};

// Re-export judgment types
pub use judgment::{
    evaluate_hit, HitJudgment, Judgment, JudgmentEngine, JudgmentResult, TimingWindows,
    BAD_WINDOW_MS, GOOD_WINDOW_MS, GREAT_WINDOW_MS, HOLD_GRACE_PERIOD_MS, MARVELOUS_WINDOW_MS,
};

// Re-export scoring types
pub use scoring::{ClearBadge, Grade, ScoreSummary, ScoreTracker};

// Re-export mode types
pub use mode::{
    FrameSnapshot, GameMode, GameState, InputEvent, KeyAction, NoteRenderSnapshot, Playfield,
};
