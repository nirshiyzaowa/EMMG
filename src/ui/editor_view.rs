//! GPUI simplified DAW-style Chart Editor view, canvas renderer, inspector, and file dialogs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, quad, rgb, rgba, size, BorderStyle, Bounds, Context,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathPromptOptions, ScrollWheelEvent, Styled, Window,
};

use crate::audio::buffer::AudioBuffer;
use crate::audio::decoders::AudioDecoderDispatcher;
use crate::core::chart::{Chart, NoteType, SoundEffect};
use crate::core::timing::{TimingMap, TimingPoint};
use crate::editor::grid::GridDivision;
use crate::editor::state::EditorState;
use crate::editor::waveform::WaveformTrack;
use crate::ui::app::{AppView, Screen};
use crate::ui::canvas::HighwayLayout;
use crate::ui::screens::editor::{
    DragOperation, EditorLayoutMetrics, EditorScreen, EditorTool, InspectorTab, TimelineViewport,
};

/// Pending destructive action awaiting user confirmation in the Unsaved Changes modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingEditorAction {
    ExitToSongSelect,
    OpenChartFile,
}

/// Positioned label descriptor rendered inside the 28px Beat/Measure Ruler.
#[derive(Debug, Clone, PartialEq)]
struct RulerLabel {
    x_rel: f32,
    top_px: f32,
    text: String,
    is_bpm_marker: bool,
}

/// Returns `true` while the Unsaved Changes modal is open and background editor controls must ignore clicks.
#[inline]
fn is_unsaved_prompt_open(app: &AppView) -> bool {
    matches!(
        app.router.current_screen,
        Screen::Editor(ref e) if e.unsaved_prompt_open
    )
}

/// Converts an `(r, g, b, a)` float tuple to a GPUI `Rgba` color with overridden alpha.
#[inline]
fn rgba_tuple(c: (f32, f32, f32, f32), alpha: f32) -> gpui::Rgba {
    gpui::Rgba {
        r: c.0,
        g: c.1,
        b: c.2,
        a: alpha,
    }
}

/// Returns the lane accent color matching gameplay `HighwayLayout`.
#[inline]
fn editor_lane_color(lane_count: usize, lane: u32) -> (f32, f32, f32, f32) {
    if lane_count == 7 {
        HighwayLayout::new_7k(600.0, 720.0, 2.0).lane_color(lane)
    } else {
        HighwayLayout::new_4k(600.0, 720.0, 2.0).lane_color(lane)
    }
}

/// Computes the grid step in milliseconds at `time_ms` for nudging notes/holds.
fn grid_step_ms_at(screen: &EditorScreen, time_ms: f64) -> f64 {
    let bpm = screen.editor_state.active_bpm_at(time_ms);
    let interval = screen.editor_state.active_division.interval_ms(bpm);
    if interval > 0.0 {
        interval
    } else {
        10.0
    }
}

/// Seeks the audio engine to match the editor cursor when an audio buffer is loaded.
fn sync_audio_seek_to_cursor(app: &mut AppView, cursor_ms: f64) {
    if app.editor_audio_buffer.is_some() {
        app.audio_engine.seek(cursor_ms);
    }
    app.editor_prev_playhead_ms = Some(cursor_ms);
}

/// Toggles editor playback and keeps `AudioEngine` / fallback timer synchronized.
pub fn toggle_editor_playback(app: &mut AppView, cx: &mut Context<AppView>) {
    let Screen::Editor(ref mut screen) = app.router.current_screen else {
        return;
    };
    let playing = screen.toggle_playback();
    let cursor_ms = screen.editor_state.cursor_time_ms;
    let rate = screen.editor_state.playback_rate as f64;
    let muted = screen.bgm_muted;

    if playing {
        app.editor_prev_playhead_ms = Some(cursor_ms);
        if app.editor_audio_buffer.is_some() {
            app.audio_engine.set_playback_rate(rate);
            app.audio_engine.set_song_volume(if muted {
                0.0
            } else {
                app.router.settings.bgm_volume
            });
            app.audio_engine.seek(cursor_ms);
            app.audio_engine.play();
            app.editor_last_tick = None;
        } else {
            app.editor_last_tick = Some(std::time::Instant::now());
        }
    } else {
        app.audio_engine.pause();
        app.editor_last_tick = None;
        app.editor_prev_playhead_ms = None;
    }
    cx.notify();
}

/// Stops editor playback and returns playhead to `play_anchor_ms` (or `0.0 ms`).
pub fn stop_editor_playback(app: &mut AppView, cx: &mut Context<AppView>) {
    let cursor_ms = {
        let Screen::Editor(ref mut screen) = app.router.current_screen else {
            return;
        };
        screen.stop_playback();
        screen.editor_state.cursor_time_ms
    };
    app.audio_engine.pause();
    if app.editor_audio_buffer.is_some() {
        app.audio_engine.seek(cursor_ms);
    }
    app.editor_last_tick = None;
    app.editor_prev_playhead_ms = None;
    cx.notify();
}

/// Requests returning to Editor Song Select, prompting if unsaved edits exist.
pub fn request_exit_to_song_select(app: &mut AppView, cx: &mut Context<AppView>) {
    let is_dirty = match app.router.current_screen {
        Screen::Editor(ref screen) => screen.editor_state.is_dirty,
        _ => return,
    };
    if is_dirty {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.unsaved_prompt_open = true;
        }
        app.editor_pending_action = Some(PendingEditorAction::ExitToSongSelect);
        cx.notify();
    } else {
        app.leave_editor_audio_cleanup();
        app.editor_audio_buffer = None;
        app.editor_pending_action = None;
        app.router.goto_song_select_editor();
        cx.notify();
    }
}

/// Requests opening a chart JSON file via GPUI's native file dialog, prompting if unsaved edits exist.
pub fn request_open_chart_dialog(app: &mut AppView, cx: &mut Context<AppView>) {
    let is_dirty = match app.router.current_screen {
        Screen::Editor(ref screen) => screen.editor_state.is_dirty,
        _ => return,
    };
    if is_dirty {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.unsaved_prompt_open = true;
        }
        app.editor_pending_action = Some(PendingEditorAction::OpenChartFile);
        cx.notify();
    } else {
        open_chart_with_file_dialog(app, cx);
    }
}

/// Opens a native GPUI file dialog and loads the selected chart JSON + sibling audio into the editor.
pub fn open_chart_with_file_dialog(app: &mut AppView, cx: &mut Context<AppView>) {
    let was_dirty = match app.router.current_screen {
        Screen::Editor(ref screen) => screen.editor_state.is_dirty,
        _ => return,
    };
    let Some((dialog_gen, screen_gen)) = app.begin_file_dialog() else {
        return;
    };

    let paths_rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Open EMMG Chart JSON".into()),
    });

    cx.spawn(async move |this, cx| {
        let selected = match paths_rx.await {
            Ok(Ok(Some(paths))) => paths.into_iter().next(),
            _ => None,
        };
        let _ = this.update(cx, |this, cx| {
            this.finish_file_dialog(dialog_gen);
            if this.router.screen_generation != screen_gen {
                return;
            }
            let Some(path) = selected else {
                return;
            };
            match this.router.current_screen {
                Screen::Editor(ref mut screen) => {
                    if !was_dirty && screen.editor_state.is_dirty {
                        screen.status_message =
                            "Open cancelled: chart was modified while dialog was open".to_string();
                        cx.notify();
                        return;
                    }
                }
                _ => return,
            }
            this.open_chart_file_in_editor(&path, cx);
        });
    })
    .detach();
}

/// Validates and writes the active editor chart to `path`, updating `source_path`, dirty state, and status bar.
fn save_editor_chart_to_path(app: &mut AppView, path: &Path, cx: &mut Context<AppView>) -> bool {
    if let Screen::Editor(ref mut screen) = app.router.current_screen {
        if let Err(err) = screen.editor_state.chart.validate() {
            screen.status_message = format!("Cannot save invalid chart: {}", err);
            cx.notify();
            return false;
        }
        match screen.editor_state.save_to_file(path) {
            Ok(()) => {
                screen.editor_state.source_path = Some(path.to_path_buf());
                screen.editor_state.mark_saved();
                let fname = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                screen.status_message = format!("Saved {}", fname);
                cx.notify();
                true
            }
            Err(err) => {
                screen.status_message = format!("Save failed: {}", err);
                cx.notify();
                false
            }
        }
    } else {
        false
    }
}

/// Saves the active chart, validating first and prompting asynchronously via GPUI if `save_as` or no `source_path`.
/// Returns `true` if the chart was saved immediately (existing path), or `false` if validation failed
/// or an async save dialog was opened.
pub fn save_editor_chart(app: &mut AppView, save_as: bool, cx: &mut Context<AppView>) -> bool {
    save_editor_chart_inner(app, save_as, false, cx)
}

/// Saves the active chart and then runs any pending action from the Unsaved Changes modal.
pub fn save_editor_chart_and_proceed(app: &mut AppView, cx: &mut Context<AppView>) {
    save_editor_chart_inner(app, false, true, cx);
}

fn dismiss_unsaved_prompt(app: &mut AppView, cx: &mut Context<AppView>) {
    if let Screen::Editor(ref mut e) = app.router.current_screen {
        e.unsaved_prompt_open = false;
    }
    app.editor_pending_action = None;
    cx.notify();
}

fn save_editor_chart_inner(
    app: &mut AppView,
    save_as: bool,
    proceed_pending: bool,
    cx: &mut Context<AppView>,
) -> bool {
    let (validation_res, existing_path, default_dir, default_name) = match app.router.current_screen {
        Screen::Editor(ref screen) => {
            let dir = screen
                .editor_state
                .source_path
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| app.songs_dir.clone());
            let name = screen
                .editor_state
                .source_path
                .as_ref()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| {
                    if screen.lane_count() == 7 {
                        "chart_7k.json".to_string()
                    } else {
                        "chart_4k.json".to_string()
                    }
                });
            (
                screen.editor_state.chart.validate(),
                screen.editor_state.source_path.clone(),
                dir,
                name,
            )
        }
        _ => return false,
    };

    if let Err(err) = validation_res {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.status_message = format!("Cannot save invalid chart: {}", err);
        }
        if proceed_pending {
            dismiss_unsaved_prompt(app, cx);
        } else {
            cx.notify();
        }
        return false;
    }

    if !save_as {
        if let Some(path) = existing_path {
            let saved = save_editor_chart_to_path(app, &path, cx);
            if proceed_pending {
                if saved {
                    execute_pending_editor_action(app, cx);
                } else {
                    dismiss_unsaved_prompt(app, cx);
                }
            }
            return saved;
        }
    }

    let expected_pending = if proceed_pending {
        app.editor_pending_action
    } else {
        None
    };
    let Some((dialog_gen, screen_gen)) = app.begin_file_dialog() else {
        return false;
    };

    let prompt_dir = if default_dir.exists() {
        default_dir
    } else if app.songs_dir.exists() {
        app.songs_dir.clone()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };

    let path_rx = cx.prompt_for_new_path(&prompt_dir, Some(&default_name));
    cx.spawn(async move |this, cx| {
        let selected = match path_rx.await {
            Ok(Ok(Some(path))) => Some(path),
            _ => None,
        };
        let _ = this.update(cx, |this, cx| {
            this.finish_file_dialog(dialog_gen);
            if this.router.screen_generation != screen_gen {
                return;
            }
            if !matches!(this.router.current_screen, Screen::Editor(_)) {
                return;
            }
            let pending_still_matches = proceed_pending
                && this.editor_pending_action == expected_pending
                && matches!(
                    this.router.current_screen,
                    Screen::Editor(ref s) if s.unsaved_prompt_open
                );

            if let Some(path) = selected {
                let saved = save_editor_chart_to_path(this, &path, cx);
                if pending_still_matches {
                    if saved {
                        execute_pending_editor_action(this, cx);
                    } else {
                        dismiss_unsaved_prompt(this, cx);
                    }
                }
            } else if pending_still_matches {
                dismiss_unsaved_prompt(this, cx);
            }
        });
    })
    .detach();

    false
}

/// Executes the confirmed `PendingEditorAction` after Save or Discard in the Unsaved Changes modal.
fn execute_pending_editor_action(app: &mut AppView, cx: &mut Context<AppView>) {
    let action = app.editor_pending_action.take();
    if let Screen::Editor(ref mut screen) = app.router.current_screen {
        screen.unsaved_prompt_open = false;
    }
    match action {
        Some(PendingEditorAction::ExitToSongSelect) => {
            app.leave_editor_audio_cleanup();
            app.editor_audio_buffer = None;
            app.router.goto_song_select_editor();
            cx.notify();
        }
        Some(PendingEditorAction::OpenChartFile) => {
            open_chart_with_file_dialog(app, cx);
        }
        None => {
            cx.notify();
        }
    }
}

/// Handles all Editor keyboard shortcuts cleanly inside `Screen::Editor`.
pub fn handle_editor_key_down(
    app: &mut AppView,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    let key_str = event.keystroke.key.as_str();
    let key_char = event.keystroke.key_char.as_deref();
    let mods = &event.keystroke.modifiers;
    let cmd_or_ctrl = mods.platform || mods.control;
    let shift = mods.shift;

    // If unsaved-changes modal is open, Escape cancels and Enter/other keys are intercepted.
    let prompt_open = match app.router.current_screen {
        Screen::Editor(ref screen) => screen.unsaved_prompt_open,
        _ => return,
    };
    if prompt_open {
        if key_str == "escape" {
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                screen.unsaved_prompt_open = false;
            }
            app.editor_pending_action = None;
            cx.notify();
        }
        return;
    }

    // File operations & Undo/Redo with Cmd/Ctrl
    if cmd_or_ctrl {
        if key_str.eq_ignore_ascii_case("z") {
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                if shift {
                    if screen.editor_state.redo() {
                        screen.status_message = "Redid edit".to_string();
                    }
                } else if screen.editor_state.undo() {
                    screen.status_message = "Undid edit".to_string();
                }
            }
            cx.notify();
            return;
        }
        if key_str.eq_ignore_ascii_case("y") {
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                if screen.editor_state.redo() {
                    screen.status_message = "Redid edit".to_string();
                }
            }
            cx.notify();
            return;
        }
        if key_str.eq_ignore_ascii_case("c") {
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                screen.copy_selected_notes();
            }
            cx.notify();
            return;
        }
        if key_str.eq_ignore_ascii_case("x") {
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                screen.cut_selected_notes();
            }
            cx.notify();
            return;
        }
        if key_str.eq_ignore_ascii_case("v") {
            let mut pasted_sfx = false;
            if let Screen::Editor(ref mut screen) = app.router.current_screen {
                let pasted = screen.paste_notes_at_pointer_or_cursor();
                pasted_sfx = pasted > 0 && screen.sfx_enabled;
            }
            if pasted_sfx {
                app.audio_engine.play_hitsound(0);
            }
            cx.notify();
            return;
        }
        if key_str.eq_ignore_ascii_case("s") {
            save_editor_chart(app, shift, cx);
            return;
        }
        if key_str.eq_ignore_ascii_case("o") {
            request_open_chart_dialog(app, cx);
            return;
        }
    }

    // Global editor shortcuts (non-Cmd/Ctrl or zoom keys)
    if key_str == "escape" {
        request_exit_to_song_select(app, cx);
        return;
    }

    if key_str == "space" || key_str == " " {
        toggle_editor_playback(app, cx);
        return;
    }

    if key_str.eq_ignore_ascii_case("t") && !cmd_or_ctrl {
        app.launch_editor_test_play(!shift, cx);
        return;
    }

    if key_str == "delete" || key_str == "backspace" {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.delete_selected_notes();
        }
        cx.notify();
        return;
    }

    if key_str == "home" {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.editor_state.cursor_time_ms = 0.0;
            screen.viewport.scroll_start_ms = TimelineViewport::DEFAULT_SCROLL_START_MS;
            screen.status_message = "Jumped to 00:00.000".to_string();
        }
        sync_audio_seek_to_cursor(app, 0.0);
        cx.notify();
        return;
    }

    if key_str == "left" || key_str == "ArrowLeft" || key_str == "right" || key_str == "ArrowRight" {
        let dir = if key_str == "left" || key_str == "ArrowLeft" {
            -1
        } else {
            1
        };
        let vp = window.viewport_size();
        let new_cursor = if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.step_cursor_by_grid(dir);
            let cursor = screen.editor_state.cursor_time_ms;
            let metrics = EditorLayoutMetrics::compute(
                vp.width.into(),
                vp.height.into(),
                screen.lane_count(),
                screen.inspector_open,
                screen.show_waveform,
            );
            if screen.follow_playhead {
                screen
                    .viewport
                    .ensure_cursor_visible(cursor, metrics.lanes_rect.width);
            }
            screen.status_message = format!(
                "Cursor {}",
                EditorScreen::format_time_mm_ss_ms(cursor)
            );
            Some(cursor)
        } else {
            None
        };
        if let Some(c) = new_cursor {
            sync_audio_seek_to_cursor(app, c);
        }
        cx.notify();
        return;
    }

    if !cmd_or_ctrl {
        match key_str {
            "1" => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.active_tool = EditorTool::Select;
                    screen.status_message = "Tool: Select".to_string();
                }
                cx.notify();
                return;
            }
            "2" => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.active_tool = EditorTool::TapNote;
                    screen.status_message = "Tool: Tap Note".to_string();
                }
                cx.notify();
                return;
            }
            "3" => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.active_tool = EditorTool::HoldNote;
                    screen.status_message = "Tool: Hold Note".to_string();
                }
                cx.notify();
                return;
            }
            "4" => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.active_tool = EditorTool::Eraser;
                    screen.status_message = "Tool: Erase".to_string();
                }
                cx.notify();
                return;
            }
            k if k.eq_ignore_ascii_case("w") => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.show_waveform = !screen.show_waveform;
                    screen.status_message = if screen.show_waveform {
                        "Waveform shown".to_string()
                    } else {
                        "Waveform hidden".to_string()
                    };
                }
                cx.notify();
                return;
            }
            k if k.eq_ignore_ascii_case("g") => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.show_beat_lines = !screen.show_beat_lines;
                    screen.status_message = if screen.show_beat_lines {
                        "Grid shown".to_string()
                    } else {
                        "Grid hidden".to_string()
                    };
                }
                cx.notify();
                return;
            }
            k if k.eq_ignore_ascii_case("i") => {
                if let Screen::Editor(ref mut screen) = app.router.current_screen {
                    screen.inspector_open = !screen.inspector_open;
                }
                cx.notify();
                return;
            }
            _ => {}
        }
    }

    if key_str == "=" || key_str == "+" || key_char == Some("+") || key_char == Some("=") {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.adjust_zoom(0.25);
            screen.status_message = format!("Zoom {:.0}%", screen.viewport.zoom_level * 100.0);
        }
        cx.notify();
        return;
    }

    if key_str == "-" || key_char == Some("-") {
        if let Screen::Editor(ref mut screen) = app.router.current_screen {
            screen.adjust_zoom(-0.25);
            screen.status_message = format!("Zoom {:.0}%", screen.viewport.zoom_level * 100.0);
        }
        cx.notify();
    }
}

/// Renders the simplified DAW-style Chart Editor workspace.
pub fn render_editor(
    screen: &EditorScreen,
    app_settings: &crate::ui::screens::settings::SettingsConfig,
    pending_action: Option<PendingEditorAction>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let vp = window.viewport_size();
    let vp_w: f32 = vp.width.into();
    let vp_h: f32 = vp.height.into();
    let lane_count = screen.lane_count();
    let metrics = EditorLayoutMetrics::compute(
        vp_w,
        vp_h,
        lane_count,
        screen.inspector_open,
        screen.show_waveform,
    );

    let active_tool = screen.active_tool;
    let is_playing = screen.editor_state.is_playing;
    let is_dirty = screen.editor_state.is_dirty;
    let cursor_ms = screen.editor_state.cursor_time_ms;
    let active_bpm = screen.editor_state.active_bpm_at(cursor_ms);
    let zoom_pct = (screen.viewport.zoom_level * 100.0).round() as u32;
    let active_div = screen.editor_state.active_division;
    let can_undo = screen.editor_state.undo_stack.can_undo();
    let can_redo = screen.editor_state.undo_stack.can_redo();
    let title = screen.editor_state.chart.metadata.title.clone();
    let mode_label = if lane_count == 7 { "7K" } else { "4K" };
    let time_readout = EditorScreen::format_time_mm_ss_ms(cursor_ms);
    let musical_readout = screen.format_musical_position(cursor_ms);

    let lane_keys: Vec<String> = if lane_count == 7 {
        app_settings.key_bindings_7k.clone()
    } else {
        app_settings.key_bindings_4k.clone()
    };

    div()
        .id("editor_root")
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .bg(rgb(0x0b0e16))
        .text_color(rgb(0xe8eef8))
        .overflow_hidden()
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            let vp = window.viewport_size();
            let px_x: f32 = event.position.x.into();
            let px_y: f32 = event.position.y.into();
            let mut should_notify = false;
            if let Screen::Editor(ref mut e) = this.router.current_screen {
                if e.unsaved_prompt_open {
                    return;
                }
                let m = EditorLayoutMetrics::compute(
                    vp.width.into(),
                    vp.height.into(),
                    e.lane_count(),
                    e.inspector_open,
                    e.show_waveform,
                );
                let was_hovering = e.hover_target.is_some();
                let was_dragging = e.active_drag != DragOperation::None;
                e.update_pointer_move(px_x, px_y, &m);
                let is_hovering = e.hover_target.is_some();
                if was_dragging && e.active_drag == DragOperation::ScrubRuler {
                    if this.editor_audio_buffer.is_some() {
                        this.audio_engine.seek(e.editor_state.cursor_time_ms);
                    }
                    this.editor_prev_playhead_ms = Some(e.editor_state.cursor_time_ms);
                }
                should_notify = was_dragging || was_hovering || is_hovering;
            }
            if should_notify {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                let vp = window.viewport_size();
                let px_x: f32 = event.position.x.into();
                let px_y: f32 = event.position.y.into();
                let mut handled = false;
                let mut placed_note = false;
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    if e.unsaved_prompt_open {
                        e.active_drag = DragOperation::None;
                        return;
                    }
                    if e.active_drag != DragOperation::None {
                        let m = EditorLayoutMetrics::compute(
                            vp.width.into(),
                            vp.height.into(),
                            e.lane_count(),
                            e.inspector_open,
                            e.show_waveform,
                        );
                        let prev_undo = e.editor_state.undo_stack.undo_count();
                        let was_place_candidate = matches!(
                            e.active_drag,
                            DragOperation::CreateHold { .. }
                                | DragOperation::BoxSelect {
                                    origin_tool: EditorTool::TapNote,
                                    ..
                                }
                        );
                        e.end_pointer_up(px_x, px_y, &m);
                        placed_note = was_place_candidate
                            && e.sfx_enabled
                            && e.editor_state.undo_stack.undo_count() > prev_undo;
                        handled = true;
                    }
                }
                if placed_note {
                    this.audio_engine.play_hitsound(0);
                }
                if handled {
                    cx.notify();
                }
            }),
        )
        // [1] TOP TRANSPORT & HEADER BAR (48px fixed)
        .child(render_header_bar(
            &title,
            mode_label,
            is_dirty,
            is_playing,
            &time_readout,
            &musical_readout,
            active_bpm,
            screen.editor_state.playback_rate,
            can_undo,
            can_redo,
            screen.inspector_open,
            cx,
        ))
        // [2..4] MIDDLE WORKSPACE (Left Tool Rail + Center Timeline + Collapsible Right Inspector)
        .child(
            div()
                .flex_1()
                .w_full()
                .flex()
                .flex_row()
                .overflow_hidden()
                // [2] LEFT TOOL RAIL (60px fixed)
                .child(render_tool_rail(active_tool, cx))
                // [3] CENTRAL TIMELINE & WAVEFORM/LANE WORKSPACE (flex_1)
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        // [3A] TIMELINE CONTROL STRIP (36px fixed)
                        .child(render_timeline_subbar(
                            active_div,
                            zoom_pct,
                            screen.show_waveform,
                            screen.show_beat_lines,
                            screen.sfx_enabled,
                            screen.follow_playhead,
                            cx,
                        ))
                        // [3B-3D] TRACK HEADERS + INTERACTIVE TIMELINE CANVAS
                        .child(render_timeline_workspace(
                            screen,
                            &metrics,
                            &lane_keys,
                            cx,
                        )),
                )
                // [4] COLLAPSIBLE RIGHT INSPECTOR (248px when open)
                .when(screen.inspector_open, |el| {
                    el.child(render_inspector_panel(screen, app_settings, cx))
                }),
        )
        // [5] BOTTOM STATUS & SHORTCUT BAR (24px fixed)
        .child(render_status_bar(&screen.status_message))
        // UNSAVED CHANGES MODAL OVERLAY (rendered last, max width 440px)
        .when(screen.unsaved_prompt_open, |el| {
            el.child(render_unsaved_modal(pending_action, cx))
        })
}

/// Renders Panel 1: Top Transport & Header Bar (`48px` fixed height).
#[allow(clippy::too_many_arguments)]
fn render_header_bar(
    title: &str,
    mode_label: &str,
    is_dirty: bool,
    is_playing: bool,
    time_readout: &str,
    musical_readout: &str,
    active_bpm: f64,
    playback_rate: f32,
    can_undo: bool,
    can_redo: bool,
    inspector_open: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let dirty_marker = if is_dirty { "*" } else { "" };

    div()
        .h(px(EditorLayoutMetrics::HEADER_HEIGHT_PX))
        .w_full()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .gap_2()
        .bg(rgb(0x111622))
        .border_b_1()
        .border_color(rgb(0x1f283b))
        // Cluster 1: Project / File (Left, <= 310px)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    div()
                        .id("ed_btn_songs")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1a2234))
                        .border_1()
                        .border_color(rgb(0x2a3650))
                        .text_xs()
                        .text_color(rgb(0xc8d4e8))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("← Songs")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                request_exit_to_song_select(this, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .max_w(px(92.0))
                        .truncate()
                        .text_xs()
                        .text_color(rgb(0xffffff))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if is_dirty { rgb(0x3a1c2e) } else { rgb(0x192538) })
                        .border_1()
                        .border_color(if is_dirty { rgb(0xff2a85) } else { rgb(0x2a3a54) })
                        .text_xs()
                        .text_color(if is_dirty { rgb(0xff77b4) } else { rgb(0x00f0ff) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(format!("{}{}", mode_label, dirty_marker)),
                )
                .child(
                    div()
                        .id("ed_btn_open")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1a2234))
                        .border_1()
                        .border_color(rgb(0x2a3650))
                        .text_xs()
                        .text_color(rgb(0xc8d4e8))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("Open")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                request_open_chart_dialog(this, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_save")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(if is_dirty { rgb(0xff2a85) } else { rgb(0x1a2234) })
                        .border_1()
                        .border_color(if is_dirty { rgb(0xff5fa3) } else { rgb(0x2a3650) })
                        .text_xs()
                        .text_color(if is_dirty { rgb(0xffffff) } else { rgb(0xc8d4e8) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("Save")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                save_editor_chart(this, false, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_save_as")
                        .px_1p5()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1a2234))
                        .border_1()
                        .border_color(rgb(0x2a3650))
                        .text_xs()
                        .text_color(rgb(0x9fb0cc))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("As")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                save_editor_chart(this, true, cx);
                            }),
                        ),
                ),
        )
        // Cluster 2: DAW Transport & Clock (Center, <= 330px)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .bg(rgb(0x0b0e16))
                .border_1()
                .border_color(rgb(0x1f283b))
                .child(
                    div()
                        .id("ed_btn_home")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x161d2d))
                        .text_xs()
                        .text_color(rgb(0xb8c6dd))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("|<")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.editor_state.cursor_time_ms = 0.0;
                                    e.viewport.scroll_start_ms =
                                        TimelineViewport::DEFAULT_SCROLL_START_MS;
                                    e.status_message = "Jumped to 00:00.000".to_string();
                                }
                                sync_audio_seek_to_cursor(this, 0.0);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_play_pause")
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if is_playing { rgb(0x00f0ff) } else { rgb(0x1b263b) })
                        .text_xs()
                        .text_color(if is_playing { rgb(0x000000) } else { rgb(0x00f0ff) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(if is_playing { "⏸" } else { "▶" })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                toggle_editor_playback(this, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_stop")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x161d2d))
                        .text_xs()
                        .text_color(rgb(0xb8c6dd))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("■")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                stop_editor_playback(this, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .w(px(68.0))
                        .px_1()
                        .text_xs()
                        .text_color(rgb(0x00f0ff))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(time_readout.to_string()),
                )
                .child(
                    div()
                        .w(px(52.0))
                        .text_xs()
                        .text_color(rgb(0x9fb0cc))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(musical_readout.to_string()),
                )
                .child(
                    div()
                        .id("ed_btn_bpm")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x161d2d))
                        .text_xs()
                        .text_color(rgb(0xffcc66))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(format!("BPM {:.1}", active_bpm))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.inspector_open = true;
                                    e.active_inspector_tab = InspectorTab::Timing;
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_rate")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x161d2d))
                        .text_xs()
                        .text_color(rgb(0xc8d4e8))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(format!("{:.2}x", playback_rate))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                let new_rate = if let Screen::Editor(ref mut e) =
                                    this.router.current_screen
                                {
                                    Some(e.cycle_playback_rate())
                                } else {
                                    None
                                };
                                if let Some(rate) = new_rate {
                                    this.audio_engine.set_playback_rate(rate as f64);
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        // Cluster 3: History, Inspector & Test Play (Right, <= 230px)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    div()
                        .id("ed_btn_undo")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1a2234))
                        .border_1()
                        .border_color(rgb(0x2a3650))
                        .text_xs()
                        .text_color(if can_undo { rgb(0xe8eef8) } else { rgb(0x4c5a73) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("Undo")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    if e.editor_state.undo() {
                                        e.status_message = "Undid edit".to_string();
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_redo")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1a2234))
                        .border_1()
                        .border_color(rgb(0x2a3650))
                        .text_xs()
                        .text_color(if can_redo { rgb(0xe8eef8) } else { rgb(0x4c5a73) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("Redo")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    if e.editor_state.redo() {
                                        e.status_message = "Redid edit".to_string();
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_inspector")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(if inspector_open { rgb(0x1d2b44) } else { rgb(0x1a2234) })
                        .border_1()
                        .border_color(if inspector_open { rgb(0x00f0ff) } else { rgb(0x2a3650) })
                        .text_xs()
                        .text_color(if inspector_open { rgb(0x00f0ff) } else { rgb(0x9fb0cc) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("Insp")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.inspector_open = !e.inspector_open;
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ed_btn_test")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x00f0ff))
                        .text_xs()
                        .text_color(rgb(0x000000))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("▶ Test")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                this.launch_editor_test_play(!event.modifiers.shift, cx);
                            }),
                        ),
                ),
        )
}

/// Renders Panel 2: Left Compact Tool Rail (`60px` fixed width).
fn render_tool_rail(active_tool: EditorTool, cx: &mut Context<AppView>) -> impl IntoElement {
    let tools = [
        (EditorTool::Select, "↖", "Sel", "1"),
        (EditorTool::TapNote, "●", "Tap", "2"),
        (EditorTool::HoldNote, "▬", "Hold", "3"),
        (EditorTool::Eraser, "✕", "Ers", "4"),
    ];

    div()
        .w(px(EditorLayoutMetrics::TOOL_RAIL_WIDTH_PX))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .py_2()
        .px_1()
        .bg(rgb(0x111622))
        .border_r_1()
        .border_color(rgb(0x1f283b))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .children(tools.into_iter().enumerate().map(|(idx, (tool, icon, label, hotkey))| {
                    let is_active = active_tool == tool;
                    let bg = if is_active {
                        rgb(0xff2a85)
                    } else {
                        rgb(0x182032)
                    };
                    let border = if is_active {
                        rgb(0xff77b4)
                    } else {
                        rgb(0x243047)
                    };
                    let text_col = if is_active {
                        rgb(0xffffff)
                    } else {
                        rgb(0x9fb0cc)
                    };

                    div()
                        .id(("ed_tool", idx))
                        .w(px(50.0))
                        .h(px(46.0))
                        .rounded_md()
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .text_color(text_col)
                        .child(div().text_sm().child(icon))
                        .child(div().text_xs().child(format!("{} {}", label, hotkey)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.active_tool = tool;
                                    e.status_message = format!("Tool: {}", label);
                                }
                                cx.notify();
                            }),
                        )
                })),
        )
        .child(
            div()
                .px_1()
                .py_1()
                .rounded_sm()
                .bg(rgb(0x0b0e16))
                .text_xs()
                .text_color(rgb(0x5d6e8c))
                .child("1-4"),
        )
}

/// Renders Panel 3A: Timeline Control Strip (`36px` fixed height).
fn render_timeline_subbar(
    active_div: GridDivision,
    zoom_pct: u32,
    show_waveform: bool,
    show_grid: bool,
    sfx_enabled: bool,
    follow_playhead: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let primary_divs = [
        GridDivision::Whole,
        GridDivision::Half,
        GridDivision::Quarter,
        GridDivision::Eighth,
        GridDivision::Sixteenth,
        GridDivision::ThirtySecond,
        GridDivision::Free,
    ];

    let is_triplet_or_fine = matches!(
        active_div,
        GridDivision::TripletEighth
            | GridDivision::Triplet16th
            | GridDivision::Triplet32nd
            | GridDivision::SixtyFourth
    );
    let tri_label = if is_triplet_or_fine {
        active_div.name()
    } else {
        "Tri"
    };
    let div_col = active_div.color_rgba();

    div()
        .h(px(EditorLayoutMetrics::SUBBAR_HEIGHT_PX))
        .w_full()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .gap_1()
        .bg(rgb(0x111622))
        .border_b_1()
        .border_color(rgb(0x1f283b))
        .overflow_hidden()
        // Left: Grid Snap Controls (all 11 GridDivisions accessible)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    div()
                        .size(px(8.0))
                        .rounded_sm()
                        .bg(rgba_tuple(div_col, 1.0))
                        .flex_shrink_0(),
                )
                .children(primary_divs.into_iter().enumerate().map(|(idx, d)| {
                    let is_sel = active_div == d;
                    let c = d.color_rgba();
                    div()
                        .id(("ed_div", idx))
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if is_sel {
                            rgba_tuple(c, 0.25)
                        } else {
                            rgb(0x182032)
                        })
                        .border_1()
                        .border_color(if is_sel {
                            rgba_tuple(c, 1.0)
                        } else {
                            rgb(0x263147)
                        })
                        .text_xs()
                        .text_color(if is_sel { rgb(0xffffff) } else { rgb(0x9fb0cc) })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(d.name())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.set_grid_division(d);
                                }
                                cx.notify();
                            }),
                        )
                }))
                .child(
                    div()
                        .id("ed_div_tri")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if is_triplet_or_fine {
                            rgba_tuple(div_col, 0.25)
                        } else {
                            rgb(0x182032)
                        })
                        .border_1()
                        .border_color(if is_triplet_or_fine {
                            rgba_tuple(div_col, 1.0)
                        } else {
                            rgb(0x263147)
                        })
                        .text_xs()
                        .text_color(if is_triplet_or_fine {
                            rgb(0xffffff)
                        } else {
                            rgb(0x9fb0cc)
                        })
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(tri_label)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.cycle_triplet_or_fine_division();
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        // Right: Zoom + Workspace Toggles
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    div()
                        .id("ed_zoom_out")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x182032))
                        .border_1()
                        .border_color(rgb(0x263147))
                        .text_xs()
                        .text_color(rgb(0xc8d4e8))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("-")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.adjust_zoom(-0.25);
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .w(px(36.0))
                        .flex()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(0x9fb0cc))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(format!("{}%", zoom_pct)),
                )
                .child(
                    div()
                        .id("ed_zoom_in")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x182032))
                        .border_1()
                        .border_color(rgb(0x263147))
                        .text_xs()
                        .text_color(rgb(0xc8d4e8))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child("+")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.adjust_zoom(0.25);
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgb(0x263147)))
                .child(render_toggle_chip("ed_tog_wave", "Wave", show_waveform, cx, |e| {
                    e.show_waveform = !e.show_waveform;
                }))
                .child(render_toggle_chip("ed_tog_grid", "Grid", show_grid, cx, |e| {
                    e.show_beat_lines = !e.show_beat_lines;
                }))
                .child(render_toggle_chip("ed_tog_sfx", "SFX", sfx_enabled, cx, |e| {
                    e.sfx_enabled = !e.sfx_enabled;
                }))
                .child(render_toggle_chip(
                    "ed_tog_follow",
                    "Follow",
                    follow_playhead,
                    cx,
                    |e| {
                        e.follow_playhead = !e.follow_playhead;
                    },
                )),
        )
}

fn render_toggle_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    cx: &mut Context<AppView>,
    toggle: fn(&mut EditorScreen),
) -> impl IntoElement {
    div()
        .id(id)
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(if active { rgb(0x153042) } else { rgb(0x182032) })
        .border_1()
        .border_color(if active { rgb(0x00f0ff) } else { rgb(0x263147) })
        .text_xs()
        .text_color(if active { rgb(0x00f0ff) } else { rgb(0x7e90ad) })
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(label)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if is_unsaved_prompt_open(this) {
                    return;
                }
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    toggle(e);
                }
                cx.notify();
            }),
        )
}

/// Renders Track Headers (`88px` width) + Interactive Timeline Canvas (`flex_1`).
fn render_timeline_workspace(
    screen: &EditorScreen,
    metrics: &EditorLayoutMetrics,
    lane_keys: &[String],
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let lane_count = screen.lane_count();
    let show_waveform = screen.show_waveform;
    let bgm_muted = screen.bgm_muted;

    div()
        .flex_1()
        .w_full()
        .flex()
        .flex_row()
        .overflow_hidden()
        // Left Track Headers Column (88px fixed)
        .child(
            div()
                .w(px(EditorLayoutMetrics::TRACK_HEADER_WIDTH_PX))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .bg(rgb(0x111622))
                .border_r_1()
                .border_color(rgb(0x1f283b))
                // Ruler Spacer (28px)
                .child(
                    div()
                        .h(px(EditorLayoutMetrics::RULER_HEIGHT_PX))
                        .w_full()
                        .flex_none()
                        .px_2()
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(rgb(0x1f283b))
                        .text_xs()
                        .text_color(rgb(0x6b7c99))
                        .child("BARS"),
                )
                // Audio Track Header (64px when waveform shown)
                .when(show_waveform, |el| {
                    el.child(
                        div()
                            .h(px(EditorLayoutMetrics::WAVEFORM_HEIGHT_PX))
                            .w_full()
                            .flex_none()
                            .px_2()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap_1()
                            .border_b_1()
                            .border_color(rgb(0x1f283b))
                            .child(div().text_xs().text_color(rgb(0x00f0ff)).child("AUDIO"))
                            .child(
                                div()
                                    .id("ed_btn_mute")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if bgm_muted { rgb(0x4b1d2e) } else { rgb(0x1a2234) })
                                    .border_1()
                                    .border_color(if bgm_muted {
                                        rgb(0xff3b6b)
                                    } else {
                                        rgb(0x2a3650)
                                    })
                                    .text_xs()
                                    .text_color(if bgm_muted {
                                        rgb(0xff9bb3)
                                    } else {
                                        rgb(0x9fb0cc)
                                    })
                                    .whitespace_nowrap()
                                    .child(if bgm_muted { "Muted" } else { "Mute" })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if is_unsaved_prompt_open(this) {
                                                return;
                                            }
                                            let muted_now = if let Screen::Editor(ref mut e) =
                                                this.router.current_screen
                                            {
                                                e.bgm_muted = !e.bgm_muted;
                                                e.status_message = if e.bgm_muted {
                                                    "BGM muted in editor".to_string()
                                                } else {
                                                    "BGM unmuted".to_string()
                                                };
                                                Some(e.bgm_muted)
                                            } else {
                                                None
                                            };
                                            if let Some(m) = muted_now {
                                                let vol = if m {
                                                    0.0
                                                } else {
                                                    this.router.settings.bgm_volume
                                                };
                                                this.audio_engine.set_song_volume(vol);
                                            }
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                })
                // Lane Headers (flex_1 split equally across lane_count)
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .flex_col()
                        .children((0..lane_count).map(|lane_idx| {
                            let col = editor_lane_color(lane_count, lane_idx as u32);
                            let key_label = lane_keys
                                .get(lane_idx)
                                .cloned()
                                .unwrap_or_else(|| format!("{}", lane_idx + 1));
                            div()
                                .flex_1()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px_2()
                                .border_b_1()
                                .border_color(rgb(0x182032))
                                .bg(if lane_idx % 2 == 0 {
                                    rgb(0x111622)
                                } else {
                                    rgb(0x0f141f)
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .w(px(3.0))
                                                .h(px(18.0))
                                                .rounded_sm()
                                                .bg(rgba_tuple(col, 1.0)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0xdbe5f5))
                                                .child(format!("L{}", lane_idx + 1)),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_1()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x182032))
                                        .text_xs()
                                        .text_color(rgb(0x7e90ad))
                                        .child(key_label),
                                )
                        })),
                ),
        )
        // Right Interactive Timeline Canvas Stack (flex_1)
        .child(render_timeline_canvas_column(screen, metrics, cx))
}

/// Renders the shared time-axis Ruler + Waveform + Note Lanes interactive container.
fn render_timeline_canvas_column(
    screen: &EditorScreen,
    metrics: &EditorLayoutMetrics,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let viewport = screen.viewport;
    let cursor_ms = screen.editor_state.cursor_time_ms;
    let timing_points = screen.editor_state.chart.timing_points.clone();
    let notes = screen.editor_state.chart.notes.clone();
    let selected_ids = screen.editor_state.selected_note_ids.clone();
    let active_div = screen.editor_state.active_division;
    let active_tool = screen.active_tool;
    let show_grid = screen.show_beat_lines;
    let show_waveform = screen.show_waveform;
    let lane_count = screen.lane_count();
    let hover_target = screen.hover_target.clone();
    let active_drag = screen.active_drag.clone();
    let waveform_data = screen.editor_state.waveform_track.data.clone();
    let waveform_empty = screen.editor_state.waveform_track.is_empty();

    // Compute visible bar label positions for the ruler (absolute-positioned divs).
    let ruler_w = metrics.ruler_rect.width.max(1.0);
    let vis_start_ms = viewport.scroll_start_ms;
    let vis_end_ms = vis_start_ms + viewport.visible_duration_ms(ruler_w);
    let bar_labels = compute_visible_bar_labels(&timing_points, &viewport, ruler_w, vis_start_ms, vis_end_ms);

    let tp_for_ruler = timing_points.clone();
    let tp_for_lanes = timing_points;

    div()
        .id("ed_timeline_interactive")
        .flex_1()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(0x080b11))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if is_unsaved_prompt_open(this) {
                    return;
                }
                let vp = window.viewport_size();
                let px_x: f32 = event.position.x.into();
                let px_y: f32 = event.position.y.into();
                let mut scrubbed = false;
                let mut new_cursor = 0.0;
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    let m = EditorLayoutMetrics::compute(
                        vp.width.into(),
                        vp.height.into(),
                        e.lane_count(),
                        e.inspector_open,
                        e.show_waveform,
                    );
                    e.begin_pointer_down(px_x, px_y, &m, event.modifiers.shift);
                    if e.active_drag == DragOperation::ScrubRuler {
                        scrubbed = true;
                        new_cursor = e.editor_state.cursor_time_ms;
                    }
                }
                if scrubbed {
                    sync_audio_seek_to_cursor(this, new_cursor);
                }
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                let vp = window.viewport_size();
                let px_x: f32 = event.position.x.into();
                let px_y: f32 = event.position.y.into();
                let mut handled = false;
                let mut placed_note = false;
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    if e.unsaved_prompt_open {
                        e.active_drag = DragOperation::None;
                        return;
                    }
                    if e.active_drag != DragOperation::None {
                        let m = EditorLayoutMetrics::compute(
                            vp.width.into(),
                            vp.height.into(),
                            e.lane_count(),
                            e.inspector_open,
                            e.show_waveform,
                        );
                        let prev_undo = e.editor_state.undo_stack.undo_count();
                        let was_place_candidate = matches!(
                            e.active_drag,
                            DragOperation::CreateHold { .. }
                                | DragOperation::BoxSelect {
                                    origin_tool: EditorTool::TapNote,
                                    ..
                                }
                        );
                        e.end_pointer_up(px_x, px_y, &m);
                        placed_note = was_place_candidate
                            && e.sfx_enabled
                            && e.editor_state.undo_stack.undo_count() > prev_undo;
                        handled = true;
                    }
                }
                if placed_note {
                    this.audio_engine.play_hitsound(0);
                }
                if handled {
                    cx.notify();
                }
            }),
        )
        .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
            if is_unsaved_prompt_open(this) {
                return;
            }
            let vp = window.viewport_size();
            let px_x: f32 = event.position.x.into();
            let delta = event.delta.pixel_delta(px(24.0));
            let dx: f32 = delta.x.into();
            let dy: f32 = delta.y.into();
            let cmd_or_ctrl = event.modifiers.platform || event.modifiers.control;

            if let Screen::Editor(ref mut e) = this.router.current_screen {
                let m = EditorLayoutMetrics::compute(
                    vp.width.into(),
                    vp.height.into(),
                    e.lane_count(),
                    e.inspector_open,
                    e.show_waveform,
                );
                if cmd_or_ctrl {
                    if dy.abs() > 0.01 {
                        let factor = (1.0 + dy * 0.004).clamp(0.75, 1.35);
                        let new_zoom = e.viewport.zoom_level * factor;
                        e.viewport.zoom_around_x(new_zoom, px_x, m.lanes_rect.x);
                        e.editor_state.zoom_level = e.viewport.zoom_level;
                        e.status_message =
                            format!("Zoom {:.0}%", e.viewport.zoom_level * 100.0);
                    }
                } else {
                    if dx.abs() > 0.01 {
                        e.viewport.pan_by_px(-dx);
                    }
                    if dy.abs() > 0.01 {
                        e.viewport.pan_by_px(-dy);
                    }
                }
            }
            cx.notify();
        }))
        // [3B] BEAT / MEASURE RULER (28px fixed)
        .child(
            div()
                .h(px(EditorLayoutMetrics::RULER_HEIGHT_PX))
                .w_full()
                .flex_none()
                .relative()
                .overflow_hidden()
                .border_b_1()
                .border_color(rgb(0x1f283b))
                .child(
                    canvas(
                        move |_, _, _| (),
                        move |bounds, (), window, _| {
                            paint_ruler_canvas(
                                bounds,
                                &viewport,
                                cursor_ms,
                                &tp_for_ruler,
                                window,
                            );
                        },
                    )
                    .size_full(),
                )
                .children(bar_labels.into_iter().map(|label| {
                    let text_col = if label.is_bpm_marker {
                        rgb(0xffcc66)
                    } else {
                        rgb(0x8899aa)
                    };
                    let base = div()
                        .absolute()
                        .top(px(label.top_px))
                        .left(px(label.x_rel))
                        .text_color(text_col)
                        .whitespace_nowrap()
                        .child(label.text);
                    if label.is_bpm_marker {
                        base.text_size(px(9.0)).into_any_element()
                    } else {
                        base.text_xs().into_any_element()
                    }
                })),
        )
        // [3C] WAVEFORM TRACK (64px fixed, collapsible)
        .when(show_waveform, |el| {
            el.child(
                div()
                    .h(px(EditorLayoutMetrics::WAVEFORM_HEIGHT_PX))
                    .w_full()
                    .flex_none()
                    .relative()
                    .overflow_hidden()
                    .border_b_1()
                    .border_color(rgb(0x1f283b))
                    .child(
                        canvas(
                            move |_, _, _| (),
                            move |bounds, (), window, _| {
                                paint_waveform_canvas(
                                    bounds,
                                    &viewport,
                                    cursor_ms,
                                    waveform_data.as_ref(),
                                    window,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .when(waveform_empty, |wf_el| {
                        wf_el.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(0x4f5f7a))
                                .child("No audio waveform loaded"),
                        )
                    }),
            )
        })
        // [3D] LANE TRACKS (flex_1)
        .child(
            div()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .child(
                    canvas(
                        move |_, _, _| (),
                        move |bounds, (), window, _| {
                            paint_lanes_canvas(
                                bounds,
                                &viewport,
                                cursor_ms,
                                lane_count,
                                &tp_for_lanes,
                                &notes,
                                &selected_ids,
                                active_div,
                                active_tool,
                                show_grid,
                                hover_target.as_ref(),
                                &active_drag,
                                window,
                            );
                        },
                    )
                    .size_full(),
                ),
        )
}

/// Computes visible bar number and BPM marker label positions on separate vertical rows
/// inside the 28px Beat/Measure Ruler so bar numbers and BPM badges never overlap.
fn compute_visible_bar_labels(
    timing_points: &[TimingPoint],
    viewport: &TimelineViewport,
    ruler_width: f32,
    vis_start_ms: f64,
    vis_end_ms: f64,
) -> Vec<RulerLabel> {
    let mut labels = Vec::new();
    let timing_map = TimingMap::new(timing_points);
    let tps = &timing_map.timing_points;
    let px_per_ms = viewport.px_per_ms();

    let mut bar_base: i64 = 1;
    for (seg_idx, tp) in tps.iter().enumerate() {
        let seg_start_ms = tp.time_ms;
        let seg_end_ms = if seg_idx + 1 < tps.len() {
            tps[seg_idx + 1].time_ms
        } else {
            f64::INFINITY
        };

        let num = tp.time_signature.0.max(1) as f64;
        let den = tp.time_signature.1.max(1) as f64;
        let ms_per_beat = (4.0 / den) * (60000.0 / tp.bpm);
        let ms_per_bar = num * ms_per_beat;
        let px_per_bar = ms_per_bar * px_per_ms;

        // Determine bar step so bar labels never crowd horizontally.
        let bar_step: i64 = if px_per_bar < 14.0 {
            8
        } else if px_per_bar < 28.0 {
            4
        } else if px_per_bar < 48.0 {
            2
        } else {
            1
        };

        let seg_bars = if seg_idx + 1 < tps.len() {
            let delta_qb =
                (timing_map.accumulated_beats[seg_idx + 1] - timing_map.accumulated_beats[seg_idx])
                    .max(0.0);
            let seg_ts_beats = delta_qb * (den / 4.0);
            ((seg_ts_beats / num) - 1e-6).max(0.0).ceil() as i64
        } else {
            i64::MAX / 4
        };

        if seg_end_ms > vis_start_ms && seg_start_ms < vis_end_ms && ms_per_bar > 0.0 {
            let first_bar_offset = if vis_start_ms > seg_start_ms {
                ((vis_start_ms - seg_start_ms) / ms_per_bar).floor() as i64
            } else {
                0
            };
            let last_bar_offset = if seg_end_ms.is_finite() {
                (((vis_end_ms.min(seg_end_ms) - seg_start_ms) / ms_per_bar).ceil() as i64)
                    .min(seg_bars.saturating_sub(1))
            } else {
                ((vis_end_ms - seg_start_ms) / ms_per_bar).ceil() as i64
            };

            let mut offset = first_bar_offset.max(0);
            let mut emitted = 0;
            while offset <= last_bar_offset && emitted < 200 {
                let bar_num = bar_base + offset;
                if offset % bar_step == 0 {
                    let bar_ms = seg_start_ms + offset as f64 * ms_per_bar;
                    if bar_ms < seg_end_ms - 1e-3 {
                        let x_rel = viewport.time_to_x(bar_ms, 0.0) + 4.0;
                        if x_rel >= -8.0 && x_rel <= ruler_width - 14.0 {
                            labels.push(RulerLabel {
                                x_rel: x_rel.max(2.0),
                                top_px: 1.0,
                                text: format!("{}", bar_num),
                                is_bpm_marker: false,
                            });
                            emitted += 1;
                        }
                    }
                }
                offset += 1;
            }
        }

        // BPM marker badge placed on the lower row (top_px = 14.0) so it never collides with bar numbers.
        if seg_idx > 0 && tp.time_ms >= vis_start_ms && tp.time_ms <= vis_end_ms {
            let x_rel = viewport.time_to_x(tp.time_ms, 0.0) + 4.0;
            if x_rel >= 0.0 && x_rel <= ruler_width - 48.0 {
                labels.push(RulerLabel {
                    x_rel,
                    top_px: 14.0,
                    text: format!("{:.0}BPM", tp.bpm),
                    is_bpm_marker: true,
                });
            }
        }

        bar_base += seg_bars;
    }

    labels
}

/// Paints measure ticks, beat ticks, timing point markers, and playhead cap on the Ruler canvas.
fn paint_ruler_canvas(
    bounds: Bounds<gpui::Pixels>,
    viewport: &TimelineViewport,
    cursor_ms: f64,
    timing_points: &[TimingPoint],
    window: &mut Window,
) {
    let origin_x: f32 = bounds.left().into();
    let top_y: f32 = bounds.top().into();
    let width: f32 = bounds.size.width.into();
    let height: f32 = bounds.size.height.into();
    let right_x = origin_x + width;

    window.paint_quad(fill(
        bounds,
        gpui::Rgba {
            r: 0.047,
            g: 0.063,
            b: 0.102,
            a: 1.0,
        },
    ));

    let vis_start = viewport.scroll_start_ms;
    let vis_end = vis_start + viewport.visible_duration_ms(width);
    let timing_map = TimingMap::new(timing_points);
    let tps = &timing_map.timing_points;
    let px_per_ms = viewport.px_per_ms();

    for (seg_idx, tp) in tps.iter().enumerate() {
        let seg_start_ms = tp.time_ms;
        let seg_end_ms = if seg_idx + 1 < tps.len() {
            tps[seg_idx + 1].time_ms
        } else {
            f64::INFINITY
        };
        if seg_end_ms < vis_start || seg_start_ms > vis_end {
            continue;
        }
        let num = tp.time_signature.0.max(1) as f64;
        let den = tp.time_signature.1.max(1) as f64;
        let ms_per_beat = (4.0 / den) * (60000.0 / tp.bpm);
        let ms_per_bar = num * ms_per_beat;
        if ms_per_beat <= 0.0 || ms_per_bar <= 0.0 {
            continue;
        }

        let draw_beats = ms_per_beat * px_per_ms >= 8.0;
        let step_ms = if draw_beats { ms_per_beat } else { ms_per_bar };

        let first_step = ((vis_start.max(seg_start_ms) - seg_start_ms) / step_ms).floor().max(0.0) as i64;
        let last_step = ((vis_end.min(seg_end_ms) - seg_start_ms) / step_ms).ceil() as i64;
        let num_i = num.round().max(1.0) as i64;

        let mut step = first_step;
        let mut count = 0;
        while step <= last_step && count < 600 {
            let t = seg_start_ms + step as f64 * step_ms;
            if t < seg_end_ms - 1e-3 {
                let x = viewport.time_to_x(t, origin_x);
                if x >= origin_x && x <= right_x {
                    let is_bar = !draw_beats || (step % num_i == 0);
                    let tick_h = if is_bar { height * 0.75 } else { height * 0.35 };
                    let tick_col = if is_bar {
                        gpui::Rgba {
                            r: 0.55,
                            g: 0.65,
                            b: 0.80,
                            a: 0.8,
                        }
                    } else {
                        gpui::Rgba {
                            r: 0.25,
                            g: 0.32,
                            b: 0.44,
                            a: 0.65,
                        }
                    };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(x), px(top_y + height - tick_h)),
                            size(px(1.0), px(tick_h)),
                        ),
                        tick_col,
                    ));
                }
            }
            step += 1;
            count += 1;
        }

        // Timing point flag indicator
        let tp_x = viewport.time_to_x(tp.time_ms, origin_x);
        if tp_x >= origin_x && tp_x <= right_x - 3.0 {
            window.paint_quad(fill(
                Bounds::new(point(px(tp_x), px(top_y)), size(px(3.0), px(height))),
                gpui::Rgba {
                    r: 1.0,
                    g: 0.72,
                    b: 0.15,
                    a: 0.9,
                },
            ));
        }
    }

    // Playhead cap + line on Ruler
    let ph_x = viewport.time_to_x(cursor_ms, origin_x);
    if ph_x >= origin_x && ph_x <= right_x {
        let cap_x = (ph_x - 5.0).max(origin_x);
        let cap_w = ((ph_x + 5.0).min(right_x) - cap_x).max(2.0);
        window.paint_quad(fill(
            Bounds::new(point(px(cap_x), px(top_y)), size(px(cap_w), px(7.0))),
            gpui::Rgba {
                r: 0.0,
                g: 0.941,
                b: 1.0,
                a: 1.0,
            },
        ));
        let line_x = ph_x.clamp(origin_x, (right_x - 2.0).max(origin_x));
        window.paint_quad(fill(
            Bounds::new(point(px(line_x), px(top_y)), size(px(2.0), px(height))),
            gpui::Rgba {
                r: 0.0,
                g: 0.941,
                b: 1.0,
                a: 1.0,
            },
        ));
    }
}

/// Paints the centered symmetric peak + RMS audio waveform and playhead line.
fn paint_waveform_canvas(
    bounds: Bounds<gpui::Pixels>,
    viewport: &TimelineViewport,
    cursor_ms: f64,
    waveform_data: Option<&crate::audio::buffer::WaveformData>,
    window: &mut Window,
) {
    let origin_x: f32 = bounds.left().into();
    let top_y: f32 = bounds.top().into();
    let width: f32 = bounds.size.width.into();
    let height: f32 = bounds.size.height.into();
    let right_x = origin_x + width;
    let center_y = top_y + height * 0.5;

    window.paint_quad(fill(
        bounds,
        gpui::Rgba {
            r: 0.031,
            g: 0.043,
            b: 0.067,
            a: 1.0,
        },
    ));

    // Center axis line
    window.paint_quad(fill(
        Bounds::new(point(px(origin_x), px(center_y)), size(px(width), px(1.0))),
        gpui::Rgba {
            r: 0.14,
            g: 0.20,
            b: 0.30,
            a: 0.7,
        },
    ));

    if let Some(data) = waveform_data {
        if !data.bins.is_empty() && data.bin_duration_ms > 0.0 {
            let max_half_h = (height * 0.44).max(2.0);
            let bar_step_px = 2.0_f32;
            let num_cols = (width / bar_step_px).ceil() as usize;

            for col_idx in 0..num_cols {
                let x_rel = col_idx as f32 * bar_step_px;
                let col_x = origin_x + x_rel;
                let col_w = bar_step_px.min(right_x - col_x);
                if col_w <= 0.0 {
                    break;
                }

                let t0 = viewport.x_to_time(col_x, origin_x);
                let t1 = viewport.x_to_time(col_x + col_w, origin_x);
                if t1 <= 0.0 {
                    continue;
                }

                let b0 = (t0.max(0.0) / data.bin_duration_ms).floor() as usize;
                let b1 = ((t1.max(0.0) / data.bin_duration_ms).ceil() as usize).max(b0 + 1);
                if b0 >= data.bins.len() {
                    break;
                }
                let end_b = b1.min(data.bins.len());

                let mut peak = 0.0_f32;
                let mut rms = 0.0_f32;
                for bin in &data.bins[b0..end_b] {
                    if bin.peak > peak {
                        peak = bin.peak;
                    }
                    if bin.rms > rms {
                        rms = bin.rms;
                    }
                }

                let peak_h = (peak.clamp(0.0, 1.0) * max_half_h).max(1.0);
                let rms_h = (rms.clamp(0.0, 1.0) * max_half_h).max(0.5);

                window.paint_quad(fill(
                    Bounds::new(
                        point(px(col_x), px(center_y - peak_h)),
                        size(px((col_w - 0.5).max(1.0)), px(peak_h * 2.0)),
                    ),
                    gpui::Rgba {
                        r: 0.16,
                        g: 0.42,
                        b: 0.58,
                        a: 0.65,
                    },
                ));

                if rms_h > 0.8 {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(col_x), px(center_y - rms_h)),
                            size(px((col_w - 0.5).max(1.0)), px(rms_h * 2.0)),
                        ),
                        gpui::Rgba {
                            r: 0.0,
                            g: 0.78,
                            b: 0.90,
                            a: 0.85,
                        },
                    ));
                }
            }
        }
    }

    // Playhead line across waveform
    let ph_x = viewport.time_to_x(cursor_ms, origin_x);
    if ph_x >= origin_x && ph_x <= right_x {
        let line_x = ph_x.clamp(origin_x, (right_x - 2.0).max(origin_x));
        window.paint_quad(fill(
            Bounds::new(point(px(line_x), px(top_y)), size(px(2.0), px(height))),
            gpui::Rgba {
                r: 0.0,
                g: 0.941,
                b: 1.0,
                a: 0.95,
            },
        ));
    }
}

/// Paints alternating measure bands, lane stripes, snap grid lines, notes, ghosts, drag previews, and playhead.
#[allow(clippy::too_many_arguments)]
fn paint_lanes_canvas(
    bounds: Bounds<gpui::Pixels>,
    viewport: &TimelineViewport,
    cursor_ms: f64,
    lane_count: usize,
    timing_points: &[TimingPoint],
    notes: &[crate::core::chart::Note],
    selected_ids: &std::collections::HashSet<u64>,
    active_div: GridDivision,
    active_tool: EditorTool,
    show_grid: bool,
    hover_target: Option<&crate::ui::screens::editor::HoverTarget>,
    active_drag: &DragOperation,
    window: &mut Window,
) {
    let origin_x: f32 = bounds.left().into();
    let origin_y: f32 = bounds.top().into();
    let width: f32 = bounds.size.width.into();
    let height: f32 = bounds.size.height.into();
    let right_x = origin_x + width;
    let lane_h = height / lane_count.max(1) as f32;

    // 1. Base lane stripes
    for lane_idx in 0..lane_count {
        let y0 = origin_y + lane_idx as f32 * lane_h;
        let bg = if lane_idx % 2 == 0 {
            gpui::Rgba {
                r: 0.055,
                g: 0.075,
                b: 0.125,
                a: 1.0,
            }
        } else {
            gpui::Rgba {
                r: 0.043,
                g: 0.059,
                b: 0.098,
                a: 1.0,
            }
        };
        window.paint_quad(fill(
            Bounds::new(point(px(origin_x), px(y0)), size(px(width), px(lane_h))),
            bg,
        ));
    }

    let vis_start = viewport.scroll_start_ms;
    let vis_end = vis_start + viewport.visible_duration_ms(width);
    let px_per_ms = viewport.px_per_ms();
    let timing_map = TimingMap::new(timing_points);
    let tps = &timing_map.timing_points;

    // 2. Alternating measure bands & snap grid lines
    if show_grid {
        let div_denom = active_div.denominator();
        let div_color = active_div.color_rgba();

        for (seg_idx, tp) in tps.iter().enumerate() {
            let seg_start_ms = tp.time_ms;
            let seg_end_ms = if seg_idx + 1 < tps.len() {
                tps[seg_idx + 1].time_ms
            } else {
                f64::INFINITY
            };
            if seg_end_ms < vis_start || seg_start_ms > vis_end {
                continue;
            }

            let num = tp.time_signature.0.max(1) as f64;
            let den = tp.time_signature.1.max(1) as f64;
            let ms_per_beat = (4.0 / den) * (60000.0 / tp.bpm);
            let ms_per_bar = num * ms_per_beat;
            if ms_per_beat <= 0.0 || ms_per_bar <= 0.0 {
                continue;
            }

            // Measure band shading (odd bars slightly lighter)
            let first_bar = ((vis_start.max(seg_start_ms) - seg_start_ms) / ms_per_bar)
                .floor()
                .max(0.0) as i64;
            let last_bar = ((vis_end.min(seg_end_ms) - seg_start_ms) / ms_per_bar).ceil() as i64;
            for b in first_bar..=last_bar.min(first_bar + 200) {
                if b % 2 == 1 {
                    let b_start = (seg_start_ms + b as f64 * ms_per_bar).max(seg_start_ms);
                    let b_end = (seg_start_ms + (b + 1) as f64 * ms_per_bar).min(seg_end_ms);
                    let x0 = viewport.time_to_x(b_start, origin_x).max(origin_x);
                    let x1 = viewport.time_to_x(b_end, origin_x).min(right_x);
                    if x1 > x0 {
                        window.paint_quad(fill(
                            Bounds::new(point(px(x0), px(origin_y)), size(px(x1 - x0), px(height))),
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 0.018,
                            },
                        ));
                    }
                }
            }

            // Subdivision lines for active GridDivision (when denominator > 0)
            if div_denom > 0 {
                let sub_ms = 240_000.0 / (tp.bpm * div_denom as f64);
                if sub_ms > 0.0 && sub_ms * px_per_ms >= 5.0 {
                    let first_sub = ((vis_start.max(seg_start_ms) - seg_start_ms) / sub_ms)
                        .floor()
                        .max(0.0) as i64;
                    let last_sub =
                        ((vis_end.min(seg_end_ms) - seg_start_ms) / sub_ms).ceil() as i64;
                    let mut s = first_sub;
                    let mut count = 0;
                    while s <= last_sub && count < 600 {
                        let t = seg_start_ms + s as f64 * sub_ms;
                        if t < seg_end_ms - 1e-3 {
                            let x = viewport.time_to_x(t, origin_x);
                            if x >= origin_x && x <= right_x {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(x), px(origin_y)),
                                        size(px(1.0), px(height)),
                                    ),
                                    rgba_tuple(div_color, 0.16),
                                ));
                            }
                        }
                        s += 1;
                        count += 1;
                    }
                }
            }

            // Beat lines (medium) & Measure lines (bright)
            let draw_beats = ms_per_beat * px_per_ms >= 8.0;
            let step_ms = if draw_beats { ms_per_beat } else { ms_per_bar };
            let first_step = ((vis_start.max(seg_start_ms) - seg_start_ms) / step_ms)
                .floor()
                .max(0.0) as i64;
            let last_step = ((vis_end.min(seg_end_ms) - seg_start_ms) / step_ms).ceil() as i64;
            let num_i = num.round().max(1.0) as i64;
            let mut step = first_step;
            let mut count = 0;
            while step <= last_step && count < 600 {
                let t = seg_start_ms + step as f64 * step_ms;
                if t < seg_end_ms - 1e-3 {
                    let x = viewport.time_to_x(t, origin_x);
                    if x >= origin_x && x <= right_x {
                        let is_bar = !draw_beats || (step % num_i == 0);
                        let line_col = if is_bar {
                            gpui::Rgba {
                                r: 0.72,
                                g: 0.80,
                                b: 0.92,
                                a: 0.45,
                            }
                        } else {
                            gpui::Rgba {
                                r: 0.42,
                                g: 0.52,
                                b: 0.68,
                                a: 0.25,
                            }
                        };
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(x), px(origin_y)),
                                size(px(if is_bar { 1.5 } else { 1.0 }), px(height)),
                            ),
                            line_col,
                        ));
                    }
                }
                step += 1;
                count += 1;
            }

            // Timing point change accent line
            if seg_idx > 0 {
                let tp_x = viewport.time_to_x(tp.time_ms, origin_x);
                if tp_x >= origin_x && tp_x <= right_x {
                    window.paint_quad(fill(
                        Bounds::new(point(px(tp_x), px(origin_y)), size(px(2.0), px(height))),
                        gpui::Rgba {
                            r: 1.0,
                            g: 0.72,
                            b: 0.15,
                            a: 0.45,
                        },
                    ));
                }
            }
        }
    }

    // 3. Horizontal lane dividers
    for lane_idx in 1..lane_count {
        let y = origin_y + lane_idx as f32 * lane_h;
        window.paint_quad(fill(
            Bounds::new(point(px(origin_x), px(y)), size(px(width), px(1.0))),
            gpui::Rgba {
                r: 0.12,
                g: 0.16,
                b: 0.24,
                a: 0.9,
            },
        ));
    }

    // 4. Notes (clamped strictly to bounds)
    let note_pad_y = (lane_h * 0.16).clamp(3.0, 12.0);
    let note_h = (lane_h - note_pad_y * 2.0).max(8.0);
    let hovered_id = hover_target.and_then(|h| h.hovered_note_id);
    let hovering_tail = hover_target.is_some_and(|h| h.is_hold_tail_handle);

    for note in notes {
        if note.lane as usize >= lane_count {
            continue;
        }
        let note_start = note.time_ms;
        let note_end = note.end_time_ms();
        if note_end < vis_start - 100.0 || note_start > vis_end + 100.0 {
            continue;
        }

        let lane_y = origin_y + note.lane as f32 * lane_h;
        let note_y = lane_y + (lane_h - note_h) * 0.5;
        let col = editor_lane_color(lane_count, note.lane);
        let is_selected = selected_ids.contains(&note.id);
        let is_hovered = hovered_id == Some(note.id);

        match note.note_type {
            NoteType::Tap => {
                let cx_px = viewport.time_to_x(note_start, origin_x);
                let half_w = 8.0_f32;
                let left = (cx_px - half_w).max(origin_x);
                let right = (cx_px + half_w).min(right_x);
                if right <= left {
                    continue;
                }
                let border_col = if is_selected {
                    gpui::Rgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    }
                } else if is_hovered {
                    gpui::Rgba {
                        r: 0.85,
                        g: 0.95,
                        b: 1.0,
                        a: 0.9,
                    }
                } else {
                    rgba_tuple(col, 1.0)
                };
                window.paint_quad(quad(
                    Bounds::new(point(px(left), px(note_y)), size(px(right - left), px(note_h))),
                    px(4.0),
                    rgba_tuple(col, 0.92),
                    px(if is_selected { 2.0 } else { 1.0 }),
                    border_col,
                    BorderStyle::Solid,
                ));

                // Custom hitsound badge (small gold dot)
                if note.sound_effect.is_some() && (right - left) >= 8.0 {
                    let dot_x = ((left + right) * 0.5 - 2.5).clamp(origin_x, right_x - 5.0);
                    let dot_y = note_y + note_h * 0.5 - 2.5;
                    window.paint_quad(fill(
                        Bounds::new(point(px(dot_x), px(dot_y)), size(px(5.0), px(5.0))),
                        gpui::Rgba {
                            r: 1.0,
                            g: 0.85,
                            b: 0.15,
                            a: 1.0,
                        },
                    ));
                }
            }
            NoteType::Hold { .. } => {
                let x0_raw = viewport.time_to_x(note_start, origin_x);
                let x1_raw = viewport.time_to_x(note_end, origin_x);
                let left = x0_raw.max(origin_x);
                let right = x1_raw.min(right_x);
                if right <= left {
                    continue;
                }
                let body_w = (right - left).max(2.0);
                let body_border = if is_selected {
                    gpui::Rgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    }
                } else {
                    rgba_tuple(col, 0.75)
                };

                // Hold body span
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(left), px(note_y + 2.0)),
                        size(px(body_w), px((note_h - 4.0).max(4.0))),
                    ),
                    px(3.0),
                    rgba_tuple(col, 0.35),
                    px(if is_selected { 2.0 } else { 1.0 }),
                    body_border,
                    BorderStyle::Solid,
                ));

                // Bright head cap
                if x0_raw >= origin_x - 8.0 && x0_raw <= right_x {
                    let h_left = (x0_raw - 4.0).max(origin_x);
                    let h_right = (x0_raw + 6.0).min(right_x);
                    if h_right > h_left {
                        window.paint_quad(quad(
                            Bounds::new(
                                point(px(h_left), px(note_y)),
                                size(px(h_right - h_left), px(note_h)),
                            ),
                            px(3.0),
                            rgba_tuple(col, 0.96),
                            px(if is_selected { 1.5 } else { 0.0 }),
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 1.0,
                            },
                            BorderStyle::Solid,
                        ));
                    }
                }

                // Tail cap & draggable resize grip
                if x1_raw >= origin_x && x1_raw <= right_x + 8.0 {
                    let grip_active = (is_hovered && hovering_tail)
                        || matches!(
                            active_drag,
                            DragOperation::ResizeHold { note_id, .. } if *note_id == note.id
                        );
                    let t_left = (x1_raw - 6.0).max(origin_x);
                    let t_right = (x1_raw + 3.0).min(right_x);
                    if t_right > t_left {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(t_left), px(note_y + 1.0)),
                                size(px(t_right - t_left), px((note_h - 2.0).max(4.0))),
                            ),
                            if grip_active || is_selected {
                                gpui::Rgba {
                                    r: 1.0,
                                    g: 1.0,
                                    b: 1.0,
                                    a: 0.95,
                                }
                            } else {
                                rgba_tuple(col, 0.85)
                            },
                        ));
                    }
                }
            }
        }
    }

    // 5. Hover ghost & active drag previews
    match active_drag {
        DragOperation::CreateHold {
            lane,
            anchor_ms,
            current_ms,
        } => {
            if (*lane as usize) < lane_count {
                let s_ms = anchor_ms.min(*current_ms).max(0.0);
                let e_ms = anchor_ms.max(*current_ms).max(s_ms + 50.0);
                let x0 = viewport.time_to_x(s_ms, origin_x).max(origin_x);
                let x1 = viewport.time_to_x(e_ms, origin_x).min(right_x);
                if x1 > x0 {
                    let col = editor_lane_color(lane_count, *lane);
                    let y = origin_y + *lane as f32 * lane_h + (lane_h - note_h) * 0.5;
                    window.paint_quad(quad(
                        Bounds::new(point(px(x0), px(y)), size(px(x1 - x0), px(note_h))),
                        px(4.0),
                        rgba_tuple(col, 0.45),
                        px(1.5),
                        gpui::Rgba {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 0.9,
                        },
                        BorderStyle::Solid,
                    ));
                }
            }
        }
        DragOperation::MoveNote {
            note_id,
            orig_lane,
            orig_time_ms,
            moving_notes,
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            let fallback = [(*note_id, *orig_lane, *orig_time_ms)];
            let targets: &[(u64, u32, f64)] = if moving_notes.is_empty() {
                &fallback
            } else {
                moving_notes.as_slice()
            };
            let max_lane_i32 = (lane_count as i32 - 1).max(0);
            for &(id, n_orig_lane, n_orig_time_ms) in targets {
                let target_lane =
                    (n_orig_lane as i32 + *current_delta_lane).clamp(0, max_lane_i32) as u32;
                if (target_lane as usize) < lane_count {
                    let target_t = (n_orig_time_ms + *current_delta_ms).max(0.0);
                    let dur_ms = notes
                        .iter()
                        .find(|n| n.id == id)
                        .map(|n| n.duration_ms())
                        .unwrap_or(0.0);
                    let x0 = viewport.time_to_x(target_t, origin_x);
                    let (left, right) = if dur_ms > 0.0 {
                        (
                            x0.max(origin_x),
                            viewport.time_to_x(target_t + dur_ms, origin_x).min(right_x),
                        )
                    } else {
                        ((x0 - 8.0).max(origin_x), (x0 + 8.0).min(right_x))
                    };
                    if right > left {
                        let y = origin_y + target_lane as f32 * lane_h + (lane_h - note_h) * 0.5;
                        window.paint_quad(quad(
                            Bounds::new(point(px(left), px(y)), size(px(right - left), px(note_h))),
                            px(4.0),
                            gpui::Rgba {
                                r: 0.0,
                                g: 0.941,
                                b: 1.0,
                                a: 0.25,
                            },
                            px(1.5),
                            gpui::Rgba {
                                r: 0.0,
                                g: 0.941,
                                b: 1.0,
                                a: 0.95,
                            },
                            BorderStyle::Dashed,
                        ));
                    }
                }
            }
        }
        DragOperation::ResizeHold { note_id, .. } => {
            if let (Some(ht), Some(note)) = (hover_target, notes.iter().find(|n| n.id == *note_id)) {
                if (note.lane as usize) < lane_count {
                    let end_ms = ht.snapped_time_ms.max(note.time_ms + 50.0);
                    let left = viewport.time_to_x(note.time_ms, origin_x).max(origin_x);
                    let right = viewport.time_to_x(end_ms, origin_x).min(right_x);
                    if right > left {
                        let y = origin_y + note.lane as f32 * lane_h + (lane_h - note_h) * 0.5;
                        window.paint_quad(quad(
                            Bounds::new(point(px(left), px(y)), size(px(right - left), px(note_h))),
                            px(4.0),
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 0.20,
                            },
                            px(1.5),
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 0.9,
                            },
                            BorderStyle::Dashed,
                        ));
                    }
                }
            }
        }
        DragOperation::BoxSelect {
            start_y,
            current_y,
            start_time_ms,
            current_time_ms,
            has_dragged,
            ..
        } => {
            if *has_dragged {
                let mut x0 = viewport
                    .time_to_x(start_time_ms.min(*current_time_ms), origin_x)
                    .clamp(origin_x, right_x);
                let mut x1 = viewport
                    .time_to_x(start_time_ms.max(*current_time_ms), origin_x)
                    .clamp(origin_x, right_x);
                let bottom_y = origin_y + height;
                let mut y0 = start_y.min(*current_y).clamp(origin_y, bottom_y);
                let mut y1 = start_y.max(*current_y).clamp(origin_y, bottom_y);
                if (x1 > x0) || (y1 > y0) {
                    // Ensure strictly horizontal or vertical drags remain visible.
                    if (x1 - x0) < 2.0 {
                        x1 = (x0 + 2.0).min(right_x);
                        x0 = (x1 - 2.0).max(origin_x);
                    }
                    if (y1 - y0) < 2.0 {
                        y1 = (y0 + 2.0).min(bottom_y);
                        y0 = (y1 - 2.0).max(origin_y);
                    }
                    if x1 > x0 && y1 > y0 {
                        window.paint_quad(quad(
                            Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                            px(2.0),
                            gpui::Rgba {
                                r: 0.0,
                                g: 0.941,
                                b: 1.0,
                                a: 0.16,
                            },
                            px(1.5),
                            gpui::Rgba {
                                r: 0.0,
                                g: 0.941,
                                b: 1.0,
                                a: 0.9,
                            },
                            BorderStyle::Solid,
                        ));
                    }
                }
            }
        }
        DragOperation::None | DragOperation::ScrubRuler => {
            if matches!(active_tool, EditorTool::TapNote | EditorTool::HoldNote) {
                if let Some(ht) = hover_target {
                    if let Some(lane) = ht.lane {
                        if (lane as usize) < lane_count {
                            let gx = viewport.time_to_x(ht.snapped_time_ms, origin_x);
                            let left = (gx - 7.0).max(origin_x);
                            let right = (gx + 7.0).min(right_x);
                            if right > left {
                                let col = editor_lane_color(lane_count, lane);
                                let y = origin_y + lane as f32 * lane_h + (lane_h - note_h) * 0.5;
                                window.paint_quad(quad(
                                    Bounds::new(
                                        point(px(left), px(y)),
                                        size(px(right - left), px(note_h)),
                                    ),
                                    px(4.0),
                                    rgba_tuple(col, 0.32),
                                    px(1.0),
                                    rgba_tuple(col, 0.85),
                                    BorderStyle::Solid,
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    // 6. Full-height bright #00f0ff Playhead Line
    let ph_x = viewport.time_to_x(cursor_ms, origin_x);
    if ph_x >= origin_x && ph_x <= right_x {
        let line_x = ph_x.clamp(origin_x, (right_x - 2.0).max(origin_x));
        window.paint_quad(fill(
            Bounds::new(point(px(line_x), px(origin_y)), size(px(2.0), px(height))),
            gpui::Rgba {
                r: 0.0,
                g: 0.941,
                b: 1.0,
                a: 1.0,
            },
        ));
    }
}

/// Renders Panel 4: Collapsible Right Inspector (`248px` width, scrollable body).
fn render_inspector_panel(
    screen: &EditorScreen,
    settings: &crate::ui::screens::settings::SettingsConfig,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let active_tab = screen.active_inspector_tab;
    let tabs = [
        (InspectorTab::Select, "Select"),
        (InspectorTab::Chart, "Chart"),
        (InspectorTab::Timing, "Timing"),
    ];

    div()
        .w(px(EditorLayoutMetrics::INSPECTOR_WIDTH_PX))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(rgb(0x111622))
        .border_l_1()
        .border_color(rgb(0x1f283b))
        .overflow_hidden()
        // Tab strip
        .child(
            div()
                .h(px(36.0))
                .w_full()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .border_b_1()
                .border_color(rgb(0x1f283b))
                .children(tabs.into_iter().enumerate().map(|(idx, (tab, label))| {
                    let is_sel = active_tab == tab;
                    div()
                        .id(("ed_insp_tab", idx))
                        .flex_1()
                        .py_1()
                        .rounded_sm()
                        .bg(if is_sel { rgb(0x00f0ff) } else { rgb(0x182032) })
                        .text_xs()
                        .text_color(if is_sel { rgb(0x000000) } else { rgb(0x9fb0cc) })
                        .flex()
                        .justify_center()
                        .child(label)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    e.active_inspector_tab = tab;
                                }
                                cx.notify();
                            }),
                        )
                })),
        )
        // Scrollable body
        .child(
            div()
                .id("editor_inspector_scroll")
                .flex_1()
                .w_full()
                .overflow_y_scroll()
                .p_3()
                .flex()
                .flex_col()
                .gap_3()
                .child(match active_tab {
                    InspectorTab::Select => render_inspector_select_tab(screen, cx).into_any_element(),
                    InspectorTab::Chart => render_inspector_chart_tab(screen, cx).into_any_element(),
                    InspectorTab::Timing => {
                        render_inspector_timing_tab(screen, settings, cx).into_any_element()
                    }
                }),
        )
}

fn render_inspector_select_tab(
    screen: &EditorScreen,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let selected_notes: Vec<crate::core::chart::Note> = screen
        .editor_state
        .chart
        .notes
        .iter()
        .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
        .cloned()
        .collect();
    let count = selected_notes.len();

    let summary_text = match count {
        0 => "0 selected".to_string(),
        1 => "1 note selected".to_string(),
        n => format!("{} notes selected", n),
    };

    let mut body = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .px_2()
                .py_1p5()
                .rounded_sm()
                .bg(rgb(0x161e2e))
                .border_1()
                .border_color(rgb(0x25324a))
                .text_xs()
                .text_color(rgb(0x00f0ff))
                .child(summary_text),
        );

    if count == 0 {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(0x7e90ad))
                .child("Click a note with Select (1), or switch to Tap (2) / Hold (3) to author notes on the timeline."),
        );
    } else if count == 1 {
        let note = &selected_notes[0];
        let lane_num = note.lane + 1;
        let time_ms = note.time_ms;
        let is_hold = note.is_hold();
        let dur_ms = note.duration_ms();
        let sound_label = match &note.sound_effect {
            None => "Default (tap)",
            Some(s) if s.volume <= 0.0 => "Muted",
            Some(s) if s.sample.to_ascii_lowercase().contains("clap") => "clap.wav",
            Some(_) => "tap.wav",
        };

        body = body
            // Lane stepper
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(rgb(0x8899aa)).child("Lane"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(insp_btn("ed_sel_lane_dec", "- Lane", cx, |e| {
                                e.nudge_selected_notes(0.0, -1);
                            }))
                            .child(div().text_xs().text_color(rgb(0xffffff)).child(format!("L{}", lane_num)))
                            .child(insp_btn("ed_sel_lane_inc", "+ Lane", cx, |e| {
                                e.nudge_selected_notes(0.0, 1);
                            })),
                    ),
            )
            // Time nudge
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x8899aa))
                            .child(format!("Time: {:.1} ms", time_ms)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(insp_btn("ed_sel_t_mgrid", "-Grid", cx, |e| {
                                let t = e
                                    .editor_state
                                    .chart
                                    .notes
                                    .iter()
                                    .find(|n| e.editor_state.selected_note_ids.contains(&n.id))
                                    .map(|n| n.time_ms)
                                    .unwrap_or(e.editor_state.cursor_time_ms);
                                let step = grid_step_ms_at(e, t);
                                e.nudge_selected_notes(-step, 0);
                            }))
                            .child(insp_btn("ed_sel_t_pgrid", "+Grid", cx, |e| {
                                let t = e
                                    .editor_state
                                    .chart
                                    .notes
                                    .iter()
                                    .find(|n| e.editor_state.selected_note_ids.contains(&n.id))
                                    .map(|n| n.time_ms)
                                    .unwrap_or(e.editor_state.cursor_time_ms);
                                let step = grid_step_ms_at(e, t);
                                e.nudge_selected_notes(step, 0);
                            }))
                            .child(insp_btn("ed_sel_t_m1", "-1ms", cx, |e| {
                                e.nudge_selected_notes(-1.0, 0);
                            }))
                            .child(insp_btn("ed_sel_t_p1", "+1ms", cx, |e| {
                                e.nudge_selected_notes(1.0, 0);
                            })),
                    ),
            )
            // Type & Duration
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(rgb(0x8899aa)).child("Type"))
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .child(if is_hold { "Hold" } else { "Tap" }),
                    ),
            )
            .when(is_hold, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x8899aa))
                                .child(format!("Hold Duration: {:.1} ms", dur_ms)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(insp_btn("ed_sel_d_mgrid", "-Grid", cx, |e| {
                                    let t = e
                                        .editor_state
                                        .chart
                                        .notes
                                        .iter()
                                        .find(|n| e.editor_state.selected_note_ids.contains(&n.id))
                                        .map(|n| n.time_ms)
                                        .unwrap_or(0.0);
                                    let step = grid_step_ms_at(e, t);
                                    e.nudge_selected_hold_duration(-step);
                                }))
                                .child(insp_btn("ed_sel_d_pgrid", "+Grid", cx, |e| {
                                    let t = e
                                        .editor_state
                                        .chart
                                        .notes
                                        .iter()
                                        .find(|n| e.editor_state.selected_note_ids.contains(&n.id))
                                        .map(|n| n.time_ms)
                                        .unwrap_or(0.0);
                                    let step = grid_step_ms_at(e, t);
                                    e.nudge_selected_hold_duration(step);
                                })),
                        ),
                )
            })
            // Hitsound preset
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x8899aa))
                            .child(format!("Hitsound: {}", sound_label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(insp_btn("ed_sel_sfx_def", "Default", cx, |e| {
                                e.set_selected_note_sound(None);
                            }))
                            .child(insp_btn("ed_sel_sfx_tap", "Tap", cx, |e| {
                                e.set_selected_note_sound(Some(SoundEffect {
                                    sample: "tap.wav".to_string(),
                                    volume: 1.0,
                                }));
                            }))
                            .child(insp_btn("ed_sel_sfx_clap", "Clap", cx, |e| {
                                e.set_selected_note_sound(Some(SoundEffect {
                                    sample: "clap.wav".to_string(),
                                    volume: 1.0,
                                }));
                            })),
                    ),
            )
            // Copy / Cut
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(insp_btn("ed_sel_copy", "Copy (Cmd+C)", cx, |e| {
                        e.copy_selected_notes();
                    }))
                    .child(insp_btn("ed_sel_cut", "Cut", cx, |e| {
                        e.cut_selected_notes();
                    })),
            )
            // Delete
            .child(
                div()
                    .id("ed_sel_del")
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .bg(rgb(0x4b1d2e))
                    .border_1()
                    .border_color(rgb(0xff3b6b))
                    .text_xs()
                    .text_color(rgb(0xffb4c6))
                    .flex()
                    .justify_center()
                    .child("Delete Note (Del)")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if is_unsaved_prompt_open(this) {
                                return;
                            }
                            if let Screen::Editor(ref mut e) = this.router.current_screen {
                                e.delete_selected_notes();
                            }
                            cx.notify();
                        }),
                    ),
            );
    } else {
        body = body
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(insp_btn("ed_multi_mgrid", "Nudge -Grid", cx, |e| {
                        let step = grid_step_ms_at(e, e.editor_state.cursor_time_ms);
                        e.nudge_selected_notes(-step, 0);
                    }))
                    .child(insp_btn("ed_multi_pgrid", "Nudge +Grid", cx, |e| {
                        let step = grid_step_ms_at(e, e.editor_state.cursor_time_ms);
                        e.nudge_selected_notes(step, 0);
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(insp_btn("ed_multi_copy", "Copy (Cmd+C)", cx, |e| {
                        e.copy_selected_notes();
                    }))
                    .child(insp_btn("ed_multi_cut", "Cut", cx, |e| {
                        e.cut_selected_notes();
                    })),
            )
            .child(
                div()
                    .id("ed_multi_del")
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .bg(rgb(0x4b1d2e))
                    .border_1()
                    .border_color(rgb(0xff3b6b))
                    .text_xs()
                    .text_color(rgb(0xffb4c6))
                    .flex()
                    .justify_center()
                    .child("Delete Selected (Del)")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if is_unsaved_prompt_open(this) {
                                return;
                            }
                            if let Screen::Editor(ref mut e) = this.router.current_screen {
                                e.delete_selected_notes();
                            }
                            cx.notify();
                        }),
                    ),
            );
    }

    body
}

fn render_inspector_chart_tab(
    screen: &EditorScreen,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let meta = &screen.editor_state.chart.metadata;
    let is_7k = screen.lane_count() == 7;
    let total_notes = screen.editor_state.chart.notes.len();
    let hold_count = screen
        .editor_state
        .chart
        .notes
        .iter()
        .filter(|n| n.is_hold())
        .count();
    let tap_count = total_notes.saturating_sub(hold_count);

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().text_xs().text_color(rgb(0x8899aa)).child("Track"))
                .child(div().text_xs().text_color(rgb(0xffffff)).child(meta.title.clone()))
                .child(div().text_xs().text_color(rgb(0x9fb0cc)).child(format!("Artist: {}", meta.artist)))
                .child(div().text_xs().text_color(rgb(0x9fb0cc)).child(format!("Charter: {}", meta.charter))),
        )
        // Mode toggle
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(rgb(0x8899aa)).child("Key Mode"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .child(
                            div()
                                .id("ed_mode_4k")
                                .flex_1()
                                .py_1()
                                .rounded_sm()
                                .bg(if !is_7k { rgb(0x00f0ff) } else { rgb(0x182032) })
                                .text_xs()
                                .text_color(if !is_7k { rgb(0x000000) } else { rgb(0xc8d4e8) })
                                .flex()
                                .justify_center()
                                .child("4K")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if is_unsaved_prompt_open(this) {
                                            return;
                                        }
                                        if let Screen::Editor(ref mut e) = this.router.current_screen {
                                            e.try_set_mode("4K");
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("ed_mode_7k")
                                .flex_1()
                                .py_1()
                                .rounded_sm()
                                .bg(if is_7k { rgb(0xff2a85) } else { rgb(0x182032) })
                                .text_xs()
                                .text_color(if is_7k { rgb(0xffffff) } else { rgb(0xc8d4e8) })
                                .flex()
                                .justify_center()
                                .child("7K")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if is_unsaved_prompt_open(this) {
                                            return;
                                        }
                                        if let Screen::Editor(ref mut e) = this.router.current_screen {
                                            e.try_set_mode("7K");
                                        }
                                        cx.notify();
                                    }),
                                ),
                        ),
                ),
        )
        // Difficulty Name & Level
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(rgb(0x8899aa)).child("Difficulty"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id("ed_diff_name_cycle")
                                .flex_1()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(0x182032))
                                .border_1()
                                .border_color(rgb(0x2a3650))
                                .text_xs()
                                .text_color(rgb(0xffffff))
                                .child(meta.difficulty_name.clone())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if is_unsaved_prompt_open(this) {
                                            return;
                                        }
                                        if let Screen::Editor(ref mut e) = this.router.current_screen {
                                            let order = ["Easy", "Normal", "Hard", "Expert", "Master"];
                                            let mut m = e.editor_state.chart.metadata.clone();
                                            let idx = order
                                                .iter()
                                                .position(|d| d.eq_ignore_ascii_case(&m.difficulty_name))
                                                .unwrap_or(0);
                                            m.difficulty_name = order[(idx + 1) % order.len()].to_string();
                                            e.update_chart_metadata_fields(m);
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(insp_btn("ed_lvl_dec", "-", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.difficulty_level = m.difficulty_level.saturating_sub(1).max(1);
                            e.update_chart_metadata_fields(m);
                        }))
                        .child(
                            div()
                                .px_1()
                                .text_xs()
                                .text_color(rgb(0x00f0ff))
                                .child(format!("Lv.{}", meta.difficulty_level)),
                        )
                        .child(insp_btn("ed_lvl_inc", "+", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.difficulty_level = (m.difficulty_level + 1).min(20);
                            e.update_chart_metadata_fields(m);
                        })),
                ),
        )
        // Song Offset
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x8899aa))
                        .child(format!("Song Offset: {:+.1} ms", meta.song_offset_ms)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .child(insp_btn("ed_off_m10", "-10", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.song_offset_ms -= 10.0;
                            e.update_chart_metadata_fields(m);
                        }))
                        .child(insp_btn("ed_off_m1", "-1", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.song_offset_ms -= 1.0;
                            e.update_chart_metadata_fields(m);
                        }))
                        .child(insp_btn("ed_off_p1", "+1", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.song_offset_ms += 1.0;
                            e.update_chart_metadata_fields(m);
                        }))
                        .child(insp_btn("ed_off_p10", "+10", cx, |e| {
                            let mut m = e.editor_state.chart.metadata.clone();
                            m.song_offset_ms += 10.0;
                            e.update_chart_metadata_fields(m);
                        })),
                ),
        )
        // Stats & Validate
        .child(
            div()
                .p_2()
                .rounded_sm()
                .bg(rgb(0x161e2e))
                .border_1()
                .border_color(rgb(0x25324a))
                .flex()
                .flex_col()
                .gap_1()
                .text_xs()
                .child(div().text_color(rgb(0xc8d4e8)).child(format!("Total Notes: {}", total_notes)))
                .child(div().text_color(rgb(0x8899aa)).child(format!("Tap: {} • Hold: {}", tap_count, hold_count))),
        )
        .child(
            div()
                .id("ed_btn_validate")
                .px_2()
                .py_1p5()
                .rounded_sm()
                .bg(rgb(0x1a2a3a))
                .border_1()
                .border_color(rgb(0x00f0ff))
                .text_xs()
                .text_color(rgb(0x00f0ff))
                .flex()
                .justify_center()
                .child("Validate Chart")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if is_unsaved_prompt_open(this) {
                            return;
                        }
                        if let Screen::Editor(ref mut e) = this.router.current_screen {
                            match e.editor_state.chart.validate() {
                                Ok(()) => {
                                    e.status_message = format!(
                                        "Chart valid ({} notes)",
                                        e.editor_state.chart.notes.len()
                                    );
                                }
                                Err(err) => {
                                    e.status_message = format!("Validation error: {}", err);
                                }
                            }
                        }
                        cx.notify();
                    }),
                ),
        )
}

fn render_inspector_timing_tab(
    screen: &EditorScreen,
    settings: &crate::ui::screens::settings::SettingsConfig,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let cursor_ms = screen.editor_state.cursor_time_ms;
    let active_bpm = screen.editor_state.active_bpm_at(cursor_ms);
    let base_bpm = screen.editor_state.chart.metadata.bpm;
    let tps = &screen.editor_state.chart.timing_points;
    let tp_len = tps.len();

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xffcc66))
                        .child(format!("Active BPM: {:.2} (Base {:.1})", active_bpm, base_bpm)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_1()
                        .child(bpm_nudge_btn("ed_bpm_m10", "-10", -10.0, cx))
                        .child(bpm_nudge_btn("ed_bpm_m1", "-1", -1.0, cx))
                        .child(bpm_nudge_btn("ed_bpm_m01", "-0.1", -0.1, cx))
                        .child(bpm_nudge_btn("ed_bpm_p01", "+0.1", 0.1, cx))
                        .child(bpm_nudge_btn("ed_bpm_p1", "+1", 1.0, cx))
                        .child(bpm_nudge_btn("ed_bpm_p10", "+10", 10.0, cx)),
                )
                .child(
                    div()
                        .id("ed_tp_upsert")
                        .mt_1()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(rgb(0x2a2314))
                        .border_1()
                        .border_color(rgb(0xffaa00))
                        .text_xs()
                        .text_color(rgb(0xffcc66))
                        .flex()
                        .justify_center()
                        .child("Add / Update Timing @ Cursor")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if is_unsaved_prompt_open(this) {
                                    return;
                                }
                                if let Screen::Editor(ref mut e) = this.router.current_screen {
                                    let c = e.editor_state.cursor_time_ms;
                                    let bpm = e.editor_state.active_bpm_at(c);
                                    let ts = e.editor_state.active_time_signature_at(c);
                                    e.upsert_timing_point_at_cursor(bpm, ts, 1.0);
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        // Timing points list
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x8899aa))
                        .child(format!("Timing Points ({})", tp_len)),
                )
                .children(tps.iter().enumerate().map(|(idx, tp)| {
                    let tp_time = tp.time_ms;
                    let can_delete = tp_len > 1;
                    div()
                        .p_1p5()
                        .rounded_sm()
                        .bg(rgb(0x161e2e))
                        .border_1()
                        .border_color(rgb(0x25324a))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(0xffffff))
                                        .child(format!("#{} {:.1}ms", idx + 1, tp.time_ms)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(0xffcc66))
                                        .child(format!("{:.1} BPM", tp.bpm)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(0x8899aa))
                                        .child(format!("{}/{} {:.1}x", tp.time_signature.0, tp.time_signature.1, tp.scroll_speed)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(("ed_tp_jump", idx))
                                                .px_1()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgb(0x1f2b42))
                                                .text_xs()
                                                .text_color(rgb(0x00f0ff))
                                                .child("Jump")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, window, cx| {
                                                        if is_unsaved_prompt_open(this) {
                                                            return;
                                                        }
                                                        let vp = window.viewport_size();
                                                        if let Screen::Editor(ref mut e) =
                                                            this.router.current_screen
                                                        {
                                                            e.editor_state.cursor_time_ms = tp_time;
                                                            let m = EditorLayoutMetrics::compute(
                                                                vp.width.into(),
                                                                vp.height.into(),
                                                                e.lane_count(),
                                                                e.inspector_open,
                                                                e.show_waveform,
                                                            );
                                                            e.viewport.ensure_cursor_visible(
                                                                tp_time,
                                                                m.lanes_rect.width,
                                                            );
                                                        }
                                                        sync_audio_seek_to_cursor(this, tp_time);
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("ed_tp_m", idx))
                                                .px_1()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgb(0x1f2b42))
                                                .text_xs()
                                                .text_color(rgb(0xc8d4e8))
                                                .child("-1")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if is_unsaved_prompt_open(this) {
                                                            return;
                                                        }
                                                        if let Screen::Editor(ref mut e) =
                                                            this.router.current_screen
                                                        {
                                                            if let Some(mut updated) = e
                                                                .editor_state
                                                                .chart
                                                                .timing_points
                                                                .get(idx)
                                                                .cloned()
                                                            {
                                                                updated.bpm =
                                                                    (updated.bpm - 1.0).max(20.0);
                                                                e.update_timing_point_at(
                                                                    idx, updated,
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("ed_tp_p", idx))
                                                .px_1()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgb(0x1f2b42))
                                                .text_xs()
                                                .text_color(rgb(0xc8d4e8))
                                                .child("+1")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if is_unsaved_prompt_open(this) {
                                                            return;
                                                        }
                                                        if let Screen::Editor(ref mut e) =
                                                            this.router.current_screen
                                                        {
                                                            if let Some(mut updated) = e
                                                                .editor_state
                                                                .chart
                                                                .timing_points
                                                                .get(idx)
                                                                .cloned()
                                                            {
                                                                updated.bpm =
                                                                    (updated.bpm + 1.0).min(999.0);
                                                                e.update_timing_point_at(
                                                                    idx, updated,
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("ed_tp_del", idx))
                                                .px_1()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(if can_delete {
                                                    rgb(0x4b1d2e)
                                                } else {
                                                    rgb(0x182032)
                                                })
                                                .text_xs()
                                                .text_color(if can_delete {
                                                    rgb(0xff9bb3)
                                                } else {
                                                    rgb(0x4c5a73)
                                                })
                                                .child("Del")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if is_unsaved_prompt_open(this) {
                                                            return;
                                                        }
                                                        if let Screen::Editor(ref mut e) =
                                                            this.router.current_screen
                                                        {
                                                            e.delete_timing_point_at(idx);
                                                        }
                                                        cx.notify();
                                                    }),
                                                ),
                                        ),
                                ),
                        )
                })),
        )
        // Quick Audio Mix
        .child(
            div()
                .p_2()
                .rounded_sm()
                .bg(rgb(0x161e2e))
                .border_1()
                .border_color(rgb(0x25324a))
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_xs().text_color(rgb(0x8899aa)).child("Audio Mix"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(rgb(0xc8d4e8)).child(format!("BGM {:.0}%", settings.bgm_volume * 100.0)))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(
                                    div()
                                        .id("ed_mix_bgm_m")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x1f2b42))
                                        .child("-")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if is_unsaved_prompt_open(this) {
                                                    return;
                                                }
                                                this.router.settings.bgm_volume =
                                                    (this.router.settings.bgm_volume - 0.1).max(0.0);
                                                this.apply_audio_settings();
                                                cx.notify();
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ed_mix_bgm_p")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x1f2b42))
                                        .child("+")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if is_unsaved_prompt_open(this) {
                                                    return;
                                                }
                                                this.router.settings.bgm_volume =
                                                    (this.router.settings.bgm_volume + 0.1).min(1.0);
                                                this.apply_audio_settings();
                                                cx.notify();
                                            }),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(rgb(0xc8d4e8)).child(format!("SFX {:.0}%", settings.hitsound_volume * 100.0)))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(
                                    div()
                                        .id("ed_mix_sfx_m")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x1f2b42))
                                        .child("-")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if is_unsaved_prompt_open(this) {
                                                    return;
                                                }
                                                this.router.settings.hitsound_volume =
                                                    (this.router.settings.hitsound_volume - 0.1)
                                                        .max(0.0);
                                                this.apply_audio_settings();
                                                cx.notify();
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ed_mix_sfx_p")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x1f2b42))
                                        .child("+")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if is_unsaved_prompt_open(this) {
                                                    return;
                                                }
                                                this.router.settings.hitsound_volume =
                                                    (this.router.settings.hitsound_volume + 0.1)
                                                        .min(1.0);
                                                this.apply_audio_settings();
                                                cx.notify();
                                            }),
                                        ),
                                ),
                        ),
                ),
        )
}

fn bpm_nudge_btn(
    id: &'static str,
    label: &'static str,
    delta_bpm: f64,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .id(id)
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(rgb(0x182032))
        .border_1()
        .border_color(rgb(0x2a3650))
        .text_xs()
        .text_color(rgb(0xc8d4e8))
        .child(label)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if is_unsaved_prompt_open(this) {
                    return;
                }
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    let cursor_ms = e.editor_state.cursor_time_ms;
                    let tps = &e.editor_state.chart.timing_points;
                    if !tps.is_empty() {
                        let idx = tps.partition_point(|tp| tp.time_ms <= cursor_ms);
                        let seg_idx = if idx == 0 { 0 } else { idx - 1 };
                        let mut updated = tps[seg_idx].clone();
                        updated.bpm = ((updated.bpm + delta_bpm) * 100.0).round() / 100.0;
                        updated.bpm = updated.bpm.clamp(20.0, 999.0);
                        e.update_timing_point_at(seg_idx, updated);
                    }
                }
                cx.notify();
            }),
        )
}

fn insp_btn(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<AppView>,
    action: fn(&mut EditorScreen),
) -> impl IntoElement {
    div()
        .id(id)
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(rgb(0x182032))
        .border_1()
        .border_color(rgb(0x2a3650))
        .text_xs()
        .text_color(rgb(0xc8d4e8))
        .whitespace_nowrap()
        .child(label)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if is_unsaved_prompt_open(this) {
                    return;
                }
                if let Screen::Editor(ref mut e) = this.router.current_screen {
                    action(e);
                }
                cx.notify();
            }),
        )
}

/// Renders Panel 5: Bottom Status & Shortcut Bar (`24px` fixed height).
fn render_status_bar(status_message: &str) -> impl IntoElement {
    div()
        .h(px(EditorLayoutMetrics::STATUS_BAR_HEIGHT_PX))
        .w_full()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_3()
        .gap_3()
        .bg(rgb(0x111622))
        .border_t_1()
        .border_color(rgb(0x1f283b))
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_xs()
                .text_color(rgb(0x00f0ff))
                .child(status_message.to_string()),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_xs()
                .text_color(rgb(0x6d7f9e))
                .child("[Space] Play/Pause  [1-4] Tool  [←/→] Step  [Del] Delete  [Cmd+Z/Y] Undo/Redo  [Cmd+S] Save  [T] Test"),
        )
}

/// Renders the Unsaved Changes confirmation modal (`max_w(440px)`), rendered last in the tree.
fn render_unsaved_modal(
    pending_action: Option<PendingEditorAction>,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let prompt_subtitle = match pending_action {
        Some(PendingEditorAction::OpenChartFile) => {
            "Save changes to the current chart before opening another file?"
        }
        _ => "Save changes to the current chart before returning to Song Select?",
    };

    div()
        .id("ed_unsaved_backdrop")
        .size_full()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .justify_center()
        .items_center()
        .bg(rgba(0x000000bb))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_move(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(
            div()
                .id("ed_unsaved_modal")
                .w(px(420.0))
                .max_w(px(440.0))
                .p_5()
                .rounded_lg()
                .bg(rgb(0x111622))
                .border_2()
                .border_color(rgb(0xff2a85))
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .text_base()
                        .text_color(rgb(0xffffff))
                        .child("Unsaved Chart Changes"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9fb0cc))
                        .child(prompt_subtitle),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(
                            div()
                                .id("ed_modal_cancel")
                                .px_3()
                                .py_1p5()
                                .rounded_sm()
                                .bg(rgb(0x1a2234))
                                .border_1()
                                .border_color(rgb(0x2a3650))
                                .text_xs()
                                .text_color(rgb(0xc8d4e8))
                                .child("Cancel")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Screen::Editor(ref mut e) =
                                            this.router.current_screen
                                        {
                                            e.unsaved_prompt_open = false;
                                        }
                                        this.editor_pending_action = None;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("ed_modal_discard")
                                .px_3()
                                .py_1p5()
                                .rounded_sm()
                                .bg(rgb(0x4b1d2e))
                                .border_1()
                                .border_color(rgb(0xff3b6b))
                                .text_xs()
                                .text_color(rgb(0xffb4c6))
                                .child("Discard")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        execute_pending_editor_action(this, cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("ed_modal_save")
                                .px_3()
                                .py_1p5()
                                .rounded_sm()
                                .bg(rgb(0x00f0ff))
                                .text_xs()
                                .text_color(rgb(0x000000))
                                .child("Save & Proceed")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        save_editor_chart_and_proceed(this, cx);
                                    }),
                                ),
                        ),
                ),
        )
}

/// Decodes an audio file into `(Option<Arc<AudioBuffer>>, WaveformTrack, Option<String>)`.
pub fn load_audio_and_waveform(audio_path: &Path) -> (Option<Arc<AudioBuffer>>, WaveformTrack, Option<String>) {
    if !audio_path.exists() {
        return (
            None,
            WaveformTrack::new(),
            Some(format!("Audio file not found: {}", audio_path.display())),
        );
    }
    match AudioDecoderDispatcher::decode_file(audio_path) {
        Ok(decoded) => match AudioBuffer::from_decoded(decoded) {
            Ok(buf) => {
                let waveform = WaveformTrack::from_audio_buffer(&buf, 10.0);
                (Some(Arc::new(buf)), waveform, None)
            }
            Err(err) => (
                None,
                WaveformTrack::new(),
                Some(format!("Audio buffer error: {}", err)),
            ),
        },
        Err(err) => (
            None,
            WaveformTrack::new(),
            Some(format!("Audio decode error: {}", err)),
        ),
    }
}

/// Probes `["chart.json", "chart_4k.json", "chart_7k.json"]` in `dir_path` to find the chart file on disk.
pub fn probe_chart_source_path(dir_path: &Path, expected_chart: &Chart) -> Option<PathBuf> {
    for name in &["chart.json", "chart_4k.json", "chart_7k.json"] {
        let candidate = dir_path.join(name);
        if candidate.exists() {
            if let Ok(content) = std::fs::read_to_string(&candidate) {
                if let Ok(parsed) = serde_json::from_str::<Chart>(&content) {
                    if &parsed == expected_chart {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

/// Helper to create a fallback chart when `--editor` points to a missing/invalid file.
pub fn fallback_empty_editor_state(status: String) -> EditorScreen {
    let chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: crate::core::chart::SongMetadata {
            title: "Untitled Chart".to_string(),
            artist: "Unknown".to_string(),
            charter: "Editor".to_string(),
            source: None,
            bpm: 120.0,
            audio_file: "".to_string(),
            jacket_file: "".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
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
        notes: Vec::new(),
    };
    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.status_message = status;
    screen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ruler_bar_numbers_and_bpm_badges_occupy_distinct_rows() {
        let timing_points = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 2000.0,
                bpm: 150.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
        ];
        let viewport = TimelineViewport::new(1.0);
        let ruler_width = 800.0;
        let vis_start = viewport.scroll_start_ms;
        let vis_end = vis_start + viewport.visible_duration_ms(ruler_width);

        let labels =
            compute_visible_bar_labels(&timing_points, &viewport, ruler_width, vis_start, vis_end);

        let bar_labels: Vec<&RulerLabel> = labels.iter().filter(|l| !l.is_bpm_marker).collect();
        let bpm_labels: Vec<&RulerLabel> = labels.iter().filter(|l| l.is_bpm_marker).collect();

        assert!(!bar_labels.is_empty(), "Expected visible bar numbers");
        assert_eq!(bpm_labels.len(), 1, "Expected 150BPM badge at t=2000ms");
        assert_eq!(bpm_labels[0].text, "150BPM");

        // The 2000ms timing point sits at the same x_rel as bar 2; verify distinct vertical rows.
        let matching_bar = bar_labels
            .iter()
            .find(|b| (b.x_rel - bpm_labels[0].x_rel).abs() < 1.0)
            .expect("Expected bar label at same x_rel as 150BPM timing point");

        assert!(
            matching_bar.top_px < 10.0,
            "Bar number must sit on upper ruler row, got top_px={}",
            matching_bar.top_px
        );
        assert!(
            bpm_labels[0].top_px >= 14.0,
            "BPM badge must sit on lower ruler row, got top_px={}",
            bpm_labels[0].top_px
        );
        assert!(
            (bpm_labels[0].top_px - matching_bar.top_px) >= 12.0,
            "Bar number and BPM badge must be separated vertically by >=12px"
        );
        assert!(
            bpm_labels[0].top_px + 10.0 <= EditorLayoutMetrics::RULER_HEIGHT_PX,
            "BPM badge must fit inside 28px ruler height"
        );
    }
}
