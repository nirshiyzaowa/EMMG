//! Song selection screen, carousel browsing, jacket art preview, and audio preview looping.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use serde::{Deserialize, Serialize};
use crate::audio::{AudioBuffer, AudioDecoderDispatcher, AudioEngine, LoopRegion};
use crate::core::chart::Chart;
use crate::core::package::{ContentId, PackageCatalog, ResolvedChart};

/// Default symmetric fade-in / fade-out duration at preview loop boundaries in milliseconds.
pub const DEFAULT_PREVIEW_FADE_MS: f64 = 250.0;

/// Default dwell time in milliseconds before starting song preview playback after selecting a track.
pub const DEFAULT_PREVIEW_DELAY_MS: f64 = 1_000.0;

/// Fallback preview duration in milliseconds when metadata provides a non-positive or non-finite value.
pub const DEFAULT_PREVIEW_FALLBACK_DURATION_MS: f64 = 10_000.0;

/// Maximum number of decoded audio buffers retained in the preview cache.
const PREVIEW_CACHE_CAPACITY: usize = 16;

/// Built-in fallback 1x1 dummy PNG bytes.
pub const FALLBACK_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
    0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
    0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
    0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// Fallback jacket art loader that gracefully recovers from missing or corrupted image files.
pub struct JacketLoader;

impl JacketLoader {
    /// Loads image bytes or falls back to built-in default PNG if corrupt or missing.
    pub fn load_or_fallback(path: &Path) -> (Vec<u8>, bool) {
        if !path.exists() {
            return (FALLBACK_PNG_BYTES.to_vec(), true);
        }

        match std::fs::read(path) {
            Ok(bytes) => {
                let is_valid = (bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
                    || (bytes.len() >= 2 && bytes.starts_with(&[0xFF, 0xD8]));

                if is_valid {
                    (bytes, false)
                } else {
                    (FALLBACK_PNG_BYTES.to_vec(), true)
                }
            }
            Err(_) => (FALLBACK_PNG_BYTES.to_vec(), true),
        }
    }
}

/// Scanned playable chart entry resolved from a `package.toml` package catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongLibraryEntry {
    pub package_id: String,
    pub chart_id: ContentId,
    pub song_id: ContentId,
    pub dir_path: PathBuf,
    pub chart_file_path: PathBuf,
    pub chart: Chart,
    pub audio_file_path: PathBuf,
    pub jacket_file_path: PathBuf,
}

impl SongLibraryEntry {
    /// Converts a `ResolvedChart` from `PackageCatalog` into a `SongLibraryEntry`.
    pub fn from_resolved_chart(resolved: &ResolvedChart) -> Self {
        Self {
            package_id: resolved.package_id.clone(),
            chart_id: resolved.id.clone(),
            song_id: resolved.song_id.clone(),
            dir_path: resolved.package_dir.clone(),
            chart_file_path: resolved.chart_path.clone(),
            chart: resolved.chart.clone(),
            audio_file_path: resolved.audio_path.clone(),
            jacket_file_path: resolved.jacket_path.clone(),
        }
    }
}

/// Scans directories for `package.toml` packages containing songs and/or charts,
/// resolving both local and cross-package song references.
pub struct LibraryScanner;

impl LibraryScanner {
    /// Scans `library_root` and returns the full `PackageCatalog` (packages, songs, charts, diagnostics).
    pub fn scan_catalog(library_root: &Path) -> PackageCatalog {
        PackageCatalog::scan_directory(library_root)
    }

    /// Converts all resolved charts in a `PackageCatalog` into sorted `SongLibraryEntry` items.
    pub fn entries_from_catalog(catalog: &PackageCatalog) -> Vec<SongLibraryEntry> {
        let mut results: Vec<SongLibraryEntry> = catalog
            .charts()
            .map(SongLibraryEntry::from_resolved_chart)
            .collect();

        results.sort_by(|a, b| {
            a.chart
                .metadata
                .title
                .cmp(&b.chart.metadata.title)
                .then_with(|| {
                    a.chart
                        .metadata
                        .difficulty_level
                        .cmp(&b.chart.metadata.difficulty_level)
                })
                .then_with(|| a.chart_id.cmp(&b.chart_id))
        });
        results
    }

    /// Scans `library_root` and returns all playable resolved chart entries sorted by title and difficulty.
    pub fn scan_directory(library_root: &Path) -> Vec<SongLibraryEntry> {
        let catalog = Self::scan_catalog(library_root);
        Self::entries_from_catalog(&catalog)
    }
}

/// State model for the Song Select screen.
#[derive(Debug, Clone)]
pub struct SongSelectScreen {
    pub songs: Vec<SongLibraryEntry>,
    pub selected_index: usize,
    pub selected_difficulty_index: usize,
    pub preview_is_playing: bool,
    pub preview_timer_ms: f64,
    /// Optional status feedback from the most recent song package import (`(message, is_error)`).
    pub import_status: Option<(String, bool)>,
}

impl SongSelectScreen {
    pub fn new(songs: Vec<SongLibraryEntry>) -> Self {
        Self {
            songs,
            selected_index: 0,
            selected_difficulty_index: 0,
            preview_is_playing: false,
            preview_timer_ms: 0.0,
            import_status: None,
        }
    }

    /// Updates the song list after a library refresh or ZIP import.
    ///
    /// If `focus_package_id` matches an entry in `new_songs`, selects the first chart from that
    /// newly imported package; otherwise preserves the previously selected `chart_id` when possible.
    pub fn reload_songs(
        &mut self,
        new_songs: Vec<SongLibraryEntry>,
        focus_package_id: Option<&str>,
    ) {
        let prev_chart_id = self.selected_song().map(|s| s.chart_id.clone());
        self.songs = new_songs;

        if self.songs.is_empty() {
            self.selected_index = 0;
            self.preview_timer_ms = 0.0;
            return;
        }

        let target_idx = focus_package_id
            .and_then(|pkg_id| self.songs.iter().position(|s| s.package_id == pkg_id))
            .or_else(|| {
                prev_chart_id
                    .as_ref()
                    .and_then(|cid| self.songs.iter().position(|s| &s.chart_id == cid))
            })
            .unwrap_or_else(|| self.selected_index.min(self.songs.len() - 1));

        if target_idx != self.selected_index
            || self.selected_song().map(|s| &s.chart_id) != prev_chart_id.as_ref()
        {
            self.preview_timer_ms = 0.0;
        }
        self.selected_index = target_idx;
    }

    /// Sets the transient import feedback banner message and error state.
    pub fn set_import_status(&mut self, message: impl Into<String>, is_error: bool) {
        self.import_status = Some((message.into(), is_error));
    }

    pub fn selected_song(&self) -> Option<&SongLibraryEntry> {
        self.songs.get(self.selected_index)
    }

    pub fn select_next_song(&mut self) {
        if !self.songs.is_empty() {
            self.selected_index = (self.selected_index + 1) % self.songs.len();
            self.preview_timer_ms = 0.0;
        }
    }

    pub fn select_prev_song(&mut self) {
        if !self.songs.is_empty() {
            self.selected_index = if self.selected_index == 0 {
                self.songs.len() - 1
            } else {
                self.selected_index - 1
            };
            self.preview_timer_ms = 0.0;
        }
    }

    /// Selects a song entry by index, resetting the preview timer when the selection changes.
    pub fn select_index(&mut self, index: usize) {
        if index < self.songs.len() && index != self.selected_index {
            self.selected_index = index;
            self.preview_timer_ms = 0.0;
        }
    }

    pub fn update_preview_timer(&mut self, delta_ms: f64) {
        if let Some(song) = self.songs.get(self.selected_index) {
            let dur = song.chart.metadata.preview_duration_ms;
            self.preview_timer_ms += delta_ms;
            if dur > 0.0 && self.preview_timer_ms >= dur {
                self.preview_timer_ms = 0.0;
            }
        }
    }
}

/// Resolves a safe, clamped preview `LoopRegion` against the decoded song duration.
///
/// If `preview_start_ms` is beyond the end of the audio file, playback falls back to `0.0` ms.
/// Returns `None` if `song_duration_ms` is non-positive or non-finite.
pub fn resolve_preview_region(
    preview_start_ms: f64,
    preview_duration_ms: f64,
    song_duration_ms: f64,
) -> Option<LoopRegion> {
    if !song_duration_ms.is_finite() || song_duration_ms <= 0.0 {
        return None;
    }

    let mut start_ms = if preview_start_ms.is_finite() && preview_start_ms >= 0.0 {
        preview_start_ms
    } else {
        0.0
    };
    if start_ms >= song_duration_ms {
        start_ms = 0.0;
    }

    let duration_ms = if preview_duration_ms.is_finite() && preview_duration_ms > 0.0 {
        preview_duration_ms
    } else {
        DEFAULT_PREVIEW_FALLBACK_DURATION_MS
    };

    let end_ms = (start_ms + duration_ms).min(song_duration_ms);
    LoopRegion::new(start_ms, end_ms, DEFAULT_PREVIEW_FADE_MS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewKey {
    chart_id: ContentId,
    audio_path: PathBuf,
    start_ms_bits: u64,
    duration_ms_bits: u64,
}

impl PreviewKey {
    fn from_entry(entry: &SongLibraryEntry) -> Self {
        Self {
            chart_id: entry.chart_id.clone(),
            audio_path: entry.audio_file_path.clone(),
            start_ms_bits: entry.chart.metadata.preview_start_ms.to_bits(),
            duration_ms_bits: entry.chart.metadata.preview_duration_ms.to_bits(),
        }
    }
}

/// Manages song select audio preview dwell delay, loading, caching, per-track restart, and teardown.
#[derive(Debug)]
pub struct SongPreviewController {
    active_key: Option<PreviewKey>,
    active_region: Option<LoopRegion>,
    selected_since: Option<Instant>,
    playback_started: bool,
    delay_ms: f64,
    buffer_cache: HashMap<PathBuf, Arc<AudioBuffer>>,
}

impl Default for SongPreviewController {
    fn default() -> Self {
        Self::new()
    }
}

impl SongPreviewController {
    pub fn new() -> Self {
        Self::with_delay_ms(DEFAULT_PREVIEW_DELAY_MS)
    }

    /// Creates a preview controller with a custom dwell delay in milliseconds (clamped to `>= 0.0`).
    pub fn with_delay_ms(delay_ms: f64) -> Self {
        let valid_delay = if delay_ms.is_finite() && delay_ms >= 0.0 {
            delay_ms
        } else {
            DEFAULT_PREVIEW_DELAY_MS
        };
        Self {
            active_key: None,
            active_region: None,
            selected_since: None,
            playback_started: false,
            delay_ms: valid_delay,
            buffer_cache: HashMap::new(),
        }
    }

    /// Returns true if a song select preview session is currently tracked.
    pub fn is_active(&self) -> bool {
        self.active_key.is_some()
    }

    /// Returns true when a track is selected and waiting for the dwell delay before playback starts.
    pub fn is_pending_delay(&self) -> bool {
        self.active_key.is_some() && !self.playback_started
    }

    /// Returns the configured dwell delay in milliseconds.
    pub fn delay_ms(&self) -> f64 {
        self.delay_ms
    }

    /// Returns the currently playing loop region, if any.
    pub fn active_region(&self) -> Option<LoopRegion> {
        self.active_region
    }

    /// Synchronizes `audio_engine` with the currently selected song on `screen` using `Instant::now()`.
    ///
    /// Switching to any different track (even one sharing the same audio file) stops the current
    /// preview immediately and waits `delay_ms` before starting playback from `preview_start_ms`.
    pub fn sync_for_screen(
        &mut self,
        screen: &mut SongSelectScreen,
        audio_engine: &AudioEngine,
    ) -> bool {
        self.sync_for_screen_at(screen, audio_engine, Instant::now())
    }

    /// Deterministic timestamp-injected variant of [`Self::sync_for_screen`] for testing and frame updates.
    pub fn sync_for_screen_at(
        &mut self,
        screen: &mut SongSelectScreen,
        audio_engine: &AudioEngine,
        now: Instant,
    ) -> bool {
        let Some(song) = screen.selected_song().cloned() else {
            self.stop(audio_engine);
            screen.preview_is_playing = false;
            return false;
        };

        let key = PreviewKey::from_entry(&song);
        if self.active_key.as_ref() != Some(&key) {
            // Selection changed to a different track: stop any previous preview immediately
            // and restart the dwell timer.
            if self.active_region.is_some() || self.playback_started {
                audio_engine.set_loop_region(None);
                audio_engine.stop();
                audio_engine.unload_song();
            }
            self.active_key = Some(key);
            self.active_region = None;
            self.selected_since = Some(now);
            self.playback_started = false;
            screen.preview_is_playing = false;
            screen.preview_timer_ms = 0.0;

            if self.delay_ms > 0.0 {
                return false;
            }
        } else if self.playback_started {
            screen.preview_is_playing = self.active_region.is_some();
            return screen.preview_is_playing;
        }

        let elapsed_ms = self
            .selected_since
            .map(|since| now.saturating_duration_since(since).as_secs_f64() * 1000.0)
            .unwrap_or(0.0);

        if elapsed_ms < self.delay_ms {
            screen.preview_is_playing = false;
            return false;
        }

        let buffer = self.load_or_cached_buffer(&song.audio_file_path);
        let region = buffer.as_ref().and_then(|buf| {
            resolve_preview_region(
                song.chart.metadata.preview_start_ms,
                song.chart.metadata.preview_duration_ms,
                buf.duration_ms(),
            )
        });

        self.playback_started = true;
        match (buffer, region) {
            (Some(buf), Some(loop_region)) => {
                audio_engine.load_song(buf);
                audio_engine.set_playback_rate(1.0);
                audio_engine.set_loop_region(Some(loop_region));
                audio_engine.seek(loop_region.start_ms);
                audio_engine.play();
                self.active_region = Some(loop_region);
                screen.preview_is_playing = true;
                screen.preview_timer_ms = 0.0;
                true
            }
            _ => {
                audio_engine.set_loop_region(None);
                audio_engine.stop();
                audio_engine.unload_song();
                self.active_region = None;
                screen.preview_is_playing = false;
                screen.preview_timer_ms = 0.0;
                false
            }
        }
    }

    /// Stops preview playback, clears the engine loop region, and resets controller state.
    pub fn stop(&mut self, audio_engine: &AudioEngine) {
        if self.active_key.is_some() || self.active_region.is_some() || self.playback_started {
            if self.active_region.is_some() || self.playback_started {
                audio_engine.set_loop_region(None);
                audio_engine.stop();
                audio_engine.unload_song();
            }
            self.active_key = None;
            self.active_region = None;
            self.selected_since = None;
            self.playback_started = false;
        }
    }

    fn load_or_cached_buffer(&mut self, audio_path: &Path) -> Option<Arc<AudioBuffer>> {
        if let Some(buf) = self.buffer_cache.get(audio_path) {
            return Some(Arc::clone(buf));
        }
        if !audio_path.exists() {
            return None;
        }
        let decoded = AudioDecoderDispatcher::decode_file(audio_path).ok()?;
        let buffer = Arc::new(AudioBuffer::from_decoded(decoded).ok()?);
        if self.buffer_cache.len() >= PREVIEW_CACHE_CAPACITY {
            self.buffer_cache.clear();
        }
        self.buffer_cache
            .insert(audio_path.to_path_buf(), Arc::clone(&buffer));
        Some(buffer)
    }
}
