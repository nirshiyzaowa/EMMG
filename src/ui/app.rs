//! Main GPUI application state, screen router, and top-level navigation flow.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, rgb, rgba, size, Bounds, Context, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, KeyUpEvent, PathPromptOptions, Render, Styled, Window,
};

use crate::audio::buffer::AudioBuffer;
use crate::audio::decoders::AudioDecoderDispatcher;
use crate::audio::engine::AudioEngine;
use crate::core::chart::{Chart, Note, NoteType};
use crate::core::import::{import_song_packages_from_zip, ZipImportError, ZipImportReport};
use crate::core::judgment::Judgment;
use crate::core::package::{ContentId, PackageCatalog, ResolvedChart, ResolvedSong};
use crate::core::scoring::Grade;
use crate::editor::state::EditorState;
use crate::editor::waveform::WaveformTrack;
use crate::engine::note::HoldState;
use crate::engine::state::VerticalLaneState;
use crate::ui::canvas::cull_visible_notes;
use crate::ui::editor_view::{
    fallback_empty_editor_state, handle_editor_key_down, load_audio_and_waveform,
    probe_chart_source_path, render_editor, PendingEditorAction,
};
use crate::ui::screens::editor::EditorScreen;
use crate::ui::screens::gameplay::{format_accuracy_hud, format_score_hud, GameplayScreen};
use crate::ui::screens::results::ResultsScreen;
use crate::ui::screens::settings::{SettingsConfig, SettingsScreen, SettingsTab};
use crate::ui::screens::song_select::{
    LibraryScanner, SongLibraryEntry, SongPreviewController, SongSelectScreen,
};

/// Snapshot preserving editor state and decoded audio across Test Play sessions.
pub struct EditorReturnContext {
    pub editor_screen: EditorScreen,
    pub audio_buffer: Option<Arc<AudioBuffer>>,
}

/// Top-level active screen enumeration.
pub enum Screen {
    Title,
    SongSelectPlay(SongSelectScreen),
    SongSelectEditor(SongSelectScreen),
    Gameplay(GameplayScreen),
    Editor(EditorScreen),
    Results(ResultsScreen),
}

/// AppRouter orchestrating navigation and screen transitions across the application.
pub struct AppRouter {
    pub current_screen: Screen,
    pub settings: SettingsConfig,
    /// Optional path where user settings are persisted (`None` in isolated tests).
    pub settings_path: Option<PathBuf>,
    pub catalog: PackageCatalog,
    pub songs: Vec<SongLibraryEntry>,
    pub songs_root: PathBuf,
    /// Currently highlighted menu item index on the Title screen.
    pub title_menu_index: usize,
    /// Settings overlay shown on top of the current screen (None = closed).
    pub settings_overlay: Option<SettingsScreen>,
    /// Monotonically incremented on every screen or chart transition to invalidate
    /// stale asynchronous callbacks (e.g., native file dialogs).
    pub screen_generation: u64,
}

impl AppRouter {
    /// Initializes application router at the Title screen without disk-backed settings persistence.
    pub fn new(songs_root: &Path) -> Self {
        Self::with_settings_path(songs_root, None)
    }

    /// Initializes application router at the Title screen, optionally loading and persisting settings
    /// from `settings_path`.
    pub fn with_settings_path(songs_root: &Path, settings_path: Option<PathBuf>) -> Self {
        let settings = settings_path
            .as_deref()
            .map(SettingsConfig::load_or_default)
            .unwrap_or_default();
        let catalog = LibraryScanner::scan_catalog(songs_root);
        let songs = LibraryScanner::entries_from_catalog(&catalog);

        Self {
            current_screen: Screen::Title,
            settings,
            settings_path,
            catalog,
            songs,
            songs_root: songs_root.to_path_buf(),
            title_menu_index: 0,
            settings_overlay: None,
            screen_generation: 0,
        }
    }

    /// Replaces `current_screen` and advances `screen_generation`.
    pub fn set_screen(&mut self, screen: Screen) {
        self.current_screen = screen;
        self.screen_generation = self.screen_generation.wrapping_add(1);
    }

    /// Persists the current settings to `settings_path` if configured.
    pub fn save_settings(&self) -> std::io::Result<()> {
        if let Some(ref path) = self.settings_path {
            self.settings.save_to_file(path)?;
        }
        Ok(())
    }

    /// Rescans the package catalog and refreshes the playable chart list.
    pub fn refresh_library(&mut self) {
        self.catalog = LibraryScanner::scan_catalog(&self.songs_root);
        self.songs = LibraryScanner::entries_from_catalog(&self.catalog);
    }

    /// Imports song package directories from a single `.zip` archive into `self.songs_root`,
    /// refreshes the library catalog, and updates the active Song Select screen if open.
    pub fn import_songs_from_zip(
        &mut self,
        zip_path: &Path,
    ) -> Result<ZipImportReport, ZipImportError> {
        self.import_songs_from_zips(&[zip_path.to_path_buf()])
    }

    /// Imports song package directories from one or more `.zip` archives into `self.songs_root`,
    /// skipping packages whose `package.id` already exists, then rescans the library and updates
    /// the active Song Select screen.
    pub fn import_songs_from_zips(
        &mut self,
        zip_paths: &[PathBuf],
    ) -> Result<ZipImportReport, ZipImportError> {
        let mut combined = ZipImportReport::default();
        let mut first_error: Option<ZipImportError> = None;

        for zip_path in zip_paths {
            match import_song_packages_from_zip(zip_path, &self.songs_root) {
                Ok(report) => combined.merge(report),
                Err(err) => {
                    first_error = Some(err);
                    break;
                }
            }
        }

        if combined.imported_count() > 0 {
            self.refresh_library();
        }

        let focus_pkg = combined.imported.first().map(|p| p.package_id.clone());
        let songs_snapshot = self.songs.clone();

        match (&mut self.current_screen, &first_error) {
            (
                Screen::SongSelectPlay(ref mut screen) | Screen::SongSelectEditor(ref mut screen),
                Some(err),
            ) => {
                if combined.imported_count() > 0 {
                    screen.reload_songs(songs_snapshot, focus_pkg.as_deref());
                    screen.set_import_status(
                        format!("{} (error: {})", combined.summary_message(), err),
                        true,
                    );
                } else {
                    screen.set_import_status(format!("Import failed: {}", err), true);
                }
            }
            (
                Screen::SongSelectPlay(ref mut screen) | Screen::SongSelectEditor(ref mut screen),
                None,
            ) => {
                if combined.imported_count() > 0 {
                    screen.reload_songs(songs_snapshot, focus_pkg.as_deref());
                }
                if !zip_paths.is_empty() {
                    screen.set_import_status(combined.summary_message(), false);
                }
            }
            _ => {}
        }

        if let Some(err) = first_error {
            Err(err)
        } else {
            Ok(combined)
        }
    }

    /// Looks up a song asset by canonical `"<package_id>/<song_id>"` reference.
    pub fn get_song(&self, song_ref: &str) -> Option<&ResolvedSong> {
        self.catalog.get_song(song_ref)
    }

    /// Looks up a resolved chart by canonical `"<package_id>/<chart_id>"` reference.
    pub fn get_chart(&self, chart_ref: &str) -> Option<&ResolvedChart> {
        self.catalog.get_chart(chart_ref)
    }

    /// Navigates to the Title screen.
    pub fn goto_title(&mut self) {
        self.title_menu_index = 0;
        self.set_screen(Screen::Title);
    }

    /// Navigates to the gameplay Song Select screen (rescan library).
    pub fn goto_song_select_play(&mut self) {
        self.refresh_library();
        self.set_screen(Screen::SongSelectPlay(SongSelectScreen::new(
            self.songs.clone(),
        )));
    }

    /// Navigates to the editor Song Select screen (rescan library).
    pub fn goto_song_select_editor(&mut self) {
        self.refresh_library();
        self.set_screen(Screen::SongSelectEditor(SongSelectScreen::new(
            self.songs.clone(),
        )));
    }

    /// Navigates to the Gameplay screen with the selected chart.
    pub fn goto_gameplay(&mut self, chart: Chart) {
        let lane_count = if chart.metadata.mode == "7K" { 7 } else { 4 };
        let state = VerticalLaneState::new(chart, lane_count);
        let mut gameplay_screen = GameplayScreen::new(
            state,
            600.0,
            720.0,
            self.settings.hi_speed,
        );
        if lane_count == 7 {
            gameplay_screen.highway_layout.key_bindings = self.settings.key_bindings_7k.clone();
        } else {
            gameplay_screen.highway_layout.key_bindings = self.settings.key_bindings_4k.clone();
        }
        self.set_screen(Screen::Gameplay(gameplay_screen));
    }

    /// Navigates to the Timeline Editor screen.
    pub fn goto_editor(&mut self, chart: Chart) {
        let editor_state = EditorState::new(chart);
        self.set_screen(Screen::Editor(EditorScreen::new(editor_state)));
    }

    /// Navigates to the Timeline Editor screen with resolved disk path and precomputed waveform.
    pub fn goto_editor_with_song(
        &mut self,
        song: &SongLibraryEntry,
        source_path: Option<PathBuf>,
        waveform: WaveformTrack,
    ) {
        let mut editor_state = EditorState::new(song.chart.clone()).with_waveform(waveform);
        editor_state.source_path = source_path;
        editor_state.audio_path = Some(song.audio_file_path.clone());
        self.set_screen(Screen::Editor(EditorScreen::new(editor_state)));
    }

    /// Navigates to the Results screen.
    pub fn goto_results(&mut self, results: ResultsScreen) {
        self.set_screen(Screen::Results(results));
    }

    /// Opens the settings overlay on top of the current screen.
    pub fn open_settings_overlay(&mut self) {
        self.settings_overlay = Some(SettingsScreen::new(self.settings.clone()));
    }

    /// Saves settings and closes the overlay.
    pub fn close_settings_overlay(&mut self) {
        if let Some(ref overlay) = self.settings_overlay {
            self.settings = overlay.config.clone();
            if let Err(err) = self.save_settings() {
                log::warn!(
                    "Failed to save settings to {:?}: {}",
                    self.settings_path,
                    err
                );
            }
        }
        self.settings_overlay = None;
    }
}

/// Root GPUI View hosting the application state, active screen, and input router.
pub struct AppView {
    pub router: AppRouter,
    pub audio_engine: AudioEngine,
    pub focus_handle: FocusHandle,
    pub songs_dir: PathBuf,
    pub current_song_title: String,
    pub current_artist: String,
    pub current_difficulty: String,
    pub current_level: u32,
    pub current_jacket: String,
    pub current_chart_id: Option<ContentId>,
    pub held_lanes: HashSet<u32>,
    pub recorded_hit_offsets: Vec<f64>,
    pub simulation_start_instant: Option<std::time::Instant>,
    pub simulation_base_time_ms: f64,
    pub current_time_ms: f64,
    pub editor_return_context: Option<EditorReturnContext>,
    pub editor_audio_buffer: Option<Arc<AudioBuffer>>,
    pub editor_pending_action: Option<PendingEditorAction>,
    pub editor_last_tick: Option<std::time::Instant>,
    pub editor_prev_playhead_ms: Option<f64>,
    pub preview_controller: SongPreviewController,
    /// Guards against opening overlapping native file dialogs concurrently.
    pub file_dialog_in_flight: bool,
    /// Monotonic identifier for the currently active native file dialog.
    pub file_dialog_generation: u64,
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AppView {
    pub fn new(songs_dir: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::new_with_settings(songs_dir, None, cx)
    }

    pub fn new_with_settings(
        songs_dir: PathBuf,
        settings_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let router = AppRouter::with_settings_path(&songs_dir, settings_path);
        let audio_engine = AudioEngine::new();
        let focus_handle = cx.focus_handle();

        // Register built-in embedded hitsounds (0 = tap.wav, 1 = clap.wav, 2 = hold_tick.wav)
        crate::audio::hitsounds::register_embedded_hitsounds(&audio_engine);

        let view = Self {
            router,
            audio_engine,
            focus_handle,
            songs_dir,
            current_song_title: String::new(),
            current_artist: String::new(),
            current_difficulty: String::new(),
            current_level: 1,
            current_jacket: String::new(),
            current_chart_id: None,
            held_lanes: HashSet::new(),
            recorded_hit_offsets: Vec::new(),
            simulation_start_instant: None,
            simulation_base_time_ms: 0.0,
            current_time_ms: 0.0,
            editor_return_context: None,
            editor_audio_buffer: None,
            editor_pending_action: None,
            editor_last_tick: None,
            editor_prev_playhead_ms: None,
            preview_controller: SongPreviewController::new(),
            file_dialog_in_flight: false,
            file_dialog_generation: 0,
        };
        view.apply_audio_settings();
        view
    }

    /// Applies current audio volume and offset settings from `router.settings` to `audio_engine`.
    pub fn apply_audio_settings(&self) {
        apply_audio_settings_to_engine(&self.router, &self.audio_engine);
    }

    /// Synchronizes song select preview playback with the currently active screen and selection.
    pub fn sync_song_select_preview(&mut self) {
        match self.router.current_screen {
            Screen::SongSelectPlay(ref mut screen) | Screen::SongSelectEditor(ref mut screen) => {
                self.preview_controller
                    .sync_for_screen(screen, &self.audio_engine);
            }
            _ => {
                self.preview_controller.stop(&self.audio_engine);
            }
        }
    }

    /// Explicitly stops any active song select audio preview playback.
    pub fn stop_song_select_preview(&mut self) {
        self.preview_controller.stop(&self.audio_engine);
    }

    /// Reserves an in-flight native file dialog slot and returns `(dialog_gen, screen_gen)`.
    /// Returns `None` if a native file dialog is already open.
    pub(crate) fn begin_file_dialog(&mut self) -> Option<(u64, u64)> {
        if self.file_dialog_in_flight {
            return None;
        }
        self.file_dialog_in_flight = true;
        self.file_dialog_generation = self.file_dialog_generation.wrapping_add(1);
        Some((self.file_dialog_generation, self.router.screen_generation))
    }

    /// Releases the in-flight native file dialog slot if `dialog_gen` is still current.
    pub(crate) fn finish_file_dialog(&mut self, dialog_gen: u64) {
        if self.file_dialog_generation == dialog_gen {
            self.file_dialog_in_flight = false;
        }
    }

    /// Opens a native GPUI file dialog to pick `.zip` song archives and imports them into `songs_dir`.
    pub fn prompt_and_import_songs_zip(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.router.current_screen,
            Screen::SongSelectPlay(_) | Screen::SongSelectEditor(_)
        ) {
            return;
        }
        let Some((dialog_gen, screen_gen)) = self.begin_file_dialog() else {
            return;
        };

        let paths_rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import Song Package ZIP".into()),
        });

        cx.spawn(async move |this, cx| {
            let selected = match paths_rx.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => Some(paths),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_file_dialog(dialog_gen);
                if this.router.screen_generation != screen_gen {
                    return;
                }
                if !matches!(
                    this.router.current_screen,
                    Screen::SongSelectPlay(_) | Screen::SongSelectEditor(_)
                ) {
                    return;
                }
                let Some(paths) = selected else {
                    return;
                };
                let _ = this.router.import_songs_from_zips(&paths);
                this.sync_song_select_preview();
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts gameplay with the given song entry.
    pub fn start_gameplay_for_song(&mut self, song: &SongLibraryEntry, cx: &mut Context<Self>) {
        self.stop_song_select_preview();
        let chart = song.chart.clone();
        self.current_song_title = chart.metadata.title.clone();
        self.current_artist = chart.metadata.artist.clone();
        self.current_difficulty = chart.metadata.difficulty_name.clone();
        self.current_level = chart.metadata.difficulty_level;
        self.current_jacket = chart.metadata.jacket_file.clone();
        self.current_chart_id = Some(song.chart_id.clone());
        self.held_lanes.clear();
        self.recorded_hit_offsets.clear();
        self.editor_return_context = None;
        self.simulation_base_time_ms = 0.0;

        self.router.goto_gameplay(chart);
        self.apply_audio_settings();

        // Load audio
        if song.audio_file_path.exists() {
            if let Ok(decoded) = AudioDecoderDispatcher::decode_file(&song.audio_file_path) {
                if let Ok(buffer) = AudioBuffer::from_decoded(decoded) {
                    self.audio_engine.load_song(Arc::new(buffer));
                    self.audio_engine.seek(0.0);
                    self.audio_engine.play();
                }
            }
        }

        self.simulation_start_instant = Some(std::time::Instant::now());
        self.current_time_ms = 0.0;
        cx.notify();
    }

    /// Stops playback and resets rate/volume/offsets when leaving the Editor.
    pub fn leave_editor_audio_cleanup(&mut self) {
        self.audio_engine.stop();
        self.audio_engine.set_playback_rate(1.0);
        self.audio_engine.set_master_volume(self.router.settings.master_volume);
        self.audio_engine.set_song_volume(self.router.settings.bgm_volume);
        self.audio_engine.set_sfx_volume(self.router.settings.hitsound_volume);
        self.audio_engine.set_offsets(
            self.router.settings.global_audio_offset_ms,
            0.0,
            self.router.settings.visual_offset_ms,
        );
        self.editor_last_tick = None;
        self.editor_prev_playhead_ms = None;
    }

    /// Opens a `SongLibraryEntry` in the DAW editor with decoded audio and waveform.
    pub fn open_song_in_editor(&mut self, song: &SongLibraryEntry, cx: &mut Context<Self>) {
        self.stop_song_select_preview();
        self.leave_editor_audio_cleanup();
        self.editor_return_context = None;
        self.editor_pending_action = None;

        let source_path = if song.chart_file_path.exists() {
            Some(song.chart_file_path.clone())
        } else {
            probe_chart_source_path(&song.dir_path, &song.chart)
        };
        let (audio_buf, waveform, audio_err) = load_audio_and_waveform(&song.audio_file_path);

        if let Some(ref buf) = audio_buf {
            self.audio_engine.load_song(Arc::clone(buf));
            self.audio_engine.seek(0.0);
            self.editor_audio_buffer = Some(Arc::clone(buf));
        } else {
            self.audio_engine.unload_song();
            self.editor_audio_buffer = None;
        }

        self.router.goto_editor_with_song(song, source_path, waveform);
        if let Screen::Editor(ref mut screen) = self.router.current_screen {
            if let Some(err) = audio_err {
                screen.status_message = format!("Opened without audio ({})", err);
            } else {
                screen.status_message = format!("Loaded {}", song.chart.metadata.title);
            }
        }
        self.apply_audio_settings();
        cx.notify();
    }

    /// Opens a chart JSON file from disk (via FileDialog or `--editor` CLI) into the DAW editor.
    pub fn open_chart_file_in_editor(&mut self, path: &Path, cx: &mut Context<AppView>) {
        self.stop_song_select_preview();
        let loaded = if let Some(resolved) = self.router.catalog.find_chart_by_path(path).cloned() {
            let mut state = EditorState::new(resolved.chart);
            state.source_path = Some(path.to_path_buf());
            state.audio_path = Some(resolved.audio_path);
            Ok(state)
        } else {
            EditorState::load_from_file(path)
        };

        match loaded {
            Ok(mut state) => {
                self.leave_editor_audio_cleanup();
                self.editor_return_context = None;
                self.editor_pending_action = None;

                let audio_path = state.audio_path.clone().unwrap_or_else(|| {
                    path.parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&state.chart.metadata.audio_file)
                });
                let (audio_buf, waveform, audio_err) = load_audio_and_waveform(&audio_path);
                state.waveform_track = waveform;
                state.audio_path = if audio_buf.is_some() {
                    Some(audio_path)
                } else {
                    None
                };

                if let Some(ref buf) = audio_buf {
                    self.audio_engine.load_song(Arc::clone(buf));
                    self.audio_engine.seek(0.0);
                    self.editor_audio_buffer = Some(Arc::clone(buf));
                } else {
                    self.audio_engine.unload_song();
                    self.editor_audio_buffer = None;
                }

                let title = state.chart.metadata.title.clone();
                let mut screen = EditorScreen::new(state);
                screen.reset_transient_view_state();
                if let Some(err) = audio_err {
                    screen.status_message = format!("Opened {} without audio ({})", title, err);
                } else {
                    screen.status_message = format!("Opened {}", path.display());
                }
                self.router.set_screen(Screen::Editor(screen));
                self.apply_audio_settings();
                cx.notify();
            }
            Err(err) => {
                if let Screen::Editor(ref mut screen) = self.router.current_screen {
                    screen.status_message = format!("Open failed: {}", err);
                } else {
                    let msg = format!("Failed to open {}: {}", path.display(), err);
                    self.audio_engine.unload_song();
                    self.editor_audio_buffer = None;
                    self.router
                        .set_screen(Screen::Editor(fallback_empty_editor_state(msg)));
                }
                cx.notify();
            }
        }
    }

    /// Snapshots Editor state and launches in-memory Test Play from cursor or start.
    pub fn launch_editor_test_play(&mut self, from_cursor: bool, cx: &mut Context<Self>) {
        let prev_screen = std::mem::replace(&mut self.router.current_screen, Screen::Title);
        let Screen::Editor(mut editor_screen) = prev_screen else {
            self.router.current_screen = prev_screen;
            return;
        };

        editor_screen.editor_state.is_playing = false;
        editor_screen.unsaved_prompt_open = false;
        let (sim_state, start_time_ms) = editor_screen.editor_state.start_test_play(from_cursor);

        self.leave_editor_audio_cleanup();

        let meta = &sim_state.chart.metadata;
        self.current_song_title = meta.title.clone();
        self.current_artist = meta.artist.clone();
        self.current_difficulty = meta.difficulty_name.clone();
        self.current_level = meta.difficulty_level;
        self.current_jacket = meta.jacket_file.clone();

        let audio_buf = self.editor_audio_buffer.clone();
        self.editor_return_context = Some(EditorReturnContext {
            editor_screen,
            audio_buffer: audio_buf.clone(),
        });

        self.start_test_play_gameplay(sim_state, start_time_ms, audio_buf, cx);
    }

    /// Restarts Test Play from the preserved edited Chart and audio buffer.
    pub fn restart_editor_test_play(&mut self, cx: &mut Context<Self>) {
        let Some((sim_state, start_time_ms, audio_buf)) =
            self.editor_return_context.as_ref().map(|ctx| {
                let (s, t) = ctx.editor_screen.editor_state.start_test_play(true);
                (s, t, ctx.audio_buffer.clone())
            })
        else {
            return;
        };
        self.audio_engine.stop();
        self.start_test_play_gameplay(sim_state, start_time_ms, audio_buf, cx);
    }

    fn start_test_play_gameplay(
        &mut self,
        sim_state: VerticalLaneState,
        start_time_ms: f64,
        audio_buf: Option<Arc<AudioBuffer>>,
        cx: &mut Context<Self>,
    ) {
        let lane_count = sim_state.lane_count;
        let mut gameplay_screen = GameplayScreen::new(
            sim_state,
            600.0,
            720.0,
            self.router.settings.hi_speed,
        );
        if lane_count == 7 {
            gameplay_screen.highway_layout.key_bindings = self.router.settings.key_bindings_7k.clone();
        } else {
            gameplay_screen.highway_layout.key_bindings = self.router.settings.key_bindings_4k.clone();
        }

        self.held_lanes.clear();
        self.recorded_hit_offsets.clear();
        self.router.set_screen(Screen::Gameplay(gameplay_screen));
        self.apply_audio_settings();
        self.audio_engine.set_playback_rate(1.0);
        self.simulation_base_time_ms = start_time_ms;
        self.current_time_ms = start_time_ms;

        if let Some(buf) = audio_buf {
            self.audio_engine.load_song(buf);
            self.audio_engine.seek(start_time_ms);
            self.audio_engine.play();
        } else {
            self.audio_engine.unload_song();
        }

        self.simulation_start_instant = Some(std::time::Instant::now());
        cx.notify();
    }

    /// Restores the preserved EditorScreen and audio state after exiting Test Play or Results.
    pub fn return_from_test_play_to_editor(&mut self, cx: &mut Context<Self>) {
        self.audio_engine.stop();
        self.audio_engine.set_playback_rate(1.0);
        self.simulation_start_instant = None;
        self.simulation_base_time_ms = 0.0;
        self.held_lanes.clear();
        self.recorded_hit_offsets.clear();

        let Some(ctx) = self.editor_return_context.take() else {
            self.router.goto_song_select_editor();
            cx.notify();
            return;
        };

        let cursor_ms = ctx.editor_screen.editor_state.cursor_time_ms;
        self.editor_audio_buffer = ctx.audio_buffer.clone();
        if let Some(buf) = ctx.audio_buffer {
            self.audio_engine.load_song(buf);
            self.audio_engine.seek(cursor_ms);
        } else {
            self.audio_engine.unload_song();
        }

        self.router.set_screen(Screen::Editor(ctx.editor_screen));
        self.apply_audio_settings();
        cx.notify();
    }

    /// Handles keyboard press events across all active screens.
    pub fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key_str = event.keystroke.key.as_str();

        // Settings overlay intercepts all input when open.
        if self.router.settings_overlay.is_some() {
            if let Some(ref mut overlay) = self.router.settings_overlay {
                if overlay.awaiting_key_rebind.is_some() {
                    overlay.apply_key_rebind(key_str);
                    self.router.settings = overlay.config.clone();
                    cx.notify();
                    return;
                }
                if key_str == "left" || key_str == "ArrowLeft" {
                    overlay.config.hi_speed = (overlay.config.hi_speed - 0.1).max(0.5);
                    self.router.settings.hi_speed = overlay.config.hi_speed;
                    cx.notify();
                    return;
                }
                if key_str == "right" || key_str == "ArrowRight" {
                    overlay.config.hi_speed = (overlay.config.hi_speed + 0.1).min(8.0);
                    self.router.settings.hi_speed = overlay.config.hi_speed;
                    cx.notify();
                    return;
                }
            }
            if key_str == "escape" {
                self.router.close_settings_overlay();
                self.apply_audio_settings();
                cx.notify();
            }
            return;
        }

        match self.router.current_screen {
            // --- Title Screen ---
            Screen::Title => {
                const MENU_COUNT: usize = 4;
                if key_str == "down" || key_str == "ArrowDown" {
                    self.router.title_menu_index = (self.router.title_menu_index + 1) % MENU_COUNT;
                    cx.notify();
                } else if key_str == "up" || key_str == "ArrowUp" {
                    self.router.title_menu_index = if self.router.title_menu_index == 0 {
                        MENU_COUNT - 1
                    } else {
                        self.router.title_menu_index - 1
                    };
                    cx.notify();
                } else if key_str == "enter" || key_str == "space" {
                    match self.router.title_menu_index {
                        0 => {
                            self.router.goto_song_select_play();
                            self.sync_song_select_preview();
                            cx.notify();
                        }
                        1 => {
                            self.router.goto_song_select_editor();
                            self.sync_song_select_preview();
                            cx.notify();
                        }
                        2 => { self.router.open_settings_overlay(); cx.notify(); }
                        3 => { cx.quit(); }
                        _ => {}
                    }
                } else if key_str == "escape" {
                    cx.quit();
                }
            }
            // --- Gameplay Song Select ---
            Screen::SongSelectPlay(ref mut screen) => {
                if key_str == "down" || key_str == "ArrowDown" {
                    screen.select_next_song();
                    self.preview_controller
                        .sync_for_screen(screen, &self.audio_engine);
                    cx.notify();
                } else if key_str == "up" || key_str == "ArrowUp" {
                    screen.select_prev_song();
                    self.preview_controller
                        .sync_for_screen(screen, &self.audio_engine);
                    cx.notify();
                } else if key_str == "enter" || key_str == "space" {
                    let song_opt = screen.selected_song().cloned();
                    if let Some(song) = song_opt {
                        self.start_gameplay_for_song(&song, cx);
                    }
                } else if key_str == "escape" {
                    self.stop_song_select_preview();
                    self.router.goto_title();
                    cx.notify();
                } else if key_str.eq_ignore_ascii_case("s") {
                    self.router.open_settings_overlay();
                    cx.notify();
                }
            }
            // --- Editor Song Select ---
            Screen::SongSelectEditor(ref mut screen) => {
                if key_str == "down" || key_str == "ArrowDown" {
                    screen.select_next_song();
                    self.preview_controller
                        .sync_for_screen(screen, &self.audio_engine);
                    cx.notify();
                } else if key_str == "up" || key_str == "ArrowUp" {
                    screen.select_prev_song();
                    self.preview_controller
                        .sync_for_screen(screen, &self.audio_engine);
                    cx.notify();
                } else if key_str == "enter" || key_str == "space" {
                    let song_opt = screen.selected_song().cloned();
                    if let Some(song) = song_opt {
                        self.open_song_in_editor(&song, cx);
                    }
                } else if key_str == "escape" {
                    self.stop_song_select_preview();
                    self.router.goto_title();
                    cx.notify();
                }
            }
            Screen::Gameplay(ref mut screen) => {
                if key_str == "escape" {
                    screen.toggle_pause();
                    if screen.is_paused {
                        self.audio_engine.pause();
                    } else {
                        self.audio_engine.play();
                    }
                    cx.notify();
                    return;
                }

                if screen.is_paused {
                    if key_str == "up" || key_str == "ArrowUp" {
                        screen.pause_modal.select_prev();
                        cx.notify();
                    } else if key_str == "down" || key_str == "ArrowDown" {
                        screen.pause_modal.select_next();
                        cx.notify();
                    } else if key_str == "enter" {
                        match screen.pause_modal.selected_option_index {
                            0 => {
                                // Resume
                                screen.toggle_pause();
                                self.audio_engine.play();
                                cx.notify();
                            }
                            1 => {
                                // Restart
                                if self.editor_return_context.is_some() {
                                    self.restart_editor_test_play(cx);
                                } else {
                                    screen.is_paused = false;
                                    screen.pause_modal.is_open = false;
                                    let chart = screen.state.chart.clone();
                                    self.router.goto_gameplay(chart);
                                    self.apply_audio_settings();
                                    self.audio_engine.seek(0.0);
                                    self.audio_engine.play();
                                    self.simulation_start_instant = Some(std::time::Instant::now());
                                    self.simulation_base_time_ms = 0.0;
                                    self.current_time_ms = 0.0;
                                    self.held_lanes.clear();
                                    self.recorded_hit_offsets.clear();
                                    cx.notify();
                                }
                            }
                            2 => {
                                // Settings overlay
                                self.router.open_settings_overlay();
                                cx.notify();
                            }
                            3 => {
                                // Exit to Editor (if Test Play) or Song Select
                                if self.editor_return_context.is_some() {
                                    self.return_from_test_play_to_editor(cx);
                                } else {
                                    self.audio_engine.stop();
                                    self.router.goto_song_select_play();
                                    cx.notify();
                                }
                            }
                            _ => {}
                        }
                    }
                } else {
                    // Active gameplay key input
                    if let Some(res) = screen.handle_key_input(key_str, true, self.current_time_ms) {
                        self.recorded_hit_offsets.push(res.offset_ms);
                        self.audio_engine.play_hitsound(0);
                    }
                    if let Some(lane) = screen.highway_layout.key_bindings.iter().position(|k| k.eq_ignore_ascii_case(key_str)) {
                        self.held_lanes.insert(lane as u32);
                    }
                    cx.notify();
                }
            }
            Screen::Results(_) => {
                if key_str == "enter" || key_str.eq_ignore_ascii_case("r") {
                    if self.editor_return_context.is_some() {
                        self.restart_editor_test_play(cx);
                    } else if let Some(song) = self
                        .current_chart_id
                        .as_ref()
                        .and_then(|cid| self.router.songs.iter().find(|s| &s.chart_id == cid))
                        .or_else(|| {
                            self.router
                                .songs
                                .iter()
                                .find(|s| s.chart.metadata.title == self.current_song_title)
                        })
                        .cloned()
                    {
                        self.start_gameplay_for_song(&song, cx);
                    } else {
                        self.router.goto_song_select_play();
                        cx.notify();
                    }
                } else if key_str == "escape" || key_str == "backspace" {
                    if self.editor_return_context.is_some() {
                        self.return_from_test_play_to_editor(cx);
                    } else {
                        self.router.goto_song_select_play();
                        cx.notify();
                    }
                }
            }
            Screen::Editor(_) => {
                handle_editor_key_down(self, event, window, cx);
            }
        }
    }

    /// Handles keyboard release events.
    pub fn handle_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key_str = event.keystroke.key.as_str();

        if let Screen::Gameplay(ref mut screen) = self.router.current_screen {
            if !screen.is_paused {
                screen.handle_key_input(key_str, false, self.current_time_ms);
                if let Some(lane) = screen.highway_layout.key_bindings.iter().position(|k| k.eq_ignore_ascii_case(key_str)) {
                    self.held_lanes.remove(&(lane as u32));
                }
                cx.notify();
            }
        }
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_song_select_preview();

        let root = div()
            .id("app_root")
            .size_full()
            .bg(rgb(0x0d0f17))
            .text_color(rgb(0xffffff))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                this.handle_key_up(event, window, cx);
            }));

        let is_test_play = self.editor_return_context.is_some();
        let preview_pending = self.preview_controller.is_pending_delay();

        // Render the background screen content.
        let with_screen = match self.router.current_screen {
            Screen::Title => {
                root.child(render_title(self.router.title_menu_index, cx))
            }
            Screen::SongSelectPlay(ref screen) => {
                if preview_pending {
                    window.request_animation_frame();
                }
                root.child(render_song_select_play(
                    screen,
                    &self.songs_dir,
                    preview_pending,
                    cx,
                ))
            }
            Screen::SongSelectEditor(ref screen) => {
                if preview_pending {
                    window.request_animation_frame();
                }
                root.child(render_song_select_editor(
                    screen,
                    &self.songs_dir,
                    preview_pending,
                    cx,
                ))
            }
            Screen::Gameplay(ref mut screen) => {
                // High-framerate animation loop
                window.request_animation_frame();

                let (gameplay_time_ms, visual_time_ms) = if self.audio_engine.is_playing() {
                    (
                        self.audio_engine.gameplay_time_ms(),
                        self.audio_engine.visual_time_ms(),
                    )
                } else if screen.is_paused {
                    if self.audio_engine.raw_time_ms() > 0.0 {
                        (
                            self.audio_engine.gameplay_time_ms(),
                            self.audio_engine.visual_time_ms(),
                        )
                    } else {
                        (
                            self.current_time_ms,
                            self.current_time_ms + self.router.settings.visual_offset_ms,
                        )
                    }
                } else if let Some(start) = self.simulation_start_instant {
                    let sim_raw_ms =
                        self.simulation_base_time_ms + start.elapsed().as_secs_f64() * 1000.0;
                    let sim_gameplay_ms = sim_raw_ms
                        + self.router.settings.global_audio_offset_ms
                        + screen.state.chart.metadata.song_offset_ms;
                    let sim_visual_ms = sim_gameplay_ms + self.router.settings.visual_offset_ms;
                    (sim_gameplay_ms, sim_visual_ms)
                } else {
                    (0.0, 0.0)
                };
                self.current_time_ms = gameplay_time_ms;

                // Advance simulation using gameplay judgment time
                let new_judgments = screen.update(gameplay_time_ms);
                for j in new_judgments {
                    self.recorded_hit_offsets.push(j.offset_ms);
                }

                // Check finish transition
                if screen.is_finished() {
                    let summary = screen.state.score_tracker.summary();
                    let results = ResultsScreen::new(
                        &self.current_song_title,
                        &self.current_artist,
                        &self.current_difficulty,
                        self.current_level,
                        &self.current_jacket,
                        summary,
                        &self.recorded_hit_offsets,
                    );
                    self.audio_engine.stop();
                    self.router.goto_results(results);
                    cx.notify();
                    return root.child(div().size_full().bg(rgb(0x0d0f17)));
                }

                root.child(render_gameplay(
                    screen,
                    visual_time_ms,
                    &self.held_lanes,
                    is_test_play,
                    cx,
                ))
            }
            Screen::Results(ref screen) => {
                root.child(render_results(screen, is_test_play, cx))
            }
            Screen::Editor(ref mut screen) => {
                if screen.editor_state.is_playing {
                    window.request_animation_frame();
                    let prev_ms = self
                        .editor_prev_playhead_ms
                        .unwrap_or(screen.editor_state.cursor_time_ms);

                    if self.editor_audio_buffer.is_some() {
                        if self.audio_engine.is_playing() {
                            screen.editor_state.cursor_time_ms = self.audio_engine.raw_time_ms();
                        } else {
                            screen.editor_state.cursor_time_ms = self.audio_engine.raw_time_ms();
                            screen.editor_state.is_playing = false;
                            screen.status_message = "Playback finished".to_string();
                            self.editor_last_tick = None;
                        }
                    } else {
                        let now = std::time::Instant::now();
                        if let Some(last) = self.editor_last_tick {
                            let dt_ms = now.duration_since(last).as_secs_f64() * 1000.0;
                            screen.editor_state.cursor_time_ms +=
                                dt_ms * screen.editor_state.playback_rate as f64;
                        }
                        self.editor_last_tick = Some(now);

                        if let Some(max_end) = screen
                            .editor_state
                            .chart
                            .notes
                            .iter()
                            .map(|n| n.end_time_ms())
                            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                        {
                            if screen.editor_state.cursor_time_ms >= max_end + 2000.0 {
                                screen.editor_state.is_playing = false;
                                screen.status_message = "Playback finished".to_string();
                                self.editor_last_tick = None;
                            }
                        }
                    }

                    let curr_ms = screen.editor_state.cursor_time_ms;
                    for sound_id in screen.collect_hitsounds_in_window(prev_ms, curr_ms) {
                        self.audio_engine.play_hitsound(sound_id);
                    }
                    self.editor_prev_playhead_ms = Some(curr_ms);

                    if screen.follow_playhead && screen.editor_state.is_playing {
                        let vp = window.viewport_size();
                        let metrics = crate::ui::screens::editor::EditorLayoutMetrics::compute(
                            vp.width.into(),
                            vp.height.into(),
                            screen.lane_count(),
                            screen.inspector_open,
                            screen.show_waveform,
                        );
                        screen
                            .viewport
                            .ensure_cursor_visible(curr_ms, metrics.lanes_rect.width);
                    }
                } else {
                    self.editor_last_tick = None;
                    self.editor_prev_playhead_ms = None;
                }

                root.child(render_editor(
                    screen,
                    &self.router.settings,
                    self.editor_pending_action,
                    window,
                    cx,
                ))
            }
        };

        // Compose settings overlay on top of the background screen.
        if let Some(ref overlay) = self.router.settings_overlay {
            with_screen.child(render_settings_overlay(overlay, cx))
        } else {
            with_screen
        }
    }
}

/// Renders the Title screen with menu selection.
fn render_title(menu_index: usize, cx: &mut Context<AppView>) -> impl IntoElement {
    let menu_items: &[(&str, &str)] = &[
        ("▶", "PLAY"),
        ("✎", "EDITOR"),
        ("⚙", "SETTINGS"),
        ("✕", "QUIT"),
    ];

    div()
        .id("title_root")
        .size_full()
        .flex()
        .flex_col()
        .justify_between()
        .p_8()
        .child(
            // Top spacer + version tag
            div()
                .flex()
                .justify_end()
                .text_xs()
                .text_color(rgb(0x445566))
                .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
        )
        .child(
            // Center: Logo + Menu
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_8()
                .child(
                    // Game Title Logo
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_color(rgb(0x00f0ff))
                                .text_2xl()
                                .child("EVEN MORE MUSIC GAMES"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x4a6a8a))
                                .child("— EMMG —"),
                        ),
                )
                .child(
                    // Menu Items
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .w(px(320.0))
                        .children(menu_items.iter().enumerate().map(|(idx, (icon, label))| {
                            let is_sel = idx == menu_index;
                            let bg_col = if is_sel { rgb(0x00f0ff) } else { rgb(0x131722) };
                            let text_col = if is_sel { rgb(0x000000) } else { rgb(0xaabbcc) };
                            let border_col = if is_sel { rgb(0x00f0ff) } else { rgb(0x1e2e3e) };

                            let icon_str = *icon;
                            let label_str = *label;
                            div()
                                .h(px(52.0))
                                .px_6()
                                .rounded_md()
                                .bg(bg_col)
                                .border_1()
                                .border_color(border_col)
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_4()
                                .text_color(text_col)
                                .text_base()
                                .child(
                                    div()
                                        .w(px(24.0))
                                        .flex()
                                        .justify_center()
                                        .child(icon_str),
                                )
                                .child(label_str)
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    match idx {
                                        0 => {
                                            this.router.goto_song_select_play();
                                            this.sync_song_select_preview();
                                            cx.notify();
                                        }
                                        1 => {
                                            this.router.goto_song_select_editor();
                                            this.sync_song_select_preview();
                                            cx.notify();
                                        }
                                        2 => { this.router.open_settings_overlay(); cx.notify(); }
                                        3 => { cx.quit(); }
                                        _ => {}
                                    }
                                }))
                        })),
                ),
        )
        .child(
            // Bottom: Key Hints
            div()
                .flex()
                .flex_row()
                .justify_center()
                .text_xs()
                .text_color(rgb(0x445566))
                .child("[↑ / ↓] Select   [ENTER] Confirm   [ESC] Quit"),
        )
}

/// Shared song list rendering used by both Play and Editor song select screens.
fn render_song_list(
    screen: &SongSelectScreen,
    screen_variant: &'static str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .w(px(460.0))
        .flex()
        .flex_col()
        .gap_2()
        .overflow_hidden()
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x00f0ff))
                .child(format!("SONG LIBRARY ({} TRACKS)", screen.songs.len())),
        )
        .children(screen.songs.iter().enumerate().map(move |(idx, song)| {
            let is_selected = idx == screen.selected_index;
            let bg_col = if is_selected { rgb(0x1a233a) } else { rgb(0x12151f) };
            let border_col = if is_selected { rgb(0x00f0ff) } else { rgb(0x222838) };
            let variant = screen_variant;

            div()
                .p_3()
                .rounded_md()
                .bg(bg_col)
                .border_1()
                .border_color(border_col)
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_base()
                                .text_color(if is_selected { rgb(0xffffff) } else { rgb(0xcccccc) })
                                .child(song.chart.metadata.title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x8899aa))
                                .child(format!("{} • {} BPM", song.chart.metadata.artist, song.chart.metadata.bpm)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x00f0ff))
                                .text_color(rgb(0x000000))
                                .text_xs()
                                .child(song.chart.metadata.mode.clone()),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x2d3748))
                                .text_xs()
                                .child(format!("LV {}", song.chart.metadata.difficulty_level)),
                        ),
                )
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    match variant {
                        "play" => {
                            if let Screen::SongSelectPlay(ref mut s) = this.router.current_screen {
                                s.select_index(idx);
                            }
                        }
                        "editor" => {
                            if let Screen::SongSelectEditor(ref mut s) = this.router.current_screen {
                                s.select_index(idx);
                            }
                        }
                        _ => {}
                    }
                    this.sync_song_select_preview();
                    cx.notify();
                }))
        }))
}

/// Renders the Gameplay Song Select screen.
fn render_song_select_play(
    screen: &SongSelectScreen,
    songs_dir: &Path,
    preview_pending: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let selected_song = screen.selected_song();

    div()
        .size_full()
        .flex()
        .flex_col()
        .p_6()
        .justify_between()
        .child(
            // Header
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .pb_4()
                .border_b_1()
                .border_color(rgba(0x00f0ff33))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_2xl()
                                .text_color(rgb(0x00f0ff))
                                .child("SELECT TRACK"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(0x8899aa))
                                        .child("Choose a song to play"),
                                )
                                .when_some(screen.import_status.as_ref(), |el, (msg, is_err)| {
                                    el.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(if *is_err {
                                                rgb(0x3a1824)
                                            } else {
                                                rgb(0x132f28)
                                            })
                                            .text_xs()
                                            .text_color(if *is_err {
                                                rgb(0xff6680)
                                            } else {
                                                rgb(0x00ff99)
                                            })
                                            .child(msg.clone()),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .id("play_import_songs_btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1a233a))
                                .border_1()
                                .border_color(rgb(0x00f0ff))
                                .text_sm()
                                .child("IMPORT SONGS")
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.prompt_and_import_songs_zip(cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("play_settings_btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1a233a))
                                .border_1()
                                .border_color(rgb(0x00f0ff))
                                .text_sm()
                                .child("SETTINGS (S)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.router.open_settings_overlay();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("play_back_title_btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1a233a))
                                .border_1()
                                .border_color(rgb(0x8899aa))
                                .text_sm()
                                .child("← TITLE (ESC)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.stop_song_select_preview();
                                    this.router.goto_title();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            // Main Body: Left Carousel + Right Details
            div()
                .flex()
                .flex_row()
                .flex_1()
                .py_4()
                .gap_6()
                .child(render_song_list(screen, "play", cx))
                .child(
                    // Right: Detailed Info & Big Play Button
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x222838))
                        .child(
                            if let Some(song) = selected_song {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(
                                        div()
                                            .size(px(200.0))
                                            .rounded_lg()
                                            .bg(rgb(0x1e2436))
                                            .border_2()
                                            .border_color(rgb(0x00f0ff))
                                            .flex()
                                            .justify_center()
                                            .items_center()
                                            .text_2xl()
                                            .text_color(rgb(0x00f0ff))
                                            .child("♫ JACKET"),
                                    )
                                    .child(
                                        div()
                                            .text_2xl()
                                            .text_color(rgb(0xffffff))
                                            .child(song.chart.metadata.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("Artist: {}", song.chart.metadata.artist)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("Difficulty: {} (Level {})", song.chart.metadata.difficulty_name, song.chart.metadata.difficulty_level)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("BPM: {} • Total Notes: {}", song.chart.metadata.bpm, song.chart.notes.len())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if screen.preview_is_playing {
                                                rgb(0x00f0ff)
                                            } else {
                                                rgb(0x667788)
                                            })
                                            .child(if screen.preview_is_playing {
                                                "♪ PREVIEW PLAYING"
                                            } else if preview_pending {
                                                "♪ PREVIEW..."
                                            } else {
                                                "♪ PREVIEW UNAVAILABLE"
                                            }),
                                    )
                            } else {
                                div().child(format!(
                                    "No songs found in {}",
                                    songs_dir.display()
                                ))
                            },
                        )
                        .child(
                            // Big PLAY Button
                            div()
                                .h(px(56.0))
                                .rounded_md()
                                .bg(rgb(0x00f0ff))
                                .text_color(rgb(0x000000))
                                .text_xl()
                                .flex()
                                .justify_center()
                                .items_center()
                                .child("▶ PLAY TRACK (ENTER)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Screen::SongSelectPlay(ref s) = this.router.current_screen {
                                        if let Some(song) = s.selected_song().cloned() {
                                            this.start_gameplay_for_song(&song, cx);
                                        }
                                    }
                                })),
                        ),
                ),
        )
        .child(
            // Footer Help Bar
            div()
                .flex()
                .text_xs()
                .text_color(rgb(0x667788))
                .child("[↑ / ↓] Change Track   [ENTER] Play   [S] Settings   [ESC] Back to Title"),
        )
}

/// Renders the Editor Song Select screen.
fn render_song_select_editor(
    screen: &SongSelectScreen,
    songs_dir: &Path,
    preview_pending: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let selected_song = screen.selected_song();

    div()
        .size_full()
        .flex()
        .flex_col()
        .p_6()
        .justify_between()
        .child(
            // Header
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .pb_4()
                .border_b_1()
                .border_color(rgba(0xff007f33))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_2xl()
                                .text_color(rgb(0xff007f))
                                .child("SELECT CHART TO EDIT"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(0x8899aa))
                                        .child("Choose a chart to open in the editor"),
                                )
                                .when_some(screen.import_status.as_ref(), |el, (msg, is_err)| {
                                    el.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(if *is_err {
                                                rgb(0x3a1824)
                                            } else {
                                                rgb(0x132f28)
                                            })
                                            .text_xs()
                                            .text_color(if *is_err {
                                                rgb(0xff6680)
                                            } else {
                                                rgb(0x00ff99)
                                            })
                                            .child(msg.clone()),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .id("editor_import_songs_btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1a233a))
                                .border_1()
                                .border_color(rgb(0xff007f))
                                .text_sm()
                                .child("IMPORT SONGS")
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.prompt_and_import_songs_zip(cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("editor_back_title_btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1a233a))
                                .border_1()
                                .border_color(rgb(0x8899aa))
                                .text_sm()
                                .child("← TITLE (ESC)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.stop_song_select_preview();
                                    this.router.goto_title();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            // Main Body
            div()
                .flex()
                .flex_row()
                .flex_1()
                .py_4()
                .gap_6()
                .child(render_song_list(screen, "editor", cx))
                .child(
                    // Right: Details & Open Editor Button
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x222838))
                        .child(
                            if let Some(song) = selected_song {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(
                                        div()
                                            .size(px(200.0))
                                            .rounded_lg()
                                            .bg(rgb(0x1e2436))
                                            .border_2()
                                            .border_color(rgb(0xff007f))
                                            .flex()
                                            .justify_center()
                                            .items_center()
                                            .text_2xl()
                                            .text_color(rgb(0xff007f))
                                            .child("♪ JACKET"),
                                    )
                                    .child(
                                        div()
                                            .text_2xl()
                                            .text_color(rgb(0xffffff))
                                            .child(song.chart.metadata.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("Artist: {}", song.chart.metadata.artist)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("Mode: {} • BPM: {}", song.chart.metadata.mode, song.chart.metadata.bpm)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(0x8899aa))
                                            .child(format!("Notes: {}", song.chart.notes.len())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if screen.preview_is_playing {
                                                rgb(0xff007f)
                                            } else {
                                                rgb(0x667788)
                                            })
                                            .child(if screen.preview_is_playing {
                                                "♪ PREVIEW PLAYING"
                                            } else if preview_pending {
                                                "♪ PREVIEW..."
                                            } else {
                                                "♪ PREVIEW UNAVAILABLE"
                                            }),
                                    )
                            } else {
                                div().child(format!(
                                    "No songs found in {}",
                                    songs_dir.display()
                                ))
                            },
                        )
                        .child(
                            // Open in Editor Button
                            div()
                                .h(px(56.0))
                                .rounded_md()
                                .bg(rgb(0xff007f))
                                .text_color(rgb(0xffffff))
                                .text_xl()
                                .flex()
                                .justify_center()
                                .items_center()
                                .child("✎ OPEN IN EDITOR (ENTER)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    let song_opt = if let Screen::SongSelectEditor(ref s) = this.router.current_screen {
                                        s.selected_song().cloned()
                                    } else {
                                        None
                                    };
                                    if let Some(song) = song_opt {
                                        this.open_song_in_editor(&song, cx);
                                    }
                                })),
                        ),
                ),
        )
        .child(
            // Footer Help Bar
            div()
                .flex()
                .text_xs()
                .text_color(rgb(0x667788))
                .child("[↑ / ↓] Change Chart   [ENTER] Open Editor   [ESC] Back to Title"),
        )
}

/// Renders the Gameplay screen.
fn render_gameplay(
    screen: &GameplayScreen,
    current_time_ms: f64,
    held_lanes: &HashSet<u32>,
    is_test_play: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let layout = screen.highway_layout.clone();
    let notes: Vec<Note> = cull_visible_notes(&screen.state.chart.notes, current_time_ms, 1500.0)
        .into_iter()
        .cloned()
        .collect();
    let score = screen.state.score_tracker.current_score();
    let combo = screen.state.score_tracker.current_combo();
    let acc = screen.state.score_tracker.accuracy_percentage();
    let is_paused = screen.is_paused;
    let pause_modal = screen.pause_modal.clone();
    let splashes = screen.splash_animations.clone();
    let held_lanes_clone = held_lanes.clone();
    let hit_note_ids = screen.hit_note_ids.clone();
    let mut active_hold_ids: HashSet<u64> = HashSet::new();
    let mut completed_hold_ids: HashSet<u64> = HashSet::new();
    for sn in &screen.state.notes {
        match sn.hold_state {
            Some(HoldState::Holding { .. } | HoldState::GracePeriod { .. }) => {
                active_hold_ids.insert(sn.note.id);
            }
            Some(HoldState::Completed { .. }) => {
                completed_hold_ids.insert(sn.note.id);
            }
            _ => {}
        }
    }

    div()
        .id("gameplay_root")
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .justify_between()
        .p_4()
        .child(
            // Top HUD
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .px_6()
                .py_2()
                .rounded_md()
                .bg(rgba(0x00000088))
                .border_1()
                .border_color(rgba(0x00f0ff33))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child(screen.state.chart.metadata.title.clone()))
                        .child(div().text_xs().text_color(rgb(0x8899aa)).child(format!("{} • {}K Mode", screen.state.chart.metadata.artist, screen.state.lane_count))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().text_2xl().text_color(rgb(0xffffff)).child(format_score_hud(score)))
                        .child(div().text_xs().text_color(rgb(0x00f0ff)).child(format_accuracy_hud(acc))),
                )
                .child(div().flex_1()),
        )
        .child(
            // Center Canvas Highway & Right-Side Judgment Display
            div()
                .relative()
                .size_full()
                .flex_1()
                .child(
                    canvas(
                        move |_, _, _| (),
                        move |bounds, (), window, _| {
                            let total_w = layout.total_width();
                            let center_x: f32 = (bounds.left() + bounds.size.width / 2.0).into();
                            let origin_x = bounds.left() + (bounds.size.width - px(total_w)) / 2.0;

                            // Restrict the highway drawing area:
                            // 30px gap from top widget, 120px gap from bottom of canvas.
                            let highway_top = bounds.top() + px(30.0);
                            let highway_bottom = bounds.bottom() - px(120.0);
                            let highway_height: f32 = (highway_bottom - highway_top).into();

                            // Use highway_height as the effective receptor Y within the highway region.
                            // receptor_y_px from layout is the reference distance; we override it here
                            // so the receptor sits at the bottom of the restricted area.
                            let receptor_y = highway_height;

                            // Segment step for trapezoid approximation (px per horizontal slice).
                            // Smaller = smoother edges, larger = better performance.
                            let seg_step = 2.0_f32;

                            // Helper closure: absolute Y pixel position from a highway-relative y_rel.
                            // y_rel=0 is the top of the highway, y_rel=receptor_y is the bottom.
                            let abs_y = |y_rel: f32| highway_top + px(y_rel);

                            // Perspective helpers using the runtime receptor_y instead of layout's default.
                            let persp_scale = |y_rel: f32| -> f32 {
                                let t = (y_rel / receptor_y).clamp(0.0, 1.0);
                                layout.vanishing_scale + (1.0 - layout.vanishing_scale) * t
                            };
                            let lane_w = |y_rel: f32| -> f32 { layout.lane_width_px * persp_scale(y_rel) };
                            let lane_x = |lane: u32, y_rel: f32| -> f32 {
                                let w = lane_w(y_rel);
                                let total = w * layout.lane_count as f32;
                                center_x - total / 2.0 + lane as f32 * w
                            };

                            // 1. Highway Backdrop (trapezoid: narrow at top, wide at bottom)
                            {
                                let mut y_rel = 0.0_f32;
                                while y_rel < receptor_y {
                                    let seg_h = seg_step.min(receptor_y - y_rel);
                                    let w = lane_w(y_rel) * layout.lane_count as f32;
                                    let ox = center_x - w / 2.0;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(ox), abs_y(y_rel)),
                                            size(px(w), px(seg_h)),
                                        ),
                                        gpui::Rgba { r: 0.04, g: 0.05, b: 0.08, a: 0.95 },
                                    ));
                                    y_rel += seg_step;
                                }
                            }

                            // 2. Lane Dividers (angled lines via segments)
                            for lane_idx in 0..=layout.lane_count {
                                let mut y_rel = 0.0_f32;
                                while y_rel < receptor_y {
                                    let seg_h = seg_step.min(receptor_y - y_rel);
                                    let lx = lane_x(lane_idx as u32, y_rel);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(lx), abs_y(y_rel)),
                                            size(px(1.0), px(seg_h)),
                                        ),
                                        gpui::Rgba { r: 0.2, g: 0.25, b: 0.35, a: 0.5 },
                                    ));
                                    y_rel += seg_step;
                                }
                            }

                            // 3. Lane Laser Beams for pressed keys (trapezoid per lane)
                            for lane in &held_lanes_clone {
                                let col = layout.lane_color(*lane);
                                let mut y_rel = 0.0_f32;
                                while y_rel < receptor_y {
                                    let seg_h = seg_step.min(receptor_y - y_rel);
                                    let lx = lane_x(*lane, y_rel);
                                    let lw = lane_w(y_rel);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(lx), abs_y(y_rel)),
                                            size(px(lw), px(seg_h)),
                                        ),
                                        gpui::Rgba { r: col.0, g: col.1, b: col.2, a: 0.2 },
                                    ));
                                    y_rel += seg_step;
                                }
                            }

                            // Shared note / receptor geometry and overshoot fade settings.
                            let note_height = 16.0_f32;
                            let note_margin_x = 4.0_f32;
                            let past_receptor_px = 80.0_f32;
                            let max_y_rel = receptor_y + past_receptor_px;
                            let overshoot_fade = |y_rel: f32| -> f32 {
                                if y_rel <= receptor_y {
                                    1.0
                                } else {
                                    (1.0 - (y_rel - receptor_y) / past_receptor_px).clamp(0.0, 1.0)
                                }
                            };

                            // 4. Receptor Line & Keys (same shape and alignment as tap notes at receptor_y)
                            let ry = abs_y(receptor_y);
                            window.paint_quad(fill(
                                Bounds::new(point(origin_x, ry - px(2.0)), size(px(total_w), px(4.0))),
                                gpui::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.8 },
                            ));

                            let receptor_h = (note_height * persp_scale(receptor_y)).max(4.0);
                            let receptor_w = (lane_w(receptor_y) - note_margin_x * 2.0).max(2.0);
                            let receptor_top = abs_y(receptor_y - receptor_h / 2.0);
                            for lane_idx in 0..layout.lane_count {
                                let is_pressed = held_lanes_clone.contains(&(lane_idx as u32));
                                let col = layout.lane_color(lane_idx as u32);
                                let alpha = if is_pressed { 0.9 } else { 0.3 };
                                let rx = px(lane_x(lane_idx as u32, receptor_y) + note_margin_x);
                                window.paint_quad(fill(
                                    Bounds::new(point(rx, receptor_top), size(px(receptor_w), px(receptor_h))),
                                    gpui::Rgba { r: col.0, g: col.1, b: col.2, a: alpha },
                                ));
                            }

                            // 5. Notes — position and width scaled by Y for perspective; missed notes flow past receptor_y and fade out.
                            for note in &notes {
                                match note.note_type {
                                    NoteType::Tap => {
                                        if hit_note_ids.contains(&note.id) {
                                            continue;
                                        }
                                        // Recalculate note Y within the restricted highway area.
                                        let speed = layout.effective_scroll_speed();
                                        let y_rel = receptor_y - ((note.time_ms - current_time_ms) as f32 * speed);
                                        let nw = lane_w(y_rel) - note_margin_x * 2.0;
                                        let nh = (note_height * persp_scale(y_rel)).max(4.0);
                                        let nx = px(lane_x(note.lane, y_rel) + note_margin_x);
                                        let ny = abs_y(y_rel - nh / 2.0);
                                        // Skip notes outside the visible highway + overshoot area
                                        if y_rel < -nh || y_rel > max_y_rel { continue; }
                                        let fade = overshoot_fade(y_rel);
                                        let tap = layout.prepare_tap_note(note, current_time_ms, 0.0);
                                        window.paint_quad(fill(
                                            Bounds::new(point(nx, ny), size(px(nw.max(2.0)), px(nh))),
                                            gpui::Rgba { r: tap.color_rgba.0, g: tap.color_rgba.1, b: tap.color_rgba.2, a: 0.95 * fade },
                                        ));
                                    }
                                    NoteType::Hold { duration_ms } => {
                                        if completed_hold_ids.contains(&note.id) {
                                            continue;
                                        }
                                        let is_held = active_hold_ids.contains(&note.id) && current_time_ms >= note.time_ms;
                                        let speed = layout.effective_scroll_speed();
                                        let head_y_rel = if is_held && current_time_ms >= note.time_ms {
                                            receptor_y
                                        } else {
                                            receptor_y - ((note.time_ms - current_time_ms) as f32 * speed)
                                        };
                                        let tail_y_rel = receptor_y - ((note.time_ms + duration_ms - current_time_ms) as f32 * speed);
                                        let top_y_rel = tail_y_rel; // tail = farther up
                                        let bot_y_rel = head_y_rel; // head = closer to receptor

                                        // Skip if entirely out of view (including overshoot past receptor)
                                        if bot_y_rel < 0.0 || top_y_rel > max_y_rel { continue; }

                                        let draw_top = top_y_rel.max(0.0);
                                        let draw_bot = bot_y_rel.min(max_y_rel);

                                        // Draw hold body as trapezoid segments with fade past receptor_y
                                        let hold = layout.prepare_hold_note(note, current_time_ms, 0.0, is_held, 0.0);
                                        let mut y_rel = draw_top;
                                        while y_rel < draw_bot {
                                            let seg_h = seg_step.min(draw_bot - y_rel);
                                            let hx = lane_x(note.lane, y_rel) + 6.0;
                                            let hw = (lane_w(y_rel) - 12.0).max(2.0);
                                            let fade = overshoot_fade(y_rel);
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(px(hx), abs_y(y_rel)),
                                                    size(px(hw), px(seg_h)),
                                                ),
                                                gpui::Rgba { r: hold.color_rgba.0, g: hold.color_rgba.1, b: hold.color_rgba.2, a: 0.45 * fade },
                                            ));
                                            y_rel += seg_step;
                                        }

                                        // Head Cap (clipped to highway + overshoot)
                                        if bot_y_rel >= 0.0 && bot_y_rel <= max_y_rel {
                                            let head_w = (lane_w(bot_y_rel) - note_margin_x * 2.0).max(2.0);
                                            let head_h = (12.0 * persp_scale(bot_y_rel)).max(4.0);
                                            let head_x = px(lane_x(note.lane, bot_y_rel) + note_margin_x);
                                            let fade = overshoot_fade(bot_y_rel);
                                            window.paint_quad(fill(
                                                Bounds::new(point(head_x, abs_y(bot_y_rel - head_h / 2.0)), size(px(head_w), px(head_h))),
                                                gpui::Rgba { r: hold.color_rgba.0, g: hold.color_rgba.1, b: hold.color_rgba.2, a: 0.95 * fade },
                                            ));
                                        }

                                        // Tail Cap (clipped to highway + overshoot)
                                        if top_y_rel >= 0.0 && top_y_rel <= max_y_rel {
                                            let tail_w = (lane_w(top_y_rel) - note_margin_x * 2.0).max(2.0);
                                            let tail_h = (12.0 * persp_scale(top_y_rel)).max(4.0);
                                            let tail_x = px(lane_x(note.lane, top_y_rel) + note_margin_x);
                                            let fade = overshoot_fade(top_y_rel);
                                            window.paint_quad(fill(
                                                Bounds::new(point(tail_x, abs_y(top_y_rel - tail_h / 2.0)), size(px(tail_w), px(tail_h))),
                                                gpui::Rgba { r: hold.color_rgba.0, g: hold.color_rgba.1, b: hold.color_rgba.2, a: 0.95 * fade },
                                            ));
                                        }
                                    }
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .when(!splashes.is_empty(), |el| {
                    let mut anchor = div().relative().w_full().h(px(180.0));
                    for splash in splashes {
                        let (r, g, b) = match splash.judgment {
                            Judgment::Marvelous => (1.0, 0.85, 0.0),
                            Judgment::Great => (0.2, 0.9, 0.2),
                            Judgment::Good => (0.2, 0.8, 1.0),
                            Judgment::Bad => (0.8, 0.2, 0.8),
                            Judgment::Miss => (0.9, 0.1, 0.1),
                        };
                        let progress = (1.0 - splash.alpha).clamp(0.0, 1.0);
                        let float_up_px = 100.0 * progress;
                        let color = gpui::Rgba { r, g, b, a: splash.alpha };
                        anchor = anchor.child(
                            div()
                                .absolute()
                                .right(px(0.0))
                                .bottom(px(20.0 + float_up_px))
                                .text_3xl()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(color)
                                .child(splash.judgment.name().to_uppercase()),
                        );
                    }
                    el.child(
                        div()
                            .absolute()
                            .right(px(32.0))
                            .top_0()
                            .bottom_0()
                            .w(px(260.0))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .items_end()
                            .child(anchor),
                    )
                }),
        )
        .child(
            // Bottom Key Helper Bar
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_xs()
                .text_color(rgb(0x667788))
                .child(format!("Keys: [{}] • [ESC: Pause] • Combo: {}", screen.highway_layout.key_bindings.join(", "), combo)),
        )
        // Pause overlay rendered on top via absolute positioning (same pattern as settings overlay)
        .when(is_paused, |el| el.child(render_pause_overlay(&pause_modal, is_test_play, cx)))
}


/// Renders the Results screen.
fn render_results(screen: &ResultsScreen, is_test_play: bool, cx: &mut Context<AppView>) -> impl IntoElement {
    let grade = screen.grade();
    let grade_col = match grade {
        Grade::SS => rgb(0xffd700),
        Grade::S => rgb(0xffaa00),
        Grade::A => rgb(0x00f0ff),
        Grade::B => rgb(0x00ff66),
        Grade::C => rgb(0xaa66ff),
        Grade::D => rgb(0xff6600),
        Grade::F => rgb(0xff2244),
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_between()
        .p_8()
        .child(
            // Header
            div()
                .flex()
                .flex_col()
                .child(div().text_2xl().text_color(rgb(0x00f0ff)).child("STAGE CLEAR RESULTS"))
                .child(div().text_sm().text_color(rgb(0x8899aa)).child(format!("{} • {}", screen.song_title, screen.artist))),
        )
        .child(
            // Results Summary Grid
            div()
                .flex()
                .flex_row()
                .justify_between()
                .gap_8()
                .p_6()
                .rounded_xl()
                .bg(rgb(0x131722))
                .border_1()
                .border_color(rgb(0x222838))
                .child(
                    // Grade & Clear Badge
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .w(px(220.0))
                        .child(div().text_2xl().text_color(grade_col).child(grade.name()))
                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child(screen.badge().name())),
                )
                .child(
                    // Score & Accuracy
                    div()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_xs().text_color(rgb(0x8899aa)).child("FINAL SCORE"))
                                .child(div().text_2xl().text_color(rgb(0xffffff)).child(screen.formatted_score())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_6()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_xs().text_color(rgb(0x8899aa)).child("ACCURACY"))
                                        .child(div().text_lg().text_color(rgb(0x00f0ff)).child(screen.formatted_accuracy())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_xs().text_color(rgb(0x8899aa)).child("MAX COMBO"))
                                        .child(div().text_lg().text_color(rgb(0x00ff88)).child(format!("{}", screen.summary.max_combo))),
                                ),
                        ),
                )
                .child(
                    // Judgment Breakdown
                    div()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_1()
                        .text_sm()
                        .child(div().text_color(rgb(0xffd700)).child(format!("MARVELOUS: {:>4}", screen.summary.marvelous_count)))
                        .child(div().text_color(rgb(0x00ff88)).child(format!("GREAT:     {:>4}", screen.summary.great_count)))
                        .child(div().text_color(rgb(0x00f0ff)).child(format!("GOOD:      {:>4}", screen.summary.good_count)))
                        .child(div().text_color(rgb(0xaa66ff)).child(format!("BAD:       {:>4}", screen.summary.bad_count)))
                        .child(div().text_color(rgb(0xff2244)).child(format!("MISS:      {:>4}", screen.summary.miss_count))),
                ),
        )
        .child(
            // Action Buttons
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .px_6()
                        .py_3()
                        .rounded_md()
                        .bg(rgb(0x00f0ff))
                        .text_color(rgb(0x000000))
                        .text_base()
                        .child("↺ RETRY (Enter / R)")
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if this.editor_return_context.is_some() {
                                this.restart_editor_test_play(cx);
                            } else if let Some(song) = this
                                .current_chart_id
                                .as_ref()
                                .and_then(|cid| this.router.songs.iter().find(|s| &s.chart_id == cid))
                                .or_else(|| {
                                    this.router
                                        .songs
                                        .iter()
                                        .find(|s| s.chart.metadata.title == this.current_song_title)
                                })
                                .cloned()
                            {
                                this.start_gameplay_for_song(&song, cx);
                            } else {
                                this.router.goto_song_select_play();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div()
                        .px_6()
                        .py_3()
                        .rounded_md()
                        .bg(rgb(0x1e2436))
                        .border_1()
                        .border_color(rgb(0x8899aa))
                        .text_base()
                        .child(if is_test_play { "← RETURN TO EDITOR (Esc)" } else { "☰ SONG SELECT (Esc)" })
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if this.editor_return_context.is_some() {
                                this.return_from_test_play_to_editor(cx);
                            } else {
                                this.router.goto_song_select_play();
                                cx.notify();
                            }
                        })),
                ),
        )
}

/// Renders the pause menu as a modal overlay on top of the gameplay screen.
///
/// Uses the same absolute-positioned full-screen backdrop pattern as `render_settings_overlay`
/// so it correctly occludes the highway without disrupting the flex layout.
fn render_pause_overlay(
    pause_modal: &crate::ui::components::modal::Modal,
    is_test_play: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    // Full-screen dim backdrop + centered pause panel
    div()
        .id("pause_overlay_backdrop")
        .size_full()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .justify_center()
        .items_center()
        .bg(rgba(0x000000bb))
        .occlude()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_move(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            gpui::MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            // Centered panel
            div()
                .id("pause_panel")
                .w(px(400.0))
                .p_6()
                .rounded_xl()
                .bg(rgb(0x0d1220))
                .border_2()
                .border_color(rgb(0x00f0ff))
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    // Header: "PAUSED" title
                    div()
                        .flex()
                        .flex_row()
                        .justify_center()
                        .items_center()
                        .pb_2()
                        .border_b_1()
                        .border_color(rgb(0x1e3050))
                        .child(
                            div()
                                .text_2xl()
                                .text_color(rgb(0x00f0ff))
                                .child("⏸ PAUSED"),
                        ),
                )
                .children(pause_modal.options.iter().enumerate().map(|(idx, opt)| {
                    let is_sel = idx == pause_modal.selected_option_index;
                    let bg = if is_sel { rgb(0x00f0ff) } else { rgb(0x1e2436) };
                    let text_col = if is_sel { rgb(0x000000) } else { rgb(0xffffff) };
                    let label = if idx == 3 && is_test_play {
                        "Return to Editor".to_string()
                    } else {
                        opt.clone()
                    };

                    div()
                        .p_3()
                        .rounded_md()
                        .bg(bg)
                        .text_color(text_col)
                        .text_base()
                        .flex()
                        .justify_center()
                        .child(label)
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            match idx {
                                0 => {
                                    // Resume
                                    if let Screen::Gameplay(ref mut g) = this.router.current_screen {
                                        g.toggle_pause();
                                        this.audio_engine.play();
                                    }
                                    cx.notify();
                                }
                                1 => {
                                    // Restart
                                    if this.editor_return_context.is_some() {
                                        this.restart_editor_test_play(cx);
                                    } else if let Screen::Gameplay(ref mut g) = this.router.current_screen {
                                        g.is_paused = false;
                                        g.pause_modal.is_open = false;
                                        let chart = g.state.chart.clone();
                                        this.router.goto_gameplay(chart);
                                        this.apply_audio_settings();
                                        this.audio_engine.seek(0.0);
                                        this.audio_engine.play();
                                        this.simulation_start_instant = Some(std::time::Instant::now());
                                        this.simulation_base_time_ms = 0.0;
                                        this.current_time_ms = 0.0;
                                        cx.notify();
                                    }
                                }
                                2 => {
                                    // Settings
                                    this.router.open_settings_overlay();
                                    cx.notify();
                                }
                                3 => {
                                    // Exit to Editor (if Test Play) or Song Select
                                    if this.editor_return_context.is_some() {
                                        this.return_from_test_play_to_editor(cx);
                                    } else {
                                        this.audio_engine.stop();
                                        this.router.goto_song_select_play();
                                        cx.notify();
                                    }
                                }
                                _ => {}
                            }
                        }))
                })),
        )
}

/// Renders the settings panel as a modal overlay on top of the current screen.
fn render_settings_overlay(screen: &SettingsScreen, cx: &mut Context<AppView>) -> impl IntoElement {

    let active_tab = screen.active_tab;
    let hi_speed = screen.config.hi_speed;

    // Full-screen dim backdrop + centered settings panel
    div()
        .id("settings_overlay_backdrop")
        .size_full()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .justify_center()
        .items_center()
        .bg(rgba(0x000000bb))
        .occlude()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_move(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            gpui::MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            // Centered panel
            div()
                .id("settings_panel")
                .w(px(680.0))
                .flex()
                .flex_col()
                .gap_4()
                .p_6()
                .rounded_xl()
                .bg(rgb(0x0d1220))
                .border_2()
                .border_color(rgb(0x00f0ff))
                .child(
                    // Header row: title + close button
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_2xl()
                                .text_color(rgb(0x00f0ff))
                                .child("⚙ SETTINGS & PREFERENCES"),
                        )
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x1e2436))
                                .border_1()
                                .border_color(rgb(0x445566))
                                .text_sm()
                                .text_color(rgb(0xaabbcc))
                                .child("✕ ESC")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.router.close_settings_overlay();
                                    this.apply_audio_settings();
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    // Tab bar
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .children([
                            (SettingsTab::Gameplay, "GAMEPLAY"),
                            (SettingsTab::Audio, "AUDIO"),
                            (SettingsTab::KeyBindings, "KEY BINDINGS"),
                            (SettingsTab::Calibration, "CALIBRATION"),
                        ].iter().map(|(tab, label)| {
                            let is_sel = active_tab == *tab;
                            let bg = if is_sel { rgb(0x00f0ff) } else { rgb(0x1a233a) };
                            let tc = if is_sel { rgb(0x000000) } else { rgb(0xffffff) };
                            let tab_copy = *tab;

                            div()
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_color(tc)
                                .text_sm()
                                .child(*label)
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(ref mut overlay) = this.router.settings_overlay {
                                        overlay.active_tab = tab_copy;
                                    }
                                    cx.notify();
                                }))
                        })),
                )
                .child(
                    // Tab content area
                    div()
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x131722))
                        .border_1()
                        .border_color(rgb(0x222838))
                        .child(
                            match active_tab {
                                SettingsTab::Gameplay => {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_6()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(div().text_base().text_color(rgb(0xffffff)).child("Hi-Speed Multiplier"))
                                                .child(div().text_xs().text_color(rgb(0x8899aa)).child("Controls falling note scroll speed in vertical lane mode"))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .gap_3()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .px_3()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x00f0ff))
                                                                .child("- 0.1")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut overlay) = this.router.settings_overlay {
                                                                        overlay.config.hi_speed = (overlay.config.hi_speed - 0.1).max(0.5);
                                                                        this.router.settings.hi_speed = overlay.config.hi_speed;
                                                                    }
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xl()
                                                                .text_color(rgb(0x00f0ff))
                                                                .child(format!("{:.1}x", hi_speed)),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_3()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x00f0ff))
                                                                .child("+ 0.1")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut overlay) = this.router.settings_overlay {
                                                                        overlay.config.hi_speed = (overlay.config.hi_speed + 0.1).min(8.0);
                                                                        this.router.settings.hi_speed = overlay.config.hi_speed;
                                                                    }
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                }
                                SettingsTab::Audio => {
                                    // Helper macro-like closure to render one audio slider row.
                                    // Layout: Label + description on top, then [- step] [bar fill] [+ step] value
                                    let master_vol = screen.config.master_volume;
                                    let bgm_vol = screen.config.bgm_volume;
                                    let hit_vol = screen.config.hitsound_volume;

                                    // Build slider bar fill width from ratio
                                    let master_fill_w = master_vol.clamp(0.0, 1.0) * 200.0;
                                    let bgm_fill_w = bgm_vol.clamp(0.0, 1.0) * 200.0;
                                    let hit_fill_w = hit_vol.clamp(0.0, 1.0) * 200.0;

                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_5()
                                        // --- Master Volume ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .child(div().text_sm().text_color(rgb(0xffffff)).child("Master Volume"))
                                                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child(format!("{:.0}%", master_vol * 100.0))),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.master_volume = (o.config.master_volume - 0.05).max(0.0);
                                                                        this.router.settings.master_volume = o.config.master_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            // Inline slider bar for master volume
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .h(px(16.0))
                                                                .rounded_md()
                                                                .overflow_hidden()
                                                                .w(px(200.0))
                                                                .bg(rgb(0x1e2436))
                                                                .child(div().h_full().w(px(master_fill_w)).bg(rgb(0x00f0ff)).rounded_md())
                                                                .child(div().h_full().flex_1().bg(rgb(0x1e2436))),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.master_volume = (o.config.master_volume + 0.05).min(1.0);
                                                                        this.router.settings.master_volume = o.config.master_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        // --- BGM Volume ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .child(div().text_sm().text_color(rgb(0xffffff)).child("BGM Volume"))
                                                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child(format!("{:.0}%", bgm_vol * 100.0))),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.bgm_volume = (o.config.bgm_volume - 0.05).max(0.0);
                                                                        this.router.settings.bgm_volume = o.config.bgm_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            // Inline slider bar for BGM volume
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .h(px(16.0))
                                                                .rounded_md()
                                                                .overflow_hidden()
                                                                .w(px(200.0))
                                                                .bg(rgb(0x1e2436))
                                                                .child(div().h_full().w(px(bgm_fill_w)).bg(rgb(0x00f0ff)).rounded_md())
                                                                .child(div().h_full().flex_1().bg(rgb(0x1e2436))),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.bgm_volume = (o.config.bgm_volume + 0.05).min(1.0);
                                                                        this.router.settings.bgm_volume = o.config.bgm_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        // --- Hitsound Volume ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .child(div().text_sm().text_color(rgb(0xffffff)).child("Hitsound Volume"))
                                                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child(format!("{:.0}%", hit_vol * 100.0))),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.hitsound_volume = (o.config.hitsound_volume - 0.05).max(0.0);
                                                                        this.router.settings.hitsound_volume = o.config.hitsound_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            // Inline slider bar for hitsound volume
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .h(px(16.0))
                                                                .rounded_md()
                                                                .overflow_hidden()
                                                                .w(px(200.0))
                                                                .bg(rgb(0x1e2436))
                                                                .child(div().h_full().w(px(hit_fill_w)).bg(rgb(0x00f0ff)).rounded_md())
                                                                .child(div().h_full().flex_1().bg(rgb(0x1e2436))),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.hitsound_volume = (o.config.hitsound_volume + 0.05).min(1.0);
                                                                        this.router.settings.hitsound_volume = o.config.hitsound_volume;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                }
                                SettingsTab::KeyBindings => {
                                    // Determine which lane (if any) is currently awaiting a key rebind.
                                    let awaiting = screen.awaiting_key_rebind.clone();
                                    let is_waiting = awaiting.is_some();

                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_4()
                                        // Status banner: shown only when a rebind is pending
                                        .child(
                                            if is_waiting {
                                                div()
                                                    .px_4()
                                                    .py_2()
                                                    .rounded_md()
                                                    .bg(rgb(0x1a3a1a))
                                                    .border_1()
                                                    .border_color(rgb(0x00ff88))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .text_color(rgb(0x00ff88))
                                                            .child("⌨  Press any key to assign..."),
                                                    )
                                            } else {
                                                div()
                                                    .px_4()
                                                    .py_2()
                                                    .rounded_md()
                                                    .bg(rgb(0x131722))
                                                    .text_xs()
                                                    .text_color(rgb(0x8899aa))
                                                    .child("Click a button below to reassign that lane's key binding.")
                                            }
                                        )
                                        // --- 4K bindings ---
                                        .child(div().text_sm().text_color(rgb(0x00f0ff)).child("4K Lane Bindings"))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap_2()
                                                .children(screen.config.key_bindings_4k.iter().enumerate().map(|(lane, key)| {
                                                    // Highlight the button that is currently being rebound
                                                    let is_active = awaiting.as_ref()
                                                        .map(|(mode, idx)| mode == "4K" && *idx == lane)
                                                        .unwrap_or(false);

                                                    let bg = if is_active { rgb(0x00f0ff) } else { rgb(0x1e2436) };
                                                    let text_col = if is_active { rgb(0x000000) } else { rgb(0xffffff) };
                                                    let border_col = if is_active { rgb(0xffffff) } else { rgb(0x00f0ff) };

                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(rgb(0x8899aa))
                                                                .child(format!("Lane {}", lane + 1)),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_4()
                                                                .py_3()
                                                                .rounded_md()
                                                                .bg(bg)
                                                                .border_1()
                                                                .border_color(border_col)
                                                                .text_color(text_col)
                                                                .text_sm()
                                                                .flex()
                                                                .justify_center()
                                                                .w(px(90.0))
                                                                .child(if is_active { "▶ KEY ◀".to_string() } else { key.clone() })
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                                    if let Some(ref mut overlay) = this.router.settings_overlay {
                                                                        overlay.start_key_rebind("4K", lane);
                                                                    }
                                                                    cx.notify();
                                                                })),
                                                        )
                                                })),
                                        )
                                        // --- 7K bindings ---
                                        .child(div().text_sm().text_color(rgb(0xff007f)).child("7K Lane Bindings"))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap_2()
                                                .children(screen.config.key_bindings_7k.iter().enumerate().map(|(lane, key)| {
                                                    let is_active = awaiting.as_ref()
                                                        .map(|(mode, idx)| mode == "7K" && *idx == lane)
                                                        .unwrap_or(false);

                                                    let bg = if is_active { rgb(0xff007f) } else { rgb(0x1e2436) };
                                                    let text_col = rgb(0xffffff);
                                                    let border_col = if is_active { rgb(0xffffff) } else { rgb(0xff007f) };

                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(rgb(0x8899aa))
                                                                .child(format!("L{}", lane + 1)),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_3()
                                                                .py_3()
                                                                .rounded_md()
                                                                .bg(bg)
                                                                .border_1()
                                                                .border_color(border_col)
                                                                .text_color(text_col)
                                                                .text_sm()
                                                                .flex()
                                                                .justify_center()
                                                                .w(px(72.0))
                                                                .child(if is_active { "▶◀".to_string() } else { key.clone() })
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                                    if let Some(ref mut overlay) = this.router.settings_overlay {
                                                                        overlay.start_key_rebind("7K", lane);
                                                                    }
                                                                    cx.notify();
                                                                })),
                                                        )
                                                })),
                                        )
                                }
                                SettingsTab::Calibration => {
                                    let audio_offset = screen.config.global_audio_offset_ms;
                                    let visual_offset = screen.config.visual_offset_ms;

                                    // Helper: render one offset row with ±1/±5/±10ms buttons
                                    // label, current value, and two closures for decrement/increment
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_6()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x8899aa))
                                                .child("Manually fine-tune audio and visual timing offsets. Positive = notes arrive early; Negative = notes arrive late."),
                                        )
                                        // --- Global Audio Offset ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .items_center()
                                                        .child(div().text_sm().text_color(rgb(0xffffff)).child("Global Audio Offset"))
                                                        .child(
                                                            div()
                                                                .text_xl()
                                                                .text_color(rgb(0x00f0ff))
                                                                .child(format!("{:+.1} ms", audio_offset)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .gap_2()
                                                        .items_center()
                                                        // Decrement buttons
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−10ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms - 10.0).max(-200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−5ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms - 5.0).max(-200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−1ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms - 1.0).max(-200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        // Spacer
                                                        .child(div().flex_1())
                                                        // Increment buttons
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+1ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms + 1.0).min(200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+5ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms + 5.0).min(200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+10ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.global_audio_offset_ms = (o.config.global_audio_offset_ms + 10.0).min(200.0);
                                                                        this.router.settings.global_audio_offset_ms = o.config.global_audio_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        // --- Visual Offset ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .items_center()
                                                        .child(div().text_sm().text_color(rgb(0xffffff)).child("Visual Offset"))
                                                        .child(
                                                            div()
                                                                .text_xl()
                                                                .text_color(rgb(0xffd700))
                                                                .child(format!("{:+.1} ms", visual_offset)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .gap_2()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−10ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms - 10.0).max(-200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−5ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms - 5.0).max(-200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("−1ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms - 1.0).max(-200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(div().flex_1())
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+1ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms + 1.0).min(200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+5ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms + 5.0).min(200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(0x1e2436))
                                                                .border_1()
                                                                .border_color(rgb(0x445566))
                                                                .text_xs()
                                                                .child("+10ms")
                                                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                                    if let Some(ref mut o) = this.router.settings_overlay {
                                                                        o.config.visual_offset_ms = (o.config.visual_offset_ms + 10.0).min(200.0);
                                                                        this.router.settings.visual_offset_ms = o.config.visual_offset_ms;
                                                                    }
                                                                    this.apply_audio_settings();
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        // --- Reset button ---
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .justify_end()
                                                .child(
                                                    div()
                                                        .px_4()
                                                        .py_2()
                                                        .rounded_md()
                                                        .bg(rgb(0x1e2436))
                                                        .border_1()
                                                        .border_color(rgb(0xff4444))
                                                        .text_xs()
                                                        .text_color(rgb(0xff4444))
                                                        .child("↺ Reset to 0")
                                                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                            if let Some(ref mut o) = this.router.settings_overlay {
                                                                o.config.global_audio_offset_ms = 0.0;
                                                                o.config.visual_offset_ms = 0.0;
                                                                this.router.settings.global_audio_offset_ms = 0.0;
                                                                this.router.settings.visual_offset_ms = 0.0;
                                                            }
                                                            this.apply_audio_settings();
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                }
                            },
                        ),
                )
                .child(
                    // Bottom: Save & Close button
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .child(
                            div()
                                .px_6()
                                .py_3()
                                .rounded_md()
                                .bg(rgb(0x00f0ff))
                                .text_color(rgb(0x000000))
                                .text_base()
                                .child("✓ SAVE & CLOSE (Esc)")
                                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    this.router.close_settings_overlay();
                                    this.apply_audio_settings();
                                    cx.notify();
                                })),
                        ),
                ),
        )
}


/// Launches the GPUI application window starting at Title screen.
pub fn run_app(songs_dir: PathBuf) {
    run_app_with_settings(songs_dir, None, None);
}

/// Launches the GPUI application window, optionally opening directly into the DAW editor.
pub fn run_app_with_editor(songs_dir: PathBuf, initial_editor_chart: Option<PathBuf>) {
    run_app_with_settings(songs_dir, None, initial_editor_chart);
}

/// Launches the GPUI application window with explicit songs directory, optional settings file path,
/// and optional initial editor chart.
pub fn run_app_with_settings(
    songs_dir: PathBuf,
    settings_path: Option<PathBuf>,
    initial_editor_chart: Option<PathBuf>,
) {
    gpui::Application::new().run(move |cx: &mut gpui::App| {
        let bounds = gpui::Bounds::centered(None, gpui::size(gpui::px(1280.0), gpui::px(800.0)), cx);
        let window_options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Even More Music Games".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            window_min_size: Some(gpui::size(gpui::px(960.0), gpui::px(600.0))),
            ..Default::default()
        };

        let window = cx
            .open_window(window_options, |_, cx| {
                cx.new(|cx| AppView::new_with_settings(songs_dir.clone(), settings_path.clone(), cx))
            })
            .expect("Failed to open GPUI window");

        // Set focus to the root AppView and optionally load initial editor chart
        window
            .update(cx, |view, window, cx| {
                if let Some(ref chart_path) = initial_editor_chart {
                    view.open_chart_file_in_editor(chart_path, cx);
                }
                window.focus(&view.focus_handle);
                cx.activate(true);
            })
            .ok();

        cx.on_window_closed(|cx| {
            cx.quit();
        })
        .detach();
    });
}

/// Applies audio volume and timing offset settings from `AppRouter` to `AudioEngine`.
pub fn apply_audio_settings_to_engine(router: &AppRouter, audio_engine: &AudioEngine) {
    let song_offset_ms = match router.current_screen {
        Screen::Gameplay(ref screen) => screen.state.chart.metadata.song_offset_ms,
        _ => 0.0,
    };
    let bgm_volume = match router.current_screen {
        Screen::Editor(ref screen) if screen.bgm_muted => 0.0,
        _ => router.settings.bgm_volume,
    };
    audio_engine.set_master_volume(router.settings.master_volume);
    audio_engine.set_song_volume(bgm_volume);
    audio_engine.set_sfx_volume(router.settings.hitsound_volume);
    audio_engine.set_offsets(
        router.settings.global_audio_offset_ms,
        song_offset_ms,
        router.settings.visual_offset_ms,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chart::{SongMetadata, TimingPoint};

    #[test]
    fn test_apply_audio_settings_to_engine_offsets_and_volumes() {
        let mut router = AppRouter::new(Path::new("assets/songs"));
        router.settings.master_volume = 0.5;
        router.settings.bgm_volume = 0.6;
        router.settings.hitsound_volume = 0.7;
        router.settings.global_audio_offset_ms = 25.0;
        router.settings.visual_offset_ms = -10.0;

        let chart = Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "Test Song".to_string(),
                artist: "Tester".to_string(),
                charter: "Tester".to_string(),
                source: None,
                bpm: 120.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 15.0,
                difficulty_name: "Normal".to_string(),
                difficulty_level: 5,
                mode: "4K".to_string(),
            },
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: vec![],
        };
        router.goto_gameplay(chart);

        let engine = AudioEngine::new_headless();
        let buffer = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
        engine.load_song(buffer);

        apply_audio_settings_to_engine(&router, &engine);
        engine.play();
        engine.step_headless(100.0);

        let gameplay_t = engine.gameplay_time_ms();
        let visual_t = engine.visual_time_ms();

        // 100ms raw + 25ms global + 15ms song = 140ms gameplay time
        assert!(
            (gameplay_t - 140.0).abs() < 2.0,
            "Expected gameplay_time_ms ~140.0, got {}",
            gameplay_t
        );
        // 140ms gameplay - 10ms visual = 130ms visual time
        assert!(
            (visual_t - 130.0).abs() < 2.0,
            "Expected visual_time_ms ~130.0, got {}",
            visual_t
        );

        let cfg = engine.clock().config();
        assert_eq!(cfg.user_global_offset_ms, 25.0);
        assert_eq!(cfg.song_offset_ms, 15.0);
        assert_eq!(cfg.visual_offset_ms, -10.0);
    }

    #[test]
    fn test_app_router_persists_and_reloads_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_dir = tmp.path().join("songs");
        let settings_path = tmp.path().join("nested").join("settings.json");

        // Initial launch with non-existent settings file falls back to defaults.
        let mut router = AppRouter::with_settings_path(&songs_dir, Some(settings_path.clone()));
        assert_eq!(router.settings, SettingsConfig::default());
        assert!(!settings_path.exists());

        // Modify settings via overlay and close -> persists to disk automatically.
        router.open_settings_overlay();
        if let Some(ref mut overlay) = router.settings_overlay {
            overlay.config.hi_speed = 3.5;
            overlay.config.master_volume = 0.65;
            overlay.config.global_audio_offset_ms = -12.5;
            overlay.config.key_bindings_4k = vec![
                "Z".to_string(),
                "X".to_string(),
                ".".to_string(),
                "/".to_string(),
            ];
        }
        router.close_settings_overlay();
        assert!(settings_path.is_file());

        // Subsequent launch reloads the persisted settings.
        let reloaded = AppRouter::with_settings_path(&songs_dir, Some(settings_path.clone()));
        assert_eq!(reloaded.settings.hi_speed, 3.5);
        assert_eq!(reloaded.settings.master_volume, 0.65);
        assert_eq!(reloaded.settings.global_audio_offset_ms, -12.5);
        assert_eq!(reloaded.settings.key_bindings_4k, vec!["Z", "X", ".", "/"]);
    }

    #[test]
    fn test_app_router_corrupted_settings_falls_back_to_default() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_dir = tmp.path().join("songs");
        let settings_path = tmp.path().join("settings.json");
        std::fs::write(&settings_path, "{ not valid json").unwrap();

        let router = AppRouter::with_settings_path(&songs_dir, Some(settings_path));
        assert_eq!(router.settings, SettingsConfig::default());
    }

    fn build_valid_song_package_zip(
        dir: &Path,
        zip_name: &str,
        folder: &str,
        pkg_id: &str,
        title: &str,
    ) -> PathBuf {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let manifest = format!(
            r#"[package]
id = "{pkg_id}"
name = "{title}"

[[songs]]
id = "track"
title = "{title}"
artist = "ZIP Artist"
bpm = 128.0
audio = "audio.wav"

[[charts]]
id = "4k_normal"
song = "track"
file = "chart_4k.json"
difficulty_name = "Normal"
difficulty_level = 4
mode = "4K"
"#
        );

        let chart_json = serde_json::to_string_pretty(&Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: title.to_string(),
                artist: "ZIP Artist".to_string(),
                charter: "ZIP Charter".to_string(),
                source: None,
                bpm: 128.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: String::new(),
                preview_start_ms: 0.0,
                preview_duration_ms: 5000.0,
                song_offset_ms: 0.0,
                difficulty_name: "Normal".to_string(),
                difficulty_level: 4,
                mode: "4K".to_string(),
            },
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 128.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: vec![Note {
                id: 1,
                time_ms: 500.0,
                lane: 0,
                note_type: NoteType::Tap,
                sound_effect: None,
            }],
        })
        .unwrap();

        let zip_path = dir.join(zip_name);
        let file = std::fs::File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{}/", folder)
        };

        writer
            .start_file(format!("{}package.toml", prefix), opts)
            .unwrap();
        writer.write_all(manifest.as_bytes()).unwrap();

        writer
            .start_file(format!("{}chart_4k.json", prefix), opts)
            .unwrap();
        writer.write_all(chart_json.as_bytes()).unwrap();

        writer
            .start_file(format!("{}audio.wav", prefix), opts)
            .unwrap();
        writer.write_all(b"RIFF_PLACEHOLDER").unwrap();

        writer.finish().unwrap();
        zip_path
    }

    #[test]
    fn test_app_router_import_songs_zip_updates_play_and_editor_screens_and_skips_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_dir = tmp.path().join("songs");

        let zip_a = build_valid_song_package_zip(
            tmp.path(),
            "song_a.zip",
            "song_a_dir",
            "pkg_alpha",
            "Alpha Track",
        );
        let zip_b = build_valid_song_package_zip(
            tmp.path(),
            "song_b.zip",
            "song_b_dir",
            "pkg_beta",
            "Beta Track",
        );

        let mut router = AppRouter::new(&songs_dir);
        router.goto_song_select_play();

        let rep1 = router.import_songs_from_zip(&zip_a).unwrap();
        assert_eq!(rep1.imported_count(), 1);
        assert_eq!(rep1.skipped_count(), 0);
        assert_eq!(router.songs.len(), 1);

        if let Screen::SongSelectPlay(ref screen) = router.current_screen {
            assert_eq!(screen.songs.len(), 1);
            assert_eq!(screen.selected_song().unwrap().package_id, "pkg_alpha");
            assert_eq!(
                screen.import_status,
                Some(("Imported 1 package(s)".to_string(), false))
            );
        } else {
            panic!("Expected SongSelectPlay screen");
        }

        // Switch to Editor Song Select and import [zip_a (duplicate), zip_b (new)].
        router.goto_song_select_editor();
        let rep2 = router
            .import_songs_from_zips(&[zip_a.clone(), zip_b])
            .unwrap();
        assert_eq!(rep2.imported_count(), 1);
        assert_eq!(rep2.skipped_existing, vec!["pkg_alpha".to_string()]);
        assert_eq!(router.songs.len(), 2);

        if let Screen::SongSelectEditor(ref screen) = router.current_screen {
            assert_eq!(screen.songs.len(), 2);
            assert_eq!(screen.selected_song().unwrap().package_id, "pkg_beta");
            assert_eq!(
                screen.import_status,
                Some((
                    "Imported 1 package(s), skipped 1 existing".to_string(),
                    false
                ))
            );
        } else {
            panic!("Expected SongSelectEditor screen");
        }
    }
}
