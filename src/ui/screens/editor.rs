//! Chart Editor screen, DAW layout metrics, timeline viewport, pointer state machine, and editing commands.

use std::collections::HashSet;

use crate::core::chart::{Note, NoteType, SongMetadata, SoundEffect};
use crate::core::timing::{TimingMap, TimingPoint};
use crate::editor::command::{
    AddNoteCommand, AddTimingPointCommand, BatchCommand, DeleteNoteCommand,
    DeleteTimingPointCommand, EditorCommand, MoveNoteCommand, ResizeHoldCommand,
    UpdateChartMetadataCommand, UpdateNoteSoundCommand, UpdateTimingPointCommand,
};
use crate::editor::grid::GridDivision;
use crate::editor::state::EditorState;

/// Active editing tool in the timeline view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    Select,
    TapNote,
    HoldNote,
    Eraser,
}

/// Active tab in the right-hand DAW inspector panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Select,
    Chart,
    Timing,
}

/// Axis-aligned rectangle in logical pixels used for headless layout geometry and hit-testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutRect {
    /// Creates a new layout rectangle.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the right edge (`x + width`).
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Returns the bottom edge (`y + height`).
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Returns true if `(px, py)` lies inside `[x, right) x [y, bottom)`.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    /// Returns true if two rectangles have strictly positive area intersection.
    pub fn intersects(&self, other: &LayoutRect) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && other.width > 0.0
            && other.height > 0.0
            && self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }
}

/// Deterministic responsive layout geometry for the simplified DAW editor workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorLayoutMetrics {
    pub window_width: f32,
    pub window_height: f32,
    pub header_bar: LayoutRect,
    pub tool_rail: LayoutRect,
    pub timeline_subbar: LayoutRect,
    pub track_headers: LayoutRect,
    pub ruler_rect: LayoutRect,
    pub waveform_rect: Option<LayoutRect>,
    pub lanes_rect: LayoutRect,
    pub lane_rects: Vec<LayoutRect>,
    pub inspector_rect: Option<LayoutRect>,
    pub status_bar: LayoutRect,
}

impl EditorLayoutMetrics {
    pub const HEADER_HEIGHT_PX: f32 = 48.0;
    pub const SUBBAR_HEIGHT_PX: f32 = 36.0;
    pub const RULER_HEIGHT_PX: f32 = 28.0;
    pub const WAVEFORM_HEIGHT_PX: f32 = 64.0;
    pub const STATUS_BAR_HEIGHT_PX: f32 = 24.0;
    pub const TOOL_RAIL_WIDTH_PX: f32 = 60.0;
    pub const TRACK_HEADER_WIDTH_PX: f32 = 88.0;
    pub const INSPECTOR_WIDTH_PX: f32 = 248.0;

    /// Computes non-overlapping panel rectangles from the window size and view toggles.
    pub fn compute(
        window_width: f32,
        window_height: f32,
        lane_count: usize,
        inspector_open: bool,
        show_waveform: bool,
    ) -> Self {
        let w = window_width.max(0.0);
        let h = window_height.max(0.0);
        let lanes = lane_count.max(1);

        let header_h = Self::HEADER_HEIGHT_PX.min(h);
        let status_h = Self::STATUS_BAR_HEIGHT_PX.min((h - header_h).max(0.0));
        let middle_y = header_h;
        let middle_h = (h - header_h - status_h).max(0.0);

        let header_bar = LayoutRect::new(0.0, 0.0, w, header_h);
        let status_bar = LayoutRect::new(0.0, h - status_h, w, status_h);

        let tool_w = Self::TOOL_RAIL_WIDTH_PX.min(w);
        let tool_rail = LayoutRect::new(0.0, middle_y, tool_w, middle_h);

        let inspector_w = if inspector_open {
            Self::INSPECTOR_WIDTH_PX.min((w - tool_w).max(0.0))
        } else {
            0.0
        };
        let inspector_rect = if inspector_open {
            Some(LayoutRect::new(w - inspector_w, middle_y, inspector_w, middle_h))
        } else {
            None
        };

        let center_x = tool_w;
        let center_w = (w - tool_w - inspector_w).max(0.0);

        let subbar_h = Self::SUBBAR_HEIGHT_PX.min(middle_h);
        let timeline_subbar = LayoutRect::new(center_x, middle_y, center_w, subbar_h);

        let workspace_y = middle_y + subbar_h;
        let workspace_h = (middle_h - subbar_h).max(0.0);

        let track_w = Self::TRACK_HEADER_WIDTH_PX.min(center_w);
        let track_headers = LayoutRect::new(center_x, workspace_y, track_w, workspace_h);

        let canvas_x = center_x + track_w;
        let canvas_w = (center_w - track_w).max(0.0);

        let ruler_h = Self::RULER_HEIGHT_PX.min(workspace_h);
        let ruler_rect = LayoutRect::new(canvas_x, workspace_y, canvas_w, ruler_h);

        let waveform_h = if show_waveform {
            Self::WAVEFORM_HEIGHT_PX.min((workspace_h - ruler_h).max(0.0))
        } else {
            0.0
        };
        let waveform_rect = if show_waveform {
            Some(LayoutRect::new(
                canvas_x,
                workspace_y + ruler_h,
                canvas_w,
                waveform_h,
            ))
        } else {
            None
        };

        let lanes_y = workspace_y + ruler_h + waveform_h;
        let lanes_h = (workspace_h - ruler_h - waveform_h).max(0.0);
        let lanes_rect = LayoutRect::new(canvas_x, lanes_y, canvas_w, lanes_h);

        let mut lane_rects = Vec::with_capacity(lanes);
        let mut prev_y = lanes_y;
        for i in 0..lanes {
            let next_y = if i + 1 == lanes {
                lanes_rect.bottom()
            } else {
                lanes_y + (lanes_h * (i + 1) as f32) / lanes as f32
            };
            let height = (next_y - prev_y).max(0.0);
            lane_rects.push(LayoutRect::new(canvas_x, prev_y, canvas_w, height));
            prev_y += height;
        }

        Self {
            window_width: w,
            window_height: h,
            header_bar,
            tool_rail,
            timeline_subbar,
            track_headers,
            ruler_rect,
            waveform_rect,
            lanes_rect,
            lane_rects,
            inspector_rect,
            status_bar,
        }
    }

    /// Validates that all layout panels lie inside the window, have positive dimensions,
    /// meet minimum timeline/lane size budgets, and do not overlap pairwise.
    pub fn validate_invariants(&self) -> Result<(), String> {
        if !self.window_width.is_finite()
            || !self.window_height.is_finite()
            || self.window_width <= 0.0
            || self.window_height <= 0.0
        {
            return Err(format!(
                "Invalid window dimensions: {}x{}",
                self.window_width, self.window_height
            ));
        }

        let mut panels: Vec<(&str, LayoutRect)> = vec![
            ("header_bar", self.header_bar),
            ("tool_rail", self.tool_rail),
            ("timeline_subbar", self.timeline_subbar),
            ("track_headers", self.track_headers),
            ("ruler_rect", self.ruler_rect),
            ("lanes_rect", self.lanes_rect),
            ("status_bar", self.status_bar),
        ];
        if let Some(wf) = self.waveform_rect {
            panels.push(("waveform_rect", wf));
        }
        if let Some(insp) = self.inspector_rect {
            panels.push(("inspector_rect", insp));
        }

        let eps = 1e-3;
        for (name, rect) in &panels {
            if !rect.x.is_finite()
                || !rect.y.is_finite()
                || !rect.width.is_finite()
                || !rect.height.is_finite()
            {
                return Err(format!("Panel '{}' has non-finite bounds: {:?}", name, rect));
            }
            if rect.width <= 0.0 || rect.height <= 0.0 {
                return Err(format!(
                    "Panel '{}' must have positive dimensions, got {}x{}",
                    name, rect.width, rect.height
                ));
            }
            if rect.x < -eps
                || rect.y < -eps
                || rect.right() > self.window_width + eps
                || rect.bottom() > self.window_height + eps
            {
                return Err(format!(
                    "Panel '{}' exceeds window bounds {}x{}: {:?}",
                    name, self.window_width, self.window_height, rect
                ));
            }
        }

        for i in 0..panels.len() {
            for j in (i + 1)..panels.len() {
                let (name_a, rect_a) = &panels[i];
                let (name_b, rect_b) = &panels[j];
                if rect_a.intersects(rect_b) {
                    return Err(format!(
                        "Panels '{}' and '{}' overlap: {:?} vs {:?}",
                        name_a, name_b, rect_a, rect_b
                    ));
                }
            }
        }

        if self.lanes_rect.height < 24.0 {
            return Err(format!(
                "lanes_rect height {} is below 24px minimum",
                self.lanes_rect.height
            ));
        }

        if self.lane_rects.is_empty() {
            return Err("lane_rects must not be empty".to_string());
        }

        for (idx, lane_rect) in self.lane_rects.iter().enumerate() {
            if lane_rect.height < 24.0 {
                return Err(format!(
                    "Lane {} height {} is below 24px minimum",
                    idx, lane_rect.height
                ));
            }
            if lane_rect.x < self.lanes_rect.x - eps
                || lane_rect.right() > self.lanes_rect.right() + eps
                || lane_rect.y < self.lanes_rect.y - eps
                || lane_rect.bottom() > self.lanes_rect.bottom() + eps
            {
                return Err(format!(
                    "Lane {} rect {:?} escapes lanes_rect {:?}",
                    idx, lane_rect, self.lanes_rect
                ));
            }
            for (other_idx, other_rect) in self.lane_rects.iter().enumerate().skip(idx + 1) {
                if lane_rect.intersects(other_rect) {
                    return Err(format!(
                        "Lane {} and Lane {} rects overlap: {:?} vs {:?}",
                        idx, other_idx, lane_rect, other_rect
                    ));
                }
            }
        }

        let expected_subbar_w = self.track_headers.width + self.ruler_rect.width;
        if (self.timeline_subbar.width - expected_subbar_w).abs() > eps {
            return Err(format!(
                "timeline_subbar width {} does not match track_headers + ruler width {}",
                self.timeline_subbar.width, expected_subbar_w
            ));
        }

        if self.window_width >= 960.0 && self.ruler_rect.width < 300.0 {
            return Err(format!(
                "Timeline canvas width {} is below 300px minimum at window width {}",
                self.ruler_rect.width, self.window_width
            ));
        }

        if self.window_width >= 960.0 && self.timeline_subbar.width < 652.0 - eps {
            return Err(format!(
                "timeline_subbar width {} is below 652px minimum at window width {}",
                self.timeline_subbar.width, self.window_width
            ));
        }

        Ok(())
    }

    /// Returns the lane index for a screen-space `y` inside `lanes_rect`, if any.
    pub fn lane_at_y(&self, y: f32) -> Option<u32> {
        if y < self.lanes_rect.y || y >= self.lanes_rect.bottom() {
            return None;
        }
        for (idx, rect) in self.lane_rects.iter().enumerate() {
            if y >= rect.y && y < rect.bottom() {
                return Some(idx as u32);
            }
        }
        None
    }

    /// Maps a vertical coordinate `y` to the nearest valid lane index, clamping above the first
    /// lane to `0` and below the last lane to `lane_rects.len() - 1`.
    pub fn lane_at_y_clamped(&self, y: f32) -> Option<u32> {
        if self.lane_rects.is_empty() || !y.is_finite() {
            return None;
        }
        if y < self.lanes_rect.y {
            return Some(0);
        }
        if y >= self.lanes_rect.bottom() {
            return Some((self.lane_rects.len() - 1) as u32);
        }
        self.lane_at_y(y)
            .or_else(|| Some((self.lane_rects.len() - 1) as u32))
    }
}

/// Horizontal timeline camera mapping between millisecond timestamps and pixel X coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineViewport {
    pub scroll_start_ms: f64,
    pub base_px_per_sec: f32,
    pub zoom_level: f32,
}

impl TimelineViewport {
    pub const DEFAULT_SCROLL_START_MS: f64 = -150.0;
    pub const MIN_SCROLL_START_MS: f64 = -250.0;
    pub const DEFAULT_BASE_PX_PER_SEC: f32 = 160.0;
    pub const MIN_ZOOM_LEVEL: f32 = 0.25;
    pub const MAX_ZOOM_LEVEL: f32 = 4.0;

    /// Creates a new timeline viewport with lead-in padding before `0.0 ms`.
    pub fn new(zoom_level: f32) -> Self {
        let safe_zoom = if zoom_level.is_finite() {
            zoom_level.clamp(Self::MIN_ZOOM_LEVEL, Self::MAX_ZOOM_LEVEL)
        } else {
            1.0
        };
        Self {
            scroll_start_ms: Self::DEFAULT_SCROLL_START_MS,
            base_px_per_sec: Self::DEFAULT_BASE_PX_PER_SEC,
            zoom_level: safe_zoom,
        }
    }

    /// Returns horizontal pixels per millisecond at the current zoom level.
    pub fn px_per_ms(&self) -> f64 {
        let base = if self.base_px_per_sec.is_finite() && self.base_px_per_sec > 0.0 {
            self.base_px_per_sec as f64
        } else {
            Self::DEFAULT_BASE_PX_PER_SEC as f64
        };
        let zoom = if self.zoom_level.is_finite() && self.zoom_level > 0.0 {
            self.zoom_level as f64
        } else {
            1.0
        };
        (base * zoom) / 1000.0
    }

    /// Maps a timestamp in milliseconds to a screen X coordinate relative to `origin_x`.
    pub fn time_to_x(&self, time_ms: f64, origin_x: f32) -> f32 {
        origin_x + ((time_ms - self.scroll_start_ms) * self.px_per_ms()) as f32
    }

    /// Maps a screen X coordinate relative to `origin_x` back to a millisecond timestamp.
    pub fn x_to_time(&self, x: f32, origin_x: f32) -> f64 {
        self.scroll_start_ms + ((x - origin_x) as f64) / self.px_per_ms()
    }

    /// Returns how many milliseconds fit across `viewport_width` pixels.
    pub fn visible_duration_ms(&self, viewport_width: f32) -> f64 {
        if !viewport_width.is_finite() || viewport_width <= 0.0 {
            0.0
        } else {
            (viewport_width as f64) / self.px_per_ms()
        }
    }

    /// Pans the timeline by `delta_ms`, clamped to `MIN_SCROLL_START_MS`.
    pub fn pan_by_ms(&mut self, delta_ms: f64) {
        if !delta_ms.is_finite() || !self.scroll_start_ms.is_finite() {
            return;
        }
        self.scroll_start_ms = (self.scroll_start_ms + delta_ms).max(Self::MIN_SCROLL_START_MS);
    }

    /// Pans the timeline by `delta_px`, clamped to `MIN_SCROLL_START_MS`.
    pub fn pan_by_px(&mut self, delta_px: f32) {
        if !delta_px.is_finite() {
            return;
        }
        let delta_ms = (delta_px as f64) / self.px_per_ms();
        self.pan_by_ms(delta_ms);
    }

    /// Adjusts zoom around `anchor_x` so the timestamp under the pointer stays anchored.
    pub fn zoom_around_x(&mut self, new_zoom: f32, anchor_x: f32, origin_x: f32) {
        if !new_zoom.is_finite()
            || !anchor_x.is_finite()
            || !origin_x.is_finite()
            || !self.scroll_start_ms.is_finite()
        {
            return;
        }
        let clamped_zoom = new_zoom.clamp(Self::MIN_ZOOM_LEVEL, Self::MAX_ZOOM_LEVEL);
        let anchor_time = self.x_to_time(anchor_x, origin_x);
        self.zoom_level = clamped_zoom;
        let offset_ms = ((anchor_x - origin_x) as f64) / self.px_per_ms();
        let next_start = anchor_time - offset_ms;
        if next_start.is_finite() {
            self.scroll_start_ms = next_start.max(Self::MIN_SCROLL_START_MS);
        }
    }

    /// Auto-scrolls the viewport so `cursor_ms` remains visible within the timeline width.
    pub fn ensure_cursor_visible(&mut self, cursor_ms: f64, viewport_width: f32) {
        if !cursor_ms.is_finite() || !viewport_width.is_finite() || !self.scroll_start_ms.is_finite()
        {
            return;
        }
        let visible_ms = self.visible_duration_ms(viewport_width);
        if !visible_ms.is_finite() || visible_ms <= 0.0 {
            return;
        }
        let left_margin = self.scroll_start_ms + visible_ms * 0.05;
        let right_margin = self.scroll_start_ms + visible_ms * 0.85;
        if cursor_ms < left_margin || cursor_ms > right_margin {
            self.scroll_start_ms = (cursor_ms - visible_ms * 0.15).max(Self::MIN_SCROLL_START_MS);
        }
    }
}

impl Default for TimelineViewport {
    fn default() -> Self {
        Self::new(1.0)
    }
}

/// Minimum pointer movement (in pixels) before a press-drag becomes a box selection.
pub const BOX_SELECT_DRAG_THRESHOLD_PX: f32 = 5.0;

/// Active pointer drag state inside the timeline canvas.
#[derive(Debug, Clone, PartialEq)]
pub enum DragOperation {
    None,
    ScrubRuler,
    CreateHold {
        lane: u32,
        anchor_ms: f64,
        current_ms: f64,
    },
    MoveNote {
        note_id: u64,
        orig_lane: u32,
        orig_time_ms: f64,
        pointer_offset_ms: f64,
        /// All selected notes participating in this drag as `(id, orig_lane, orig_time_ms)`.
        moving_notes: Vec<(u64, u32, f64)>,
        /// Current clamped lane offset applied to all `moving_notes`.
        current_delta_lane: i32,
        /// Current clamped time offset (ms) applied to all `moving_notes`.
        current_delta_ms: f64,
    },
    ResizeHold {
        note_id: u64,
        orig_duration_ms: f64,
    },
    BoxSelect {
        start_x: f32,
        start_y: f32,
        current_x: f32,
        current_y: f32,
        start_time_ms: f64,
        current_time_ms: f64,
        origin_tool: EditorTool,
        additive: bool,
        has_dragged: bool,
    },
}

/// Live hover telemetry under the mouse cursor in the timeline canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct HoverTarget {
    pub lane: Option<u32>,
    pub time_ms: f64,
    pub snapped_time_ms: f64,
    pub hovered_note_id: Option<u64>,
    pub is_hold_tail_handle: bool,
}

/// Relative note entry stored in the editor clipboard.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipboardNote {
    pub lane: u32,
    /// Offset in milliseconds relative to the earliest copied note (`>= 0.0`).
    pub offset_ms: f64,
    pub note_type: NoteType,
    pub sound_effect: Option<SoundEffect>,
}

/// State model for the timeline Chart Editor screen.
pub struct EditorScreen {
    pub editor_state: EditorState,
    pub active_tool: EditorTool,
    pub show_waveform: bool,
    pub show_beat_lines: bool,
    pub next_note_id: u64,
    pub inspector_open: bool,
    pub active_inspector_tab: InspectorTab,
    pub viewport: TimelineViewport,
    pub active_drag: DragOperation,
    pub hover_target: Option<HoverTarget>,
    pub sfx_enabled: bool,
    pub follow_playhead: bool,
    pub bgm_muted: bool,
    pub play_anchor_ms: f64,
    pub status_message: String,
    pub unsaved_prompt_open: bool,
    pub clipboard: Vec<ClipboardNote>,
}

impl EditorScreen {
    /// Creates a new editor screen from an EditorState.
    pub fn new(editor_state: EditorState) -> Self {
        let max_id = editor_state
            .chart
            .notes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0);
        let zoom_level = editor_state.zoom_level;
        Self {
            editor_state,
            active_tool: EditorTool::Select,
            show_waveform: true,
            show_beat_lines: true,
            next_note_id: max_id + 1,
            inspector_open: true,
            active_inspector_tab: InspectorTab::Select,
            viewport: TimelineViewport::new(zoom_level),
            active_drag: DragOperation::None,
            hover_target: None,
            sfx_enabled: true,
            follow_playhead: true,
            bgm_muted: false,
            play_anchor_ms: 0.0,
            status_message: "Ready".to_string(),
            unsaved_prompt_open: false,
            clipboard: Vec::new(),
        }
    }

    /// Allocates a new unique note ID.
    fn allocate_note_id(&mut self) -> u64 {
        let id = self.next_note_id;
        self.next_note_id += 1;
        id
    }

    /// Formats a millisecond timestamp as `MM:SS.mmm`.
    pub fn format_time_mm_ss_ms(time_ms: f64) -> String {
        let safe_ms = if time_ms.is_finite() {
            time_ms.max(0.0)
        } else {
            0.0
        };
        let total_ms = safe_ms.round() as u64;
        let mins = total_ms / 60_000;
        let secs = (total_ms / 1000) % 60;
        let ms = total_ms % 1000;
        format!("{:02}:{:02}.{:03}", mins, secs, ms)
    }

    /// Formats a millisecond timestamp as 1-indexed `Bar:Beat.Sub` using the chart's TimingMap.
    pub fn format_musical_position(&self, time_ms: f64) -> String {
        let safe_ms = if time_ms.is_finite() {
            time_ms.max(0.0)
        } else {
            0.0
        };
        let timing_map = TimingMap::new(&self.editor_state.chart.timing_points);
        let tps = &timing_map.timing_points;

        let idx = tps.partition_point(|tp| tp.time_ms <= safe_ms);
        let seg_idx = if idx == 0 { 0 } else { idx - 1 };

        let mut bar_base: i64 = 1;
        for (i, tp) in tps.iter().enumerate().take(seg_idx) {
            let delta_quarter_beats =
                (timing_map.accumulated_beats[i + 1] - timing_map.accumulated_beats[i]).max(0.0);
            let ts = tp.time_signature;
            let num = ts.0.max(1) as f64;
            let den = ts.1.max(1) as f64;
            let seg_ts_beats = delta_quarter_beats * (den / 4.0);
            let bars = ((seg_ts_beats / num) - 1e-6).max(0.0).ceil() as i64;
            bar_base += bars;
        }

        let active_tp = &tps[seg_idx];
        let num = active_tp.time_signature.0.max(1) as f64;
        let den = active_tp.time_signature.1.max(1) as f64;
        let seg_quarter_beats =
            (timing_map.ms_to_beat(safe_ms) - timing_map.accumulated_beats[seg_idx]).max(0.0);
        let seg_ts_beats = (seg_quarter_beats * (den / 4.0)) + 1e-6;

        let bar_offset = (seg_ts_beats / num).floor() as i64;
        let bar = bar_base + bar_offset;
        let beat_in_bar = (seg_ts_beats - bar_offset as f64 * num).max(0.0);
        let beat_whole = beat_in_bar.floor() as u32;
        let beat_1_idx = beat_whole + 1;
        let frac = (beat_in_bar - beat_whole as f64).clamp(0.0, 0.999999);
        let sub = (frac * 4.0).floor() as u32;

        format!("{}:{}.{}", bar, beat_1_idx, sub)
    }

    /// Returns the number of lanes for the active chart mode (`7` for `7K`, `4` for `4K`).
    pub fn lane_count(&self) -> usize {
        if self
            .editor_state
            .chart
            .metadata
            .mode
            .eq_ignore_ascii_case("7K")
        {
            7
        } else {
            4
        }
    }

    /// Toggles playback state, capturing `play_anchor_ms` when starting playback.
    pub fn toggle_playback(&mut self) -> bool {
        if self.editor_state.is_playing {
            self.editor_state.is_playing = false;
            self.status_message = "Paused".to_string();
        } else {
            self.play_anchor_ms = self.editor_state.cursor_time_ms.max(0.0);
            self.editor_state.is_playing = true;
            self.status_message = "Playing".to_string();
        }
        self.editor_state.is_playing
    }

    /// Stops playback and returns cursor to `play_anchor_ms` (or `0.0` if already at anchor).
    pub fn stop_playback(&mut self) {
        self.editor_state.is_playing = false;
        if (self.editor_state.cursor_time_ms - self.play_anchor_ms).abs() < 1.0 {
            self.editor_state.cursor_time_ms = 0.0;
            self.play_anchor_ms = 0.0;
        } else {
            self.editor_state.cursor_time_ms = self.play_anchor_ms.max(0.0);
        }
        self.status_message = format!(
            "Stopped at {}",
            Self::format_time_mm_ss_ms(self.editor_state.cursor_time_ms)
        );
    }

    /// Steps the cursor forward or backward by `steps` active grid divisions via `TimingMap`.
    pub fn step_cursor_by_grid(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let current_ms = if self.editor_state.cursor_time_ms.is_finite() {
            self.editor_state.cursor_time_ms.max(0.0)
        } else {
            0.0
        };
        let denom = self.editor_state.active_division.denominator();
        let new_ms = if denom == 0 {
            (current_ms + steps as f64 * 10.0).max(0.0)
        } else {
            let timing_map = TimingMap::new(&self.editor_state.chart.timing_points);
            let step_beats = 4.0 / denom as f64;
            let curr_beat = timing_map.ms_to_beat(current_ms);
            let base = if steps > 0 {
                (curr_beat / step_beats + 1e-6).floor()
            } else {
                (curr_beat / step_beats - 1e-6).ceil()
            };
            let target_beat = (base + steps as f64) * step_beats;
            timing_map.beat_to_ms(target_beat).max(0.0)
        };
        self.editor_state.cursor_time_ms = new_ms;
    }

    /// Cycles playback rate across `1.0x -> 0.75x -> 0.5x -> 1.0x`.
    pub fn cycle_playback_rate(&mut self) -> f32 {
        let rate = self.editor_state.playback_rate;
        let next = if (rate - 1.0).abs() < 0.05 {
            0.75
        } else if (rate - 0.75).abs() < 0.05 {
            0.5
        } else {
            1.0
        };
        self.editor_state.playback_rate = next;
        self.status_message = format!("Playback rate {:.2}x", next);
        next
    }

    /// Cycles triplet and fine grid divisions (`1/12 -> 1/24 -> 1/48 -> 1/64 -> 1/12`).
    pub fn cycle_triplet_or_fine_division(&mut self) {
        let next = match self.editor_state.active_division {
            GridDivision::TripletEighth => GridDivision::Triplet16th,
            GridDivision::Triplet16th => GridDivision::Triplet32nd,
            GridDivision::Triplet32nd => GridDivision::SixtyFourth,
            _ => GridDivision::TripletEighth,
        };
        self.editor_state.active_division = next;
        self.status_message = format!("Grid snap {}", next.name());
    }

    /// Deletes all currently selected notes as a single undoable command and returns the count.
    pub fn delete_selected_notes(&mut self) -> usize {
        let mut ids: Vec<u64> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| self.editor_state.selected_note_ids.contains(&n.id))
            .map(|n| n.id)
            .collect();
        ids.sort_unstable();
        if ids.is_empty() {
            return 0;
        }
        let count = ids.len();
        if count == 1 {
            self.editor_state
                .execute_command(Box::new(DeleteNoteCommand::new(ids[0])));
        } else {
            let cmds: Vec<Box<dyn EditorCommand>> = ids
                .into_iter()
                .map(|id| Box::new(DeleteNoteCommand::new(id)) as Box<dyn EditorCommand>)
                .collect();
            self.editor_state
                .execute_command(Box::new(BatchCommand::new("Delete Selected Notes", cmds)));
        }
        self.editor_state.clear_selection();
        self.status_message = format!("Deleted {} note(s)", count);
        count
    }

    /// Copies all currently selected notes into `self.clipboard` with timestamps relative to the
    /// earliest selected note. Preserves the existing clipboard if nothing is selected.
    pub fn copy_selected_notes(&mut self) -> usize {
        let mut selected: Vec<&Note> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| self.editor_state.selected_note_ids.contains(&n.id))
            .collect();
        if selected.is_empty() {
            self.status_message = "No notes selected to copy".to_string();
            return 0;
        }
        selected.sort_by(|a, b| {
            a.time_ms
                .total_cmp(&b.time_ms)
                .then_with(|| a.lane.cmp(&b.lane))
                .then_with(|| a.id.cmp(&b.id))
        });

        let min_time_ms = selected[0].time_ms;
        self.clipboard = selected
            .into_iter()
            .map(|n| ClipboardNote {
                lane: n.lane,
                offset_ms: (n.time_ms - min_time_ms).max(0.0),
                note_type: n.note_type.clone(),
                sound_effect: n.sound_effect.clone(),
            })
            .collect();

        let count = self.clipboard.len();
        self.status_message = if count == 1 {
            "Copied 1 note".to_string()
        } else {
            format!("Copied {} notes", count)
        };
        count
    }

    /// Copies all currently selected notes to `self.clipboard` and deletes them as a single
    /// undoable command.
    pub fn cut_selected_notes(&mut self) -> usize {
        let copied = self.copy_selected_notes();
        if copied == 0 {
            return 0;
        }
        let deleted = self.delete_selected_notes();
        self.status_message = if deleted == 1 {
            "Cut 1 note".to_string()
        } else {
            format!("Cut {} notes", deleted)
        };
        deleted
    }

    /// Pastes clipboard notes at the hovered mouse lane/time if the pointer is over the lane
    /// canvas (aligning the leftmost/topmost copied note to the pointer), otherwise falls back
    /// to pasting at the quantized cursor position (`cursor_time_ms`).
    pub fn paste_notes_at_pointer_or_cursor(&mut self) -> usize {
        if let Some(ht) = &self.hover_target {
            if let Some(lane) = ht.lane {
                let snapped_ms = if ht.snapped_time_ms.is_finite() {
                    ht.snapped_time_ms.max(0.0)
                } else {
                    0.0
                };
                return self.paste_notes_at_lane_and_time(lane, snapped_ms);
            }
        }
        self.paste_notes_at_cursor()
    }

    /// Pastes clipboard notes starting at the quantized cursor position (`cursor_time_ms`),
    /// preserving original lanes.
    pub fn paste_notes_at_cursor(&mut self) -> usize {
        let cursor = self.editor_state.cursor_time_ms;
        let base_ms = if cursor.is_finite() {
            self.editor_state.quantize_time(cursor.max(0.0)).max(0.0)
        } else {
            0.0
        };
        self.paste_notes_at(base_ms)
    }

    /// Pastes clipboard notes starting at `base_time_ms` with the topmost copied lane aligned
    /// to `target_lane` (clamped so pasted notes do not exceed valid lane bounds).
    pub fn paste_notes_at_lane_and_time(&mut self, target_lane: u32, base_time_ms: f64) -> usize {
        self.paste_notes_internal(base_time_ms, Some(target_lane))
    }

    /// Pastes clipboard notes starting at `base_time_ms` as a single undoable command, skipping
    /// any note that would fall outside valid lane bounds or overlap existing/pasted notes.
    /// Newly pasted notes become the active selection and switch the tool to `EditorTool::Select`.
    pub fn paste_notes_at(&mut self, base_time_ms: f64) -> usize {
        self.paste_notes_internal(base_time_ms, None)
    }

    fn paste_notes_internal(&mut self, base_time_ms: f64, anchor_lane: Option<u32>) -> usize {
        if self.clipboard.is_empty() {
            self.status_message = "Clipboard is empty".to_string();
            return 0;
        }
        if !base_time_ms.is_finite() {
            self.status_message = "Invalid paste timestamp".to_string();
            return 0;
        }

        let base_ms = base_time_ms.max(0.0);
        let lane_count = self.lane_count() as u32;
        if lane_count == 0 {
            return 0;
        }
        let total = self.clipboard.len();
        let clip_snapshot = self.clipboard.clone();

        // Compute lane shift when anchoring the topmost copied note to a target lane.
        let delta_lane: i32 = if let Some(target_lane) = anchor_lane {
            let clamped_target = target_lane.min(lane_count - 1);
            let mut min_lane = u32::MAX;
            let mut max_lane = 0_u32;
            for clip in &clip_snapshot {
                min_lane = min_lane.min(clip.lane);
                max_lane = max_lane.max(clip.lane);
            }
            if min_lane == u32::MAX {
                0
            } else {
                let raw_delta = clamped_target as i32 - min_lane as i32;
                let min_delta = -(min_lane as i32);
                let max_delta = (lane_count as i32 - 1) - (max_lane as i32);
                if min_delta <= max_delta {
                    raw_delta.clamp(min_delta, max_delta)
                } else {
                    // Clipboard spans more lanes than the current chart: align topmost lane to 0.
                    min_delta
                }
            }
        } else {
            0
        };

        let mut to_add: Vec<Note> = Vec::with_capacity(total);
        for clip in &clip_snapshot {
            if !clip.offset_ms.is_finite() {
                continue;
            }
            let dest_lane_i32 = clip.lane as i32 + delta_lane;
            if dest_lane_i32 < 0 || dest_lane_i32 >= lane_count as i32 {
                continue;
            }
            let dest_lane = dest_lane_i32 as u32;
            let target_time_ms = base_ms + clip.offset_ms.max(0.0);
            if !target_time_ms.is_finite() || target_time_ms < 0.0 {
                continue;
            }
            let duration_ms = match clip.note_type {
                NoteType::Tap => 0.0,
                NoteType::Hold { duration_ms } => {
                    if !duration_ms.is_finite() || duration_ms <= 0.0 {
                        continue;
                    }
                    duration_ms
                }
            };
            if let Some(sfx) = &clip.sound_effect {
                if !sfx.volume.is_finite() || !(0.0..=1.0).contains(&sfx.volume) {
                    continue;
                }
            }

            if !self
                .editor_state
                .can_place_note(dest_lane, target_time_ms, duration_ms, None)
            {
                continue;
            }

            let overlaps_batch = to_add.iter().any(|existing| {
                existing.lane == dest_lane
                    && notes_overlap(
                        target_time_ms,
                        duration_ms,
                        existing.time_ms,
                        existing.duration_ms(),
                    )
            });
            if overlaps_batch {
                continue;
            }

            let note_id = self.allocate_note_id();
            to_add.push(Note {
                id: note_id,
                lane: dest_lane,
                time_ms: target_time_ms,
                note_type: clip.note_type.clone(),
                sound_effect: clip.sound_effect.clone(),
            });
        }

        if to_add.is_empty() {
            self.status_message =
                "Paste rejected: destination overlaps existing notes or exceeds lane bounds"
                    .to_string();
            return 0;
        }

        let pasted_ids: Vec<u64> = to_add.iter().map(|n| n.id).collect();
        let pasted_count = pasted_ids.len();
        if pasted_count == 1 {
            let note = to_add.into_iter().next().unwrap();
            self.editor_state
                .execute_command(Box::new(AddNoteCommand::new(note)));
        } else {
            let cmds: Vec<Box<dyn EditorCommand>> = to_add
                .into_iter()
                .map(|note| Box::new(AddNoteCommand::new(note)) as Box<dyn EditorCommand>)
                .collect();
            self.editor_state
                .execute_command(Box::new(BatchCommand::new("Paste Notes", cmds)));
        }

        self.editor_state.clear_selection();
        for id in pasted_ids {
            self.editor_state.select_note(id);
        }
        self.active_tool = EditorTool::Select;
        self.active_inspector_tab = InspectorTab::Select;

        let skipped = total - pasted_count;
        self.status_message = if skipped > 0 {
            format!("Pasted {}/{} notes ({} skipped)", pasted_count, total, skipped)
        } else if pasted_count == 1 {
            "Pasted 1 note".to_string()
        } else {
            format!("Pasted {} notes", pasted_count)
        };
        pasted_count
    }

    /// Nudges all selected notes atomically after validating bounds and non-overlap for every destination.
    pub fn nudge_selected_notes(&mut self, delta_ms: f64, delta_lane: i32) -> usize {
        if !delta_ms.is_finite() {
            return 0;
        }
        let selected_ids: HashSet<u64> = self.editor_state.selected_note_ids.clone();
        let selected_notes: Vec<Note> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| selected_ids.contains(&n.id))
            .cloned()
            .collect();

        if selected_notes.is_empty() {
            return 0;
        }

        let max_lanes = self.lane_count() as i32;
        let mut destinations: Vec<(u64, u32, u32, f64, f64, f64)> =
            Vec::with_capacity(selected_notes.len());

        for note in &selected_notes {
            let new_lane_i32 = note.lane as i32 + delta_lane;
            if new_lane_i32 < 0 || new_lane_i32 >= max_lanes {
                self.status_message = "Cannot nudge note outside lane bounds".to_string();
                return 0;
            }
            let new_time_ms = note.time_ms + delta_ms;
            if !new_time_ms.is_finite() || new_time_ms < 0.0 {
                self.status_message = "Cannot nudge note before 0.0 ms".to_string();
                return 0;
            }
            let duration_ms = note.duration_ms();
            let new_lane = new_lane_i32 as u32;

            // Validate against all non-selected notes in the chart.
            for other in &self.editor_state.chart.notes {
                if selected_ids.contains(&other.id) || other.lane != new_lane {
                    continue;
                }
                if notes_overlap(new_time_ms, duration_ms, other.time_ms, other.duration_ms()) {
                    self.status_message =
                        format!("Nudge rejected: overlap in lane {}", new_lane + 1);
                    return 0;
                }
            }

            destinations.push((
                note.id,
                note.lane,
                new_lane,
                note.time_ms,
                new_time_ms,
                duration_ms,
            ));
        }

        // Validate pairwise among moved notes themselves.
        for i in 0..destinations.len() {
            for j in (i + 1)..destinations.len() {
                let (_, _, lane_a, _, time_a, dur_a) = destinations[i];
                let (_, _, lane_b, _, time_b, dur_b) = destinations[j];
                if lane_a == lane_b && notes_overlap(time_a, dur_a, time_b, dur_b) {
                    self.status_message =
                        format!("Nudge rejected: overlap in lane {}", lane_a + 1);
                    return 0;
                }
            }
        }

        let count = destinations.len();
        if count == 1 {
            let (id, old_lane, new_lane, old_time, new_time, _) = destinations[0];
            self.editor_state.execute_command(Box::new(MoveNoteCommand::new(
                id, old_lane, new_lane, old_time, new_time,
            )));
        } else {
            let cmds: Vec<Box<dyn EditorCommand>> = destinations
                .into_iter()
                .map(|(id, old_lane, new_lane, old_time, new_time, _)| {
                    Box::new(MoveNoteCommand::new(
                        id, old_lane, new_lane, old_time, new_time,
                    )) as Box<dyn EditorCommand>
                })
                .collect();
            self.editor_state
                .execute_command(Box::new(BatchCommand::new("Nudge Selected Notes", cmds)));
        }
        self.status_message = format!("Moved {} note(s)", count);
        count
    }

    /// Adds or updates a timing point at `cursor_time_ms` (updating if within `< 1.0 ms`).
    pub fn upsert_timing_point_at_cursor(
        &mut self,
        bpm: f64,
        time_signature: (u32, u32),
        scroll_speed: f64,
    ) -> bool {
        if !bpm.is_finite()
            || bpm <= 0.0
            || time_signature.0 == 0
            || time_signature.1 == 0
            || !scroll_speed.is_finite()
            || scroll_speed <= 0.0
        {
            self.status_message = "Invalid timing point parameters".to_string();
            return false;
        }
        let cursor_ms = self.editor_state.cursor_time_ms.max(0.0);
        if let Some((idx, existing)) = self
            .editor_state
            .chart
            .timing_points
            .iter()
            .enumerate()
            .find(|(_, tp)| (tp.time_ms - cursor_ms).abs() < 1.0)
        {
            let updated = TimingPoint {
                time_ms: existing.time_ms,
                bpm,
                time_signature,
                scroll_speed,
            };
            self.editor_state
                .execute_command(Box::new(UpdateTimingPointCommand::new(idx, updated)));
            self.status_message = format!("Updated timing point at {:.1} ms", cursor_ms);
        } else {
            let new_tp = TimingPoint {
                time_ms: cursor_ms,
                bpm,
                time_signature,
                scroll_speed,
            };
            self.editor_state
                .execute_command(Box::new(AddTimingPointCommand::new(new_tp)));
            self.status_message = format!("Added timing point at {:.1} ms", cursor_ms);
        }
        true
    }

    /// Updates an existing timing point at `index` with collision and parameter validation.
    pub fn update_timing_point_at(&mut self, index: usize, new_tp: TimingPoint) -> bool {
        let tps = &self.editor_state.chart.timing_points;
        if index >= tps.len() {
            return false;
        }
        if !new_tp.bpm.is_finite()
            || new_tp.bpm <= 0.0
            || new_tp.time_signature.0 == 0
            || new_tp.time_signature.1 == 0
            || !new_tp.time_ms.is_finite()
            || new_tp.time_ms < 0.0
            || !new_tp.scroll_speed.is_finite()
            || new_tp.scroll_speed <= 0.0
        {
            self.status_message = "Invalid timing point values".to_string();
            return false;
        }
        let collides = tps
            .iter()
            .enumerate()
            .any(|(i, other)| i != index && (other.time_ms - new_tp.time_ms).abs() < 1.0);
        if collides {
            self.status_message =
                "Timing point timestamp collides with another point (< 1.0 ms)".to_string();
            return false;
        }
        self.editor_state
            .execute_command(Box::new(UpdateTimingPointCommand::new(index, new_tp)));
        self.status_message = "Updated timing point".to_string();
        true
    }

    /// Deletes the timing point at `index` while preserving at least one timing point.
    pub fn delete_timing_point_at(&mut self, index: usize) -> bool {
        if self.editor_state.chart.timing_points.len() <= 1
            || index >= self.editor_state.chart.timing_points.len()
        {
            self.status_message = "Cannot delete the last remaining timing point".to_string();
            return false;
        }
        self.editor_state
            .execute_command(Box::new(DeleteTimingPointCommand::new(index)));
        self.status_message = "Deleted timing point".to_string();
        true
    }

    /// Switches chart mode (`"4K"` or `"7K"`), blocking `7K -> 4K` if any note uses lanes `4..=6`.
    pub fn try_set_mode(&mut self, mode: &str) -> bool {
        let normalized = if mode.eq_ignore_ascii_case("4K") {
            "4K"
        } else if mode.eq_ignore_ascii_case("7K") {
            "7K"
        } else {
            self.status_message = format!("Unsupported mode '{}'", mode);
            return false;
        };

        if self
            .editor_state
            .chart
            .metadata
            .mode
            .eq_ignore_ascii_case(normalized)
        {
            return true;
        }

        if normalized == "4K"
            && self
                .editor_state
                .chart
                .notes
                .iter()
                .any(|n| n.lane >= 4)
        {
            self.status_message =
                "Cannot switch to 4K while notes exist in lanes 5-7".to_string();
            return false;
        }

        let old_meta = self.editor_state.chart.metadata.clone();
        let mut new_meta = old_meta.clone();
        new_meta.mode = normalized.to_string();
        self.editor_state
            .execute_command(Box::new(UpdateChartMetadataCommand::new(
                old_meta, new_meta,
            )));
        self.status_message = format!("Switched chart mode to {}", normalized);
        true
    }

    /// Updates chart metadata via `UpdateChartMetadataCommand` after validating BPM and mode guard.
    pub fn update_chart_metadata_fields(&mut self, new_metadata: SongMetadata) -> bool {
        if !new_metadata.bpm.is_finite() || new_metadata.bpm <= 0.0 {
            self.status_message = "Invalid BPM in metadata".to_string();
            return false;
        }
        let target_lanes = match new_metadata.mode.to_uppercase().as_str() {
            "4K" => 4,
            "7K" => 7,
            _ => {
                self.status_message = format!("Unsupported mode '{}'", new_metadata.mode);
                return false;
            }
        };
        if target_lanes == 4
            && self
                .editor_state
                .chart
                .notes
                .iter()
                .any(|n| n.lane >= 4)
        {
            self.status_message =
                "Cannot switch to 4K while notes exist in lanes 5-7".to_string();
            return false;
        }
        let old_meta = self.editor_state.chart.metadata.clone();
        if old_meta == new_metadata {
            return true;
        }
        self.editor_state
            .execute_command(Box::new(UpdateChartMetadataCommand::new(
                old_meta,
                new_metadata,
            )));
        self.status_message = "Updated chart metadata".to_string();
        true
    }

    /// Sets or clears the hitsound effect on all selected notes in a single undoable step.
    pub fn set_selected_note_sound(&mut self, sound: Option<SoundEffect>) -> usize {
        let selected_notes: Vec<(u64, Option<SoundEffect>)> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| self.editor_state.selected_note_ids.contains(&n.id))
            .map(|n| (n.id, n.sound_effect.clone()))
            .collect();
        if selected_notes.is_empty() {
            return 0;
        }
        let count = selected_notes.len();
        if count == 1 {
            let (id, old_sound) = selected_notes.into_iter().next().unwrap();
            self.editor_state
                .execute_command(Box::new(UpdateNoteSoundCommand::new(id, old_sound, sound)));
        } else {
            let cmds: Vec<Box<dyn EditorCommand>> = selected_notes
                .into_iter()
                .map(|(id, old_sound)| {
                    Box::new(UpdateNoteSoundCommand::new(id, old_sound, sound.clone()))
                        as Box<dyn EditorCommand>
                })
                .collect();
            self.editor_state
                .execute_command(Box::new(BatchCommand::new("Update Note Hitsounds", cmds)));
        }
        self.status_message = format!("Updated hitsound for {} note(s)", count);
        count
    }

    /// Nudges hold duration on all selected Hold notes, clamped against overlaps.
    pub fn nudge_selected_hold_duration(&mut self, delta_ms: f64) -> usize {
        if !delta_ms.is_finite() {
            return 0;
        }
        let selected_ids: HashSet<u64> = self.editor_state.selected_note_ids.clone();
        let selected_holds: Vec<(u64, u32, f64, f64)> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| selected_ids.contains(&n.id))
            .filter_map(|n| match n.note_type {
                NoteType::Hold { duration_ms } => Some((n.id, n.lane, n.time_ms, duration_ms)),
                NoteType::Tap => None,
            })
            .collect();
        if selected_holds.is_empty() {
            return 0;
        }

        let mut cmds: Vec<Box<dyn EditorCommand>> = Vec::new();
        for (id, lane, time_ms, orig_dur) in selected_holds {
            let desired = (orig_dur + delta_ms).max(50.0);
            let max_dur = self.max_hold_duration_for_note(id, lane, time_ms);
            let clamped = match max_dur {
                Some(m) => desired.min(m),
                None => desired,
            };
            if clamped < 50.0
                || !self
                    .editor_state
                    .can_place_note(lane, time_ms, clamped, Some(id))
            {
                continue;
            }
            if (clamped - orig_dur).abs() > 1e-6 {
                cmds.push(Box::new(ResizeHoldCommand::new(id, orig_dur, clamped)));
            }
        }

        let count = cmds.len();
        if count == 1 {
            self.editor_state.execute_command(cmds.pop().unwrap());
        } else if count > 1 {
            self.editor_state
                .execute_command(Box::new(BatchCommand::new("Resize Hold Notes", cmds)));
        }
        if count > 0 {
            self.status_message = format!("Resized {} hold note(s)", count);
        }
        count
    }

    /// Resets transient editor view state when loading or replacing a chart.
    pub fn reset_transient_view_state(&mut self) {
        let max_id = self
            .editor_state
            .chart
            .notes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0);
        self.next_note_id = max_id + 1;
        self.editor_state.clear_selection();
        self.editor_state.cursor_time_ms = 0.0;
        self.editor_state.is_playing = false;
        self.play_anchor_ms = 0.0;
        self.active_drag = DragOperation::None;
        self.hover_target = None;
        self.viewport = TimelineViewport::new(self.editor_state.zoom_level);
        self.unsaved_prompt_open = false;
    }

    /// Hit-tests notes in `lane` around `time_ms`, returning `(note_id, is_hold_tail_handle)`.
    pub fn hit_test_note(&self, lane: u32, time_ms: f64, tolerance_ms: f64) -> Option<(u64, bool)> {
        if !time_ms.is_finite() || !tolerance_ms.is_finite() {
            return None;
        }
        let tol = tolerance_ms.max(0.0);

        // 1. Prefer Tap notes within tolerance (including a Tap placed right at a Hold's end_time_ms).
        let mut best_tap: Option<(u64, f64)> = None;
        for note in &self.editor_state.chart.notes {
            if note.lane != lane || note.is_hold() {
                continue;
            }
            let dist = (time_ms - note.time_ms).abs();
            if dist <= tol && best_tap.is_none_or(|(_, best_dist)| dist < best_dist) {
                best_tap = Some((note.id, dist));
            }
        }
        if let Some((tap_id, _)) = best_tap {
            return Some((tap_id, false));
        }

        // 2. Check Hold note heads within tolerance (when closer to head than tail).
        for note in &self.editor_state.chart.notes {
            if note.lane != lane {
                continue;
            }
            if let NoteType::Hold { duration_ms } = note.note_type {
                if (time_ms - note.time_ms).abs() <= tol
                    && time_ms < note.time_ms + duration_ms * 0.5
                {
                    return Some((note.id, false));
                }
            }
        }

        // 3. Check Hold tail handles so dragging a Hold tail resizes cleanly.
        for note in &self.editor_state.chart.notes {
            if note.lane != lane {
                continue;
            }
            if let NoteType::Hold { duration_ms } = note.note_type {
                let end_ms = note.time_ms + duration_ms;
                let near_tail = (time_ms - end_ms).abs() <= tol;
                let past_midpoint = time_ms >= note.time_ms + duration_ms * 0.5;
                if near_tail && (past_midpoint || (time_ms - note.time_ms).abs() > tol) {
                    return Some((note.id, true));
                }
            }
        }

        // 4. Fall back to Hold note body spans.
        for note in &self.editor_state.chart.notes {
            if note.lane != lane {
                continue;
            }
            if let NoteType::Hold { duration_ms } = note.note_type {
                let end_ms = note.time_ms + duration_ms;
                if time_ms >= note.time_ms - tol && time_ms <= end_ms + tol {
                    return Some((note.id, false));
                }
            }
        }

        None
    }

    /// Handles pointer press in layout coordinates across the ruler and lane tracks.
    pub fn begin_pointer_down(
        &mut self,
        x: f32,
        y: f32,
        metrics: &EditorLayoutMetrics,
        shift: bool,
    ) {
        if metrics.ruler_rect.contains(x, y) {
            let t = self.viewport.x_to_time(x, metrics.ruler_rect.x).max(0.0);
            self.editor_state.cursor_time_ms = t;
            self.active_drag = DragOperation::ScrubRuler;
            return;
        }

        if !metrics.lanes_rect.contains(x, y) {
            self.active_drag = DragOperation::None;
            return;
        }
        let Some(lane) = metrics.lane_at_y(y) else {
            return;
        };

        let raw_t = self.viewport.x_to_time(x, metrics.lanes_rect.x);
        let clamped_t = raw_t.max(0.0);
        let tol = (10.0 / self.viewport.px_per_ms()).max(15.0);

        match self.active_tool {
            EditorTool::Select => {
                if let Some((note_id, is_tail)) = self.hit_test_note(lane, raw_t, tol) {
                    if shift {
                        if self.editor_state.selected_note_ids.contains(&note_id) {
                            self.editor_state.deselect_note(note_id);
                        } else {
                            self.editor_state.select_note(note_id);
                        }
                        self.active_drag = DragOperation::None;
                    } else {
                        if !self.editor_state.selected_note_ids.contains(&note_id) {
                            self.editor_state.clear_selection();
                            self.editor_state.select_note(note_id);
                        }
                        if let Some(note) =
                            self.editor_state.chart.notes.iter().find(|n| n.id == note_id)
                        {
                            if is_tail {
                                if let NoteType::Hold { duration_ms } = note.note_type {
                                    self.active_drag = DragOperation::ResizeHold {
                                        note_id,
                                        orig_duration_ms: duration_ms,
                                    };
                                }
                            } else {
                                let anchor_lane = note.lane;
                                let anchor_time_ms = note.time_ms;
                                let moving_notes: Vec<(u64, u32, f64)> = self
                                    .editor_state
                                    .chart
                                    .notes
                                    .iter()
                                    .filter(|n| {
                                        self.editor_state.selected_note_ids.contains(&n.id)
                                    })
                                    .map(|n| (n.id, n.lane, n.time_ms))
                                    .collect();
                                self.active_drag = DragOperation::MoveNote {
                                    note_id,
                                    orig_lane: anchor_lane,
                                    orig_time_ms: anchor_time_ms,
                                    pointer_offset_ms: raw_t - anchor_time_ms,
                                    moving_notes,
                                    current_delta_lane: 0,
                                    current_delta_ms: 0.0,
                                };
                            }
                        }
                    }
                } else {
                    if !shift {
                        self.editor_state.clear_selection();
                    }
                    self.active_drag = DragOperation::BoxSelect {
                        start_x: x,
                        start_y: y,
                        current_x: x,
                        current_y: y,
                        start_time_ms: raw_t,
                        current_time_ms: raw_t,
                        origin_tool: EditorTool::Select,
                        additive: shift,
                        has_dragged: false,
                    };
                }
            }
            EditorTool::TapNote => {
                // Defer tap placement until pointer up so dragging enters box selection.
                self.active_drag = DragOperation::BoxSelect {
                    start_x: x,
                    start_y: y,
                    current_x: x,
                    current_y: y,
                    start_time_ms: raw_t,
                    current_time_ms: raw_t,
                    origin_tool: EditorTool::TapNote,
                    additive: shift,
                    has_dragged: false,
                };
            }
            EditorTool::HoldNote => {
                let anchor = self.editor_state.quantize_time(clamped_t).max(0.0);
                self.active_drag = DragOperation::CreateHold {
                    lane,
                    anchor_ms: anchor,
                    current_ms: anchor,
                };
            }
            EditorTool::Eraser => {
                // Defer single-note erase until pointer up so dragging enters box selection.
                self.active_drag = DragOperation::BoxSelect {
                    start_x: x,
                    start_y: y,
                    current_x: x,
                    current_y: y,
                    start_time_ms: raw_t,
                    current_time_ms: raw_t,
                    origin_tool: EditorTool::Eraser,
                    additive: shift,
                    has_dragged: false,
                };
            }
        }
    }

    /// Updates hover target and active drag state during pointer movement.
    pub fn update_pointer_move(&mut self, x: f32, y: f32, metrics: &EditorLayoutMetrics) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let time_ms = self.viewport.x_to_time(x, metrics.lanes_rect.x);
        let snapped_time_ms = self
            .editor_state
            .quantize_time(time_ms.max(0.0))
            .max(0.0);
        let lane = metrics.lane_at_y(y);
        let tol = (10.0 / self.viewport.px_per_ms()).max(15.0);

        let (hovered_note_id, is_hold_tail_handle) = if let Some(l) = lane {
            if let Some((id, is_tail)) = self.hit_test_note(l, time_ms, tol) {
                (Some(id), is_tail)
            } else {
                (None, false)
            }
        } else {
            (None, false)
        };

        if metrics.lanes_rect.contains(x, y) || metrics.ruler_rect.contains(x, y) {
            self.hover_target = Some(HoverTarget {
                lane,
                time_ms,
                snapped_time_ms,
                hovered_note_id,
                is_hold_tail_handle,
            });
        } else {
            self.hover_target = None;
        }

        match &mut self.active_drag {
            DragOperation::None => {}
            DragOperation::ScrubRuler => {
                let t = self.viewport.x_to_time(x, metrics.ruler_rect.x).max(0.0);
                self.editor_state.cursor_time_ms = t;
            }
            DragOperation::CreateHold { current_ms, .. } => {
                *current_ms = snapped_time_ms;
            }
            DragOperation::MoveNote {
                orig_lane,
                orig_time_ms,
                pointer_offset_ms,
                moving_notes,
                current_delta_lane,
                current_delta_ms,
                ..
            } => {
                let (delta_lane, delta_ms) = Self::compute_clamped_move_deltas(
                    &self.viewport,
                    &self.editor_state,
                    x,
                    y,
                    metrics,
                    (*orig_lane, *orig_time_ms, *pointer_offset_ms),
                    moving_notes,
                );
                *current_delta_lane = delta_lane;
                *current_delta_ms = delta_ms;
            }
            DragOperation::ResizeHold { .. } => {}
            DragOperation::BoxSelect {
                start_x,
                start_y,
                current_x,
                current_y,
                current_time_ms,
                has_dragged,
                ..
            } => {
                *current_x = x;
                *current_y = y;
                *current_time_ms = time_ms;
                if !*has_dragged
                    && (x - *start_x).hypot(y - *start_y) >= BOX_SELECT_DRAG_THRESHOLD_PX
                {
                    *has_dragged = true;
                }
            }
        }
    }

    /// Finalizes any active pointer drag and commits reversible commands to `UndoStack`.
    pub fn end_pointer_up(&mut self, x: f32, y: f32, metrics: &EditorLayoutMetrics) {
        let drag = std::mem::replace(&mut self.active_drag, DragOperation::None);
        match drag {
            DragOperation::None | DragOperation::ScrubRuler => {}
            DragOperation::BoxSelect {
                start_x,
                start_y,
                start_time_ms,
                origin_tool,
                additive,
                has_dragged,
                ..
            } => {
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                let end_time_ms = self.viewport.x_to_time(x, metrics.lanes_rect.x);
                let dragged = has_dragged
                    || (x - start_x).hypot(y - start_y) >= BOX_SELECT_DRAG_THRESHOLD_PX;
                if dragged {
                    let count = self.apply_box_selection(
                        start_time_ms,
                        end_time_ms,
                        start_y,
                        y,
                        metrics,
                        additive,
                    );
                    self.active_tool = EditorTool::Select;
                    self.active_inspector_tab = InspectorTab::Select;
                    self.status_message = if count == 1 {
                        "Selected 1 note".to_string()
                    } else {
                        format!("Selected {} notes", count)
                    };
                } else {
                    match origin_tool {
                        EditorTool::Select => {
                            if !additive {
                                self.editor_state.clear_selection();
                            }
                        }
                        EditorTool::TapNote => {
                            if let Some(lane) = metrics.lane_at_y(start_y) {
                                let snapped = self
                                    .editor_state
                                    .quantize_time(start_time_ms.max(0.0))
                                    .max(0.0);
                                self.place_tap_note_checked(lane, snapped);
                            }
                        }
                        EditorTool::Eraser => {
                            if let Some(lane) = metrics.lane_at_y(start_y) {
                                let tol = (10.0 / self.viewport.px_per_ms()).max(15.0);
                                if let Some((note_id, _)) =
                                    self.hit_test_note(lane, start_time_ms, tol)
                                {
                                    self.erase_note_by_id(note_id);
                                }
                            }
                        }
                        EditorTool::HoldNote => {}
                    }
                }
            }
            DragOperation::CreateHold {
                lane,
                anchor_ms,
                current_ms: _,
            } => {
                let curr_raw = self.viewport.x_to_time(x, metrics.lanes_rect.x).max(0.0);
                let curr = self.editor_state.quantize_time(curr_raw).max(0.0);
                let start_ms = anchor_ms.min(curr).max(0.0);
                let end_ms = anchor_ms.max(curr).max(0.0);
                let bpm = self.editor_state.active_bpm_at(start_ms);
                let min_click_dur = self
                    .editor_state
                    .active_division
                    .interval_ms(bpm)
                    .max(50.0);
                let duration_ms = if (end_ms - start_ms) < 1e-3 {
                    min_click_dur
                } else {
                    (end_ms - start_ms).max(50.0)
                };

                if self
                    .editor_state
                    .can_place_note(lane, start_ms, duration_ms, None)
                {
                    let note_id = self.allocate_note_id();
                    let note = Note {
                        id: note_id,
                        lane,
                        time_ms: start_ms,
                        note_type: NoteType::Hold { duration_ms },
                        sound_effect: None,
                    };
                    self.editor_state
                        .execute_command(Box::new(AddNoteCommand::new(note)));
                    self.status_message = format!(
                        "Added Hold Note @ Lane {}, {:.1} ms ({:.1} ms)",
                        lane + 1,
                        start_ms,
                        duration_ms
                    );
                } else {
                    self.status_message = format!(
                        "Cannot place Hold Note @ Lane {}, {:.1} ms: overlaps existing note",
                        lane + 1,
                        start_ms
                    );
                }
            }
            DragOperation::MoveNote {
                note_id,
                orig_lane,
                orig_time_ms,
                pointer_offset_ms,
                moving_notes,
                ..
            } => {
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                let (delta_lane, delta_ms) = Self::compute_clamped_move_deltas(
                    &self.viewport,
                    &self.editor_state,
                    x,
                    y,
                    metrics,
                    (orig_lane, orig_time_ms, pointer_offset_ms),
                    &moving_notes,
                );
                if delta_lane != 0 || delta_ms.abs() > 1e-6 {
                    if moving_notes.len() <= 1 {
                        let target_lane = (orig_lane as i32 + delta_lane)
                            .clamp(0, (self.lane_count() as i32 - 1).max(0))
                            as u32;
                        let target_ms = (orig_time_ms + delta_ms).max(0.0);
                        self.move_note(note_id, target_lane, target_ms);
                    } else {
                        self.nudge_selected_notes(delta_ms, delta_lane);
                    }
                }
            }
            DragOperation::ResizeHold {
                note_id,
                orig_duration_ms,
            } => {
                let Some(note) = self
                    .editor_state
                    .chart
                    .notes
                    .iter()
                    .find(|n| n.id == note_id)
                else {
                    return;
                };
                let start_ms = note.time_ms;
                let raw_end = self.viewport.x_to_time(x, metrics.lanes_rect.x).max(0.0);
                let snapped_end = self.editor_state.quantize_time(raw_end).max(0.0);
                let desired_dur = (snapped_end - start_ms).max(50.0);
                if (desired_dur - orig_duration_ms).abs() > 1e-6 {
                    self.resize_hold_note(note_id, desired_dur);
                }
            }
        }
    }

    /// Computes `(delta_lane, delta_ms)` for a note-move drag, clamping the lane delta so that
    /// no participating note exceeds `[0, lane_count - 1]` and clamping the time delta so that
    /// no participating note moves before `0.0 ms`.
    fn compute_clamped_move_deltas(
        viewport: &TimelineViewport,
        editor_state: &EditorState,
        x: f32,
        y: f32,
        metrics: &EditorLayoutMetrics,
        anchor: (u32, f64, f64),
        moving_notes: &[(u64, u32, f64)],
    ) -> (i32, f64) {
        let (orig_lane, orig_time_ms, pointer_offset_ms) = anchor;
        let lane_count = if editor_state.chart.metadata.mode.eq_ignore_ascii_case("7K") {
            7_i32
        } else {
            4_i32
        };
        if lane_count <= 0 || !x.is_finite() || !y.is_finite() {
            return (0, 0.0);
        }

        let (min_lane, max_lane, min_time_ms) = if moving_notes.is_empty() {
            (orig_lane, orig_lane, orig_time_ms)
        } else {
            let mut min_l = u32::MAX;
            let mut max_l = 0_u32;
            let mut min_t = f64::INFINITY;
            for &(_, lane, time_ms) in moving_notes {
                min_l = min_l.min(lane);
                max_l = max_l.max(lane);
                min_t = min_t.min(time_ms);
            }
            (min_l, max_l, min_t)
        };

        let target_lane = metrics.lane_at_y_clamped(y).unwrap_or(orig_lane);
        let raw_delta_lane = target_lane as i32 - orig_lane as i32;
        let min_delta_lane = -(min_lane as i32);
        let max_delta_lane = (lane_count - 1) - (max_lane as i32);
        let clamped_delta_lane = if min_delta_lane <= max_delta_lane {
            raw_delta_lane.clamp(min_delta_lane, max_delta_lane)
        } else {
            0
        };

        let raw_anchor_ms =
            (viewport.x_to_time(x, metrics.lanes_rect.x) - pointer_offset_ms).max(0.0);
        let snapped_anchor_ms = editor_state.quantize_time(raw_anchor_ms).max(0.0);
        let raw_delta_ms = snapped_anchor_ms - orig_time_ms;
        let clamped_delta_ms = if !raw_delta_ms.is_finite() {
            0.0
        } else if min_time_ms + raw_delta_ms < 0.0 {
            -min_time_ms
        } else {
            raw_delta_ms
        };

        (clamped_delta_lane, clamped_delta_ms)
    }

    /// Selects all notes whose lane and time interval intersect the marquee box.
    /// Returns the total number of selected notes after applying the selection.
    fn apply_box_selection(
        &mut self,
        start_time_ms: f64,
        end_time_ms: f64,
        start_y: f32,
        end_y: f32,
        metrics: &EditorLayoutMetrics,
        additive: bool,
    ) -> usize {
        if !start_time_ms.is_finite()
            || !end_time_ms.is_finite()
            || !start_y.is_finite()
            || !end_y.is_finite()
        {
            return self.editor_state.selected_note_ids.len();
        }

        let t_min = start_time_ms.min(end_time_ms);
        let t_max = start_time_ms.max(end_time_ms);
        let y_min = start_y.min(end_y);
        let y_max = start_y.max(end_y);

        if !additive {
            self.editor_state.clear_selection();
        }

        let matched_ids: Vec<u64> = self
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|note| {
                let Some(lane_rect) = metrics.lane_rects.get(note.lane as usize) else {
                    return false;
                };
                let lane_intersects =
                    y_max >= lane_rect.y && y_min <= lane_rect.y + lane_rect.height;
                if !lane_intersects {
                    return false;
                }
                let note_end_ms = match note.note_type {
                    NoteType::Tap => note.time_ms,
                    NoteType::Hold { duration_ms } => note.time_ms + duration_ms.max(0.0),
                };
                note_end_ms >= t_min && note.time_ms <= t_max
            })
            .map(|note| note.id)
            .collect();

        for id in matched_ids {
            self.editor_state.select_note(id);
        }

        self.editor_state.selected_note_ids.len()
    }

    /// Collects hitsound IDs (`0` = tap, `1` = clap) for notes crossed in `(prev_ms, curr_ms]`
    /// strictly during continuous forward playback (`curr_ms > prev_ms` and delta < 250 ms).
    pub fn collect_hitsounds_in_window(&self, prev_ms: f64, curr_ms: f64) -> Vec<u32> {
        if !self.sfx_enabled
            || !prev_ms.is_finite()
            || !curr_ms.is_finite()
            || curr_ms <= prev_ms
            || (curr_ms - prev_ms) >= 250.0
        {
            return Vec::new();
        }

        let mut sounds = Vec::new();
        for note in &self.editor_state.chart.notes {
            if note.time_ms > prev_ms && note.time_ms <= curr_ms {
                if let Some(sfx) = &note.sound_effect {
                    if sfx.volume <= 0.0 {
                        continue;
                    }
                    if sfx.sample.to_ascii_lowercase().contains("clap") {
                        sounds.push(1);
                    } else {
                        sounds.push(0);
                    }
                } else {
                    sounds.push(0);
                }
            }
        }
        sounds
    }

    /// Handles a click on the highway canvas to place, select, or erase notes.
    pub fn handle_canvas_click(&mut self, lane: u32, time_ms: f64) {
        let clamped_time = if time_ms.is_finite() {
            time_ms.max(0.0)
        } else {
            0.0
        };
        let snapped_time = self.editor_state.quantize_time(clamped_time).max(0.0);

        match self.active_tool {
            EditorTool::Select => {
                if let Some((id, _)) = self.hit_test_note(lane, clamped_time, 50.0) {
                    self.editor_state.select_note(id);
                } else {
                    self.editor_state.clear_selection();
                }
            }
            EditorTool::TapNote => {
                self.place_tap_note_checked(lane, snapped_time);
            }
            EditorTool::HoldNote => {
                let bpm = self.editor_state.active_bpm_at(snapped_time);
                let duration_ms = self.editor_state.active_division.interval_ms(bpm).max(250.0);
                if self
                    .editor_state
                    .can_place_note(lane, snapped_time, duration_ms, None)
                {
                    let note_id = self.allocate_note_id();
                    let note = Note {
                        id: note_id,
                        lane,
                        time_ms: snapped_time,
                        note_type: NoteType::Hold { duration_ms },
                        sound_effect: None,
                    };
                    self.editor_state
                        .execute_command(Box::new(AddNoteCommand::new(note)));
                    self.status_message = format!(
                        "Added Hold Note @ Lane {}, {:.1} ms",
                        lane + 1,
                        snapped_time
                    );
                } else {
                    self.status_message = format!(
                        "Cannot place Hold Note @ Lane {}, {:.1} ms: overlaps or out of bounds",
                        lane + 1,
                        snapped_time
                    );
                }
            }
            EditorTool::Eraser => {
                if let Some((id, _)) = self.hit_test_note(lane, clamped_time, 50.0) {
                    self.erase_note_by_id(id);
                }
            }
        }
    }

    /// Sets the active grid division.
    pub fn set_grid_division(&mut self, division: GridDivision) {
        self.editor_state.active_division = division;
        self.status_message = format!("Grid snap {}", division.name());
    }

    /// Zooms the timeline in or out within bounds `[0.25, 4.0]`.
    pub fn adjust_zoom(&mut self, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        let base = if self.editor_state.zoom_level.is_finite() {
            self.editor_state.zoom_level
        } else {
            1.0
        };
        let clamped = (base + delta).clamp(
            TimelineViewport::MIN_ZOOM_LEVEL,
            TimelineViewport::MAX_ZOOM_LEVEL,
        );
        self.editor_state.zoom_level = clamped;
        self.viewport.zoom_level = clamped;
    }

    /// Moves a note in time/lane via command stack after validating placement bounds and non-overlap.
    pub fn move_note(&mut self, note_id: u64, new_lane: u32, new_time_ms: f64) {
        let Some((old_lane, old_time_ms, duration_ms)) = self
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == note_id)
            .map(|n| (n.lane, n.time_ms, n.duration_ms()))
        else {
            return;
        };
        let clamped_time = if new_time_ms.is_finite() {
            new_time_ms.max(0.0)
        } else {
            return;
        };
        let snapped_time = self.editor_state.quantize_time(clamped_time).max(0.0);
        if !self
            .editor_state
            .can_place_note(new_lane, snapped_time, duration_ms, Some(note_id))
        {
            self.status_message = format!(
                "Cannot move note to Lane {}, {:.1} ms: overlaps or out of bounds",
                new_lane + 1,
                snapped_time
            );
            return;
        }
        let cmd = MoveNoteCommand::new(note_id, old_lane, new_lane, old_time_ms, snapped_time);
        self.editor_state.execute_command(Box::new(cmd));
        self.status_message = format!(
            "Moved note to Lane {}, {:.1} ms",
            new_lane + 1,
            snapped_time
        );
    }

    /// Resizes a hold note's duration via command stack, clamping against subsequent notes in the lane.
    pub fn resize_hold_note(&mut self, note_id: u64, new_duration_ms: f64) {
        let Some((lane, time_ms, old_duration_ms)) = self
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == note_id)
            .and_then(|n| match n.note_type {
                NoteType::Hold { duration_ms } => Some((n.lane, n.time_ms, duration_ms)),
                NoteType::Tap => None,
            })
        else {
            return;
        };
        if !new_duration_ms.is_finite() {
            return;
        }
        let desired = new_duration_ms.max(50.0);
        let max_dur = self.max_hold_duration_for_note(note_id, lane, time_ms);
        let clamped = match max_dur {
            Some(m) => desired.min(m),
            None => desired,
        };
        if clamped < 50.0
            || !self
                .editor_state
                .can_place_note(lane, time_ms, clamped, Some(note_id))
        {
            self.status_message =
                "Cannot resize hold note: overlaps adjacent note in lane".to_string();
            return;
        }
        if (clamped - old_duration_ms).abs() <= 1e-6 {
            return;
        }
        let cmd = ResizeHoldCommand::new(note_id, old_duration_ms, clamped);
        self.editor_state.execute_command(Box::new(cmd));
        self.status_message = format!("Resized hold duration to {:.1} ms", clamped);
    }

    fn place_tap_note_checked(&mut self, lane: u32, snapped_time: f64) {
        if self
            .editor_state
            .can_place_note(lane, snapped_time, 0.0, None)
        {
            let note_id = self.allocate_note_id();
            let note = Note {
                id: note_id,
                lane,
                time_ms: snapped_time,
                note_type: NoteType::Tap,
                sound_effect: None,
            };
            self.editor_state
                .execute_command(Box::new(AddNoteCommand::new(note)));
            self.status_message =
                format!("Added Tap Note @ Lane {}, {:.1} ms", lane + 1, snapped_time);
        } else {
            self.status_message = format!(
                "Cannot place Tap Note @ Lane {}, {:.1} ms: overlaps or out of bounds",
                lane + 1,
                snapped_time
            );
        }
    }

    fn erase_note_by_id(&mut self, note_id: u64) {
        self.editor_state.deselect_note(note_id);
        self.editor_state
            .execute_command(Box::new(DeleteNoteCommand::new(note_id)));
        self.status_message = format!("Deleted note #{}", note_id);
    }

    fn max_hold_duration_for_note(&self, note_id: u64, lane: u32, start_ms: f64) -> Option<f64> {
        self.editor_state
            .chart
            .notes
            .iter()
            .filter(|other| other.id != note_id && other.lane == lane && other.time_ms > start_ms)
            .map(|other| other.time_ms - start_ms)
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }
}

fn notes_overlap(start_a: f64, dur_a: f64, start_b: f64, dur_b: f64) -> bool {
    let end_a = start_a + dur_a;
    let end_b = start_b + dur_b;
    if start_a <= start_b {
        if dur_a > 0.0 {
            start_b < end_a
        } else {
            start_b == start_a
        }
    } else if dur_b > 0.0 {
        start_a < end_b
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chart::{Chart, SongMetadata};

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
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: vec![],
        }
    }

    #[test]
    fn test_layout_metrics_invariants_across_resolutions() {
        let sizes = [
            (960.0_f32, 600.0_f32),
            (1280.0, 720.0),
            (1440.0, 900.0),
            (1920.0, 1080.0),
        ];
        for (w, h) in sizes {
            for lanes in [4_usize, 7_usize] {
                for inspector_open in [true, false] {
                    for show_waveform in [true, false] {
                        let metrics = EditorLayoutMetrics::compute(
                            w,
                            h,
                            lanes,
                            inspector_open,
                            show_waveform,
                        );
                        metrics.validate_invariants().unwrap_or_else(|e| {
                            panic!(
                                "Layout invariant failed for {}x{} lanes={} insp={} wf={}: {}",
                                w, h, lanes, inspector_open, show_waveform, e
                            )
                        });
                        assert_eq!(metrics.lane_rects.len(), lanes);
                    }
                }
            }
        }

        // Verify exact 960x600 budget from SPEC §4.1.
        let min_open = EditorLayoutMetrics::compute(960.0, 600.0, 4, true, true);
        assert_eq!(min_open.timeline_subbar.width, 652.0);
        assert_eq!(min_open.ruler_rect.width, 564.0);
        assert_eq!(min_open.lanes_rect.height, 400.0);

        let min_closed = EditorLayoutMetrics::compute(960.0, 600.0, 7, false, true);
        assert_eq!(min_closed.timeline_subbar.width, 900.0);
        assert_eq!(min_closed.ruler_rect.width, 812.0);
        assert!(min_closed.inspector_rect.is_none());
    }

    #[test]
    fn test_timeline_viewport_roundtrip_and_auto_follow() {
        let mut vp = TimelineViewport::default();
        assert_eq!(vp.scroll_start_ms, -150.0);

        // Roundtrip x_to_time(time_to_x(t)) == t
        let origin_x = 148.0;
        for t in [-100.0, 0.0, 500.0, 2345.67, 15000.0] {
            let x = vp.time_to_x(t, origin_x);
            let roundtrip = vp.x_to_time(x, origin_x);
            assert!((t - roundtrip).abs() < 1e-3, "t={}, got={}", t, roundtrip);
        }

        // Pan clamping at -250.0 ms
        vp.pan_by_ms(-5000.0);
        assert_eq!(vp.scroll_start_ms, -250.0);

        // Auto-follow when cursor exceeds 85% of viewport
        let width = 564.0;
        let vis = vp.visible_duration_ms(width);
        let past_edge = vp.scroll_start_ms + vis * 0.9;
        vp.ensure_cursor_visible(past_edge, width);
        assert!(vp.scroll_start_ms > -250.0);
        assert!(past_edge >= vp.scroll_start_ms && past_edge <= vp.scroll_start_ms + vis);

        // Auto-follow back toward 0.0 ms
        vp.ensure_cursor_visible(0.0, width);
        assert_eq!(vp.scroll_start_ms, -250.0);
    }

    #[test]
    fn test_pointer_drag_hold_create_forward_and_backward_and_undo() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter); // 500 ms at 120 BPM
        screen.active_tool = EditorTool::HoldNote;
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        let lane0_y = metrics.lane_rects[0].y + 10.0;
        let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
        let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);

        // Forward drag [500, 1500]
        screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
        screen.update_pointer_move(x_1500, lane0_y, &metrics);
        screen.end_pointer_up(x_1500, lane0_y, &metrics);

        assert_eq!(screen.editor_state.chart.notes.len(), 1);
        assert_eq!(screen.editor_state.chart.notes[0].time_ms, 500.0);
        assert_eq!(screen.editor_state.chart.notes[0].duration_ms(), 1000.0);

        // Backward (right-to-left) drag on lane 1: 2000 -> 1000
        let lane1_y = metrics.lane_rects[1].y + 10.0;
        let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_2000, lane1_y, &metrics, false);
        screen.update_pointer_move(x_1000, lane1_y, &metrics);
        screen.end_pointer_up(x_1000, lane1_y, &metrics);

        assert_eq!(screen.editor_state.chart.notes.len(), 2);
        let backward_note = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.lane == 1)
            .unwrap();
        assert_eq!(backward_note.time_ms, 1000.0);
        assert_eq!(backward_note.duration_ms(), 1000.0);
        assert!(screen.editor_state.chart.validate().is_ok());

        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.notes.len(), 1);
        assert!(screen.editor_state.redo());
        assert_eq!(screen.editor_state.chart.notes.len(), 2);
    }

    #[test]
    fn test_drag_move_resize_hold_and_overlap_rejections() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter); // 500ms step
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        // Place Tap at lane 0 @ 500ms, Hold at lane 1 @ 500ms (dur 500ms), Tap at lane 1 @ 2000ms.
        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(0, 500.0);
        screen.handle_canvas_click(1, 2000.0);
        screen.active_tool = EditorTool::HoldNote;
        screen.handle_canvas_click(1, 500.0);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);

        // Reject overlapping tap placement at lane 0 @ 500ms.
        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(0, 500.0);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);

        // Reject moving lane 0 Tap onto lane 1 inside Hold [500, 1000].
        let tap_id = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.lane == 0)
            .unwrap()
            .id;
        screen.move_note(tap_id, 1, 500.0);
        assert_eq!(
            screen
                .editor_state
                .chart
                .notes
                .iter()
                .find(|n| n.id == tap_id)
                .unwrap()
                .lane,
            0
        );

        // Drag move Tap from (lane 0, 500ms) -> (lane 2, 1000ms).
        screen.active_tool = EditorTool::Select;
        let lane0_y = metrics.lane_rects[0].y + 10.0;
        let lane2_y = metrics.lane_rects[2].y + 10.0;
        let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
        screen.update_pointer_move(x_1000, lane2_y, &metrics);
        screen.end_pointer_up(x_1000, lane2_y, &metrics);

        let moved_tap = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == tap_id)
            .unwrap();
        assert_eq!(moved_tap.lane, 2);
        assert_eq!(moved_tap.time_ms, 1000.0);

        // Drag resize Hold tail at lane 1 (500ms + 500ms = 1000ms) past Tap at 2000ms -> clamped to 1500ms duration (end 2000ms).
        let hold_id = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.lane == 1 && n.is_hold())
            .unwrap()
            .id;
        let lane1_y = metrics.lane_rects[1].y + 10.0;
        let x_2500 = screen.viewport.time_to_x(2500.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1000, lane1_y, &metrics, false);
        screen.update_pointer_move(x_2500, lane1_y, &metrics);
        screen.end_pointer_up(x_2500, lane1_y, &metrics);

        let resized_hold = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == hold_id)
            .unwrap();
        assert_eq!(resized_hold.duration_ms(), 1500.0);
        assert!(screen.editor_state.chart.validate().is_ok());
    }

    #[test]
    fn test_erase_sweep_and_multiselect_batch_delete_and_nudge() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter);
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(0, 500.0);
        screen.handle_canvas_click(0, 1000.0);
        screen.handle_canvas_click(1, 500.0);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);

        // Multi-select via Shift+Click on lane 0 notes.
        screen.active_tool = EditorTool::Select;
        let lane0_y = metrics.lane_rects[0].y + 10.0;
        let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_500, lane0_y, &metrics, true);
        screen.begin_pointer_down(x_1000, lane0_y, &metrics, true);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);

        // Nudge selected lane 0 notes together by +500ms (note at 500 moves to 1000 while note at 1000 moves to 1500).
        assert_eq!(screen.nudge_selected_notes(500.0, 0), 2);
        assert!(screen.editor_state.chart.validate().is_ok());

        // Nudge right by +1 lane would hit lane 1 @ 500? No, notes are at 1000 and 1500. Nudge back -500ms then +1 lane -> hits lane 1 @ 500, rejected!
        assert_eq!(screen.nudge_selected_notes(-500.0, 1), 0);

        // Batch delete selected notes and undo in one step.
        assert_eq!(screen.delete_selected_notes(), 2);
        assert_eq!(screen.editor_state.chart.notes.len(), 1);
        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.notes.len(), 3);

        // Eraser click deletes a single note without leaving Eraser tool.
        screen.active_tool = EditorTool::Eraser;
        let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1000, lane0_y, &metrics, false);
        screen.end_pointer_up(x_1000, lane0_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Eraser);
        assert_eq!(screen.editor_state.chart.notes.len(), 2);

        // Eraser left-drag box-selects remaining notes in range and switches to Select tool.
        let lane1_y = metrics.lane_rects[1].y + 10.0;
        let x_400 = screen.viewport.time_to_x(400.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_400, lane0_y, &metrics, false);
        screen.update_pointer_move(x_1500 + 20.0, lane1_y, &metrics);
        screen.end_pointer_up(x_1500 + 20.0, lane1_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
        assert_eq!(screen.delete_selected_notes(), 2);
        assert_eq!(screen.editor_state.chart.notes.len(), 0);
    }

    #[test]
    fn test_box_select_across_tools_and_hold_exclusion() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter);
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        let lane0_y = metrics.lane_rects[0].y + 10.0;
        let lane1_y = metrics.lane_rects[1].y + 10.0;
        let lane2_y = metrics.lane_rects[2].y + 10.0;
        let lane3_y = metrics.lane_rects[3].y + 10.0;

        // Place Tap notes via TapNote click (no drag) and a Hold note via HoldNote drag.
        screen.active_tool = EditorTool::TapNote;
        let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
        screen.end_pointer_up(x_500, lane0_y, &metrics);
        screen.begin_pointer_down(x_1000, lane1_y, &metrics, false);
        screen.end_pointer_up(x_1000, lane1_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::TapNote);
        assert_eq!(screen.editor_state.chart.notes.len(), 2);

        // HoldNote drag creates a hold note and does NOT box-select or switch to Select.
        screen.active_tool = EditorTool::HoldNote;
        screen.begin_pointer_down(x_1000, lane2_y, &metrics, false);
        screen.update_pointer_move(x_2000, lane2_y, &metrics);
        screen.end_pointer_up(x_2000, lane2_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::HoldNote);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);
        assert!(screen.editor_state.selected_note_ids.is_empty());

        // TapNote left-drag box-selects notes (including intersecting Hold note) and switches to Select without placing a tap note.
        screen.active_tool = EditorTool::TapNote;
        screen.active_inspector_tab = InspectorTab::Chart;
        let x_400 = screen.viewport.time_to_x(400.0, metrics.lanes_rect.x);
        let x_1200 = screen.viewport.time_to_x(1200.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1200, lane2_y, &metrics, false);
        screen.update_pointer_move(x_400, lane0_y, &metrics);
        assert!(matches!(
            screen.active_drag,
            DragOperation::BoxSelect {
                has_dragged: true,
                origin_tool: EditorTool::TapNote,
                ..
            }
        ));
        screen.end_pointer_up(x_400, lane0_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 3);

        // Select empty-space click clears selection; Shift+drag adds to existing selection.
        let x_2500 = screen.viewport.time_to_x(2500.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_2500, lane3_y, &metrics, false);
        screen.end_pointer_up(x_2500, lane3_y, &metrics);
        assert!(screen.editor_state.selected_note_ids.is_empty());

        // Select only lane 0 note first, then Shift+box-select lane 2 hold note.
        screen.begin_pointer_down(x_400, lane0_y, &metrics, false);
        screen.update_pointer_move(x_500 + 20.0, lane0_y, &metrics);
        screen.end_pointer_up(x_500 + 20.0, lane0_y, &metrics);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 1);

        let x_1800 = screen.viewport.time_to_x(1800.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1800, lane2_y, &metrics, true);
        screen.update_pointer_move(x_2000 + 20.0, lane2_y, &metrics);
        screen.end_pointer_up(x_2000 + 20.0, lane2_y, &metrics);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);

        // Eraser drag does NOT erase notes; it box-selects and switches to Select.
        screen.active_tool = EditorTool::Eraser;
        screen.begin_pointer_down(x_400, lane0_y, &metrics, false);
        screen.update_pointer_move(x_1200, lane1_y, &metrics);
        screen.end_pointer_up(x_1200, lane1_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.editor_state.chart.notes.len(), 3);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
    }

    #[test]
    fn test_multi_note_drag_move_with_lane_and_time_clamping() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter);
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(1, 500.0);
        screen.handle_canvas_click(2, 1000.0);
        assert_eq!(screen.editor_state.chart.notes.len(), 2);
        let id_a = screen.editor_state.chart.notes[0].id;
        let id_b = screen.editor_state.chart.notes[1].id;

        // Box-select both notes (lanes 1 and 2).
        let lane0_y = metrics.lane_rects[0].y + 10.0;
        let lane1_y = metrics.lane_rects[1].y + 10.0;
        let lane2_y = metrics.lane_rects[2].y + 10.0;
        let lane3_y = metrics.lane_rects[3].y + 10.0;
        let x_400 = screen.viewport.time_to_x(400.0, metrics.lanes_rect.x);
        let x_1100 = screen.viewport.time_to_x(1100.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_400, lane1_y, &metrics, false);
        screen.update_pointer_move(x_1100, lane2_y, &metrics);
        screen.end_pointer_up(x_1100, lane2_y, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);

        // Drag anchor note (lane 1, 500ms) down to lane 3, 1000ms (raw delta_lane = +2).
        // Because note B is in lane 2, lane delta must clamp to +1 so note B stays in lane 3.
        let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_500, lane1_y, &metrics, false);
        screen.update_pointer_move(x_1000, lane3_y, &metrics);
        assert!(matches!(
            screen.active_drag,
            DragOperation::MoveNote {
                current_delta_lane: 1,
                ..
            }
        ));
        screen.end_pointer_up(x_1000, lane3_y, &metrics);

        let note_a = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_a)
            .unwrap();
        let note_b = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_b)
            .unwrap();
        assert_eq!(note_a.lane, 2);
        assert!((note_a.time_ms - 1000.0).abs() < 1e-6);
        assert_eq!(note_b.lane, 3);
        assert!((note_b.time_ms - 1500.0).abs() < 1e-6);
        assert!(screen.editor_state.chart.validate().is_ok());

        // Drag note B (lane 3, 1500ms) past top edge and far left (raw delta_lane = -3, raw delta_ms = -1500).
        // Must clamp delta_lane to -2 (note A -> lane 0, note B -> lane 1) and delta_ms to -1000 (note A -> 0ms, note B -> 500ms).
        let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
        let x_0 = screen.viewport.time_to_x(0.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1500, lane3_y, &metrics, false);
        screen.update_pointer_move(x_0, metrics.lanes_rect.y - 30.0, &metrics);
        screen.end_pointer_up(x_0, metrics.lanes_rect.y - 30.0, &metrics);

        let note_a = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_a)
            .unwrap();
        let note_b = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_b)
            .unwrap();
        assert_eq!(note_a.lane, 0);
        assert!((note_a.time_ms - 0.0).abs() < 1e-6);
        assert_eq!(note_b.lane, 1);
        assert!((note_b.time_ms - 500.0).abs() < 1e-6);
        assert!(screen.editor_state.chart.validate().is_ok());

        // Single undo restores both notes atomically to (lane 2 @ 1000ms, lane 3 @ 1500ms).
        assert!(screen.editor_state.undo());
        let note_a = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_a)
            .unwrap();
        let note_b = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_b)
            .unwrap();
        assert_eq!(note_a.lane, 2);
        assert!((note_a.time_ms - 1000.0).abs() < 1e-6);
        assert_eq!(note_b.lane, 3);
        assert!((note_b.time_ms - 1500.0).abs() < 1e-6);

        // Selecting notes spanning lane 0 and lane 3 clamps delta_lane to 0 while still allowing time drag.
        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(0, 500.0);
        let id_c = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.lane == 0)
            .unwrap()
            .id;
        screen.active_tool = EditorTool::Select;
        screen.editor_state.clear_selection();
        screen.editor_state.select_note(id_c);
        screen.editor_state.select_note(id_b);

        screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
        screen.update_pointer_move(x_1000, lane3_y, &metrics);
        screen.end_pointer_up(x_1000, lane3_y, &metrics);

        let note_c = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_c)
            .unwrap();
        let note_b = screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == id_b)
            .unwrap();
        assert_eq!(note_c.lane, 0);
        assert!((note_c.time_ms - 1000.0).abs() < 1e-6);
        assert_eq!(note_b.lane, 3);
        assert!((note_b.time_ms - 2000.0).abs() < 1e-6);
    }

    #[test]
    fn test_copy_cut_paste_notes_with_undo_and_guards() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter);
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        // Place Tap on lane 0 @ 500ms and Hold on lane 2 @ 1000ms (dur 500ms).
        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(0, 500.0);
        screen.active_tool = EditorTool::HoldNote;
        let lane2_y = metrics.lane_rects[2].y + 10.0;
        let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
        let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
        screen.begin_pointer_down(x_1000, lane2_y, &metrics, false);
        screen.update_pointer_move(x_1500, lane2_y, &metrics);
        screen.end_pointer_up(x_1500, lane2_y, &metrics);
        assert_eq!(screen.editor_state.chart.notes.len(), 2);

        // Attach a custom hitsound to both notes and copy them.
        for n in screen.editor_state.chart.notes.clone() {
            screen.editor_state.select_note(n.id);
        }
        let clap = SoundEffect {
            sample: "clap.wav".to_string(),
            volume: 0.75,
        };
        assert_eq!(screen.set_selected_note_sound(Some(clap.clone())), 2);
        assert_eq!(screen.copy_selected_notes(), 2);
        assert_eq!(screen.clipboard.len(), 2);
        assert!((screen.clipboard[0].offset_ms - 0.0).abs() < 1e-6);
        assert!((screen.clipboard[1].offset_ms - 500.0).abs() < 1e-6);

        // Paste at cursor = 2000ms -> Tap @ 2000ms (lane 0), Hold @ 2500ms (lane 2, dur 500ms).
        screen.active_tool = EditorTool::TapNote;
        screen.editor_state.cursor_time_ms = 2000.0;
        assert_eq!(screen.paste_notes_at_cursor(), 2);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
        assert_eq!(screen.editor_state.chart.notes.len(), 4);
        assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
        assert!(screen.editor_state.chart.validate().is_ok());

        let pasted: Vec<&Note> = screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
            .collect();
        assert!(pasted.iter().any(|n| {
            n.lane == 0
                && (n.time_ms - 2000.0).abs() < 1e-6
                && n.note_type == NoteType::Tap
                && n.sound_effect == Some(clap.clone())
        }));
        assert!(pasted.iter().any(|n| {
            n.lane == 2
                && (n.time_ms - 2500.0).abs() < 1e-6
                && n.note_type == NoteType::Hold { duration_ms: 500.0 }
                && n.sound_effect == Some(clap.clone())
        }));

        // Pasting again at the exact same cursor (2000ms) is rejected cleanly without mutating chart.
        let prev_undo = screen.editor_state.undo_stack.undo_count();
        assert_eq!(screen.paste_notes_at_cursor(), 0);
        assert_eq!(screen.editor_state.chart.notes.len(), 4);
        assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);

        // Single undo removes both pasted notes atomically; redo restores them.
        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.notes.len(), 2);
        assert!(screen.editor_state.redo());
        assert_eq!(screen.editor_state.chart.notes.len(), 4);

        // Cut currently selected pasted notes (2), then paste at 4000ms.
        assert_eq!(screen.cut_selected_notes(), 2);
        assert_eq!(screen.editor_state.chart.notes.len(), 2);
        screen.editor_state.cursor_time_ms = 4000.0;
        assert_eq!(screen.paste_notes_at_cursor(), 2);
        assert_eq!(screen.editor_state.chart.notes.len(), 4);
        assert!(screen.editor_state.chart.notes.iter().any(|n| (n.time_ms - 4000.0).abs() < 1e-6));
        assert!(screen.editor_state.chart.notes.iter().any(|n| (n.time_ms - 4500.0).abs() < 1e-6));
        assert!(screen.editor_state.chart.validate().is_ok());

        // 7K clipboard note on lane 5 is safely skipped when pasted into a 4K chart.
        screen.clipboard.push(ClipboardNote {
            lane: 5,
            offset_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        screen.editor_state.cursor_time_ms = 6000.0;
        assert_eq!(screen.paste_notes_at_cursor(), 2);
        assert!(screen.editor_state.chart.notes.iter().all(|n| n.lane < 4));
        assert!(screen.editor_state.chart.validate().is_ok());
    }

    #[test]
    fn test_paste_aligns_top_left_note_to_mouse_hover_with_lane_clamping() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));
        screen.set_grid_division(GridDivision::Quarter);
        let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

        // Place Tap on lane 1 @ 500ms and Tap on lane 2 @ 1000ms, select both and copy.
        screen.active_tool = EditorTool::TapNote;
        screen.handle_canvas_click(1, 500.0);
        screen.handle_canvas_click(2, 1000.0);
        for n in screen.editor_state.chart.notes.clone() {
            screen.editor_state.select_note(n.id);
        }
        assert_eq!(screen.copy_selected_notes(), 2);

        // Hover mouse at lane 2, 2000ms -> top-left note lands on (lane 2, 2000ms), second on (lane 3, 2500ms).
        let lane2_y = metrics.lane_rects[2].y + 10.0;
        let lane3_y = metrics.lane_rects[3].y + 10.0;
        let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
        screen.update_pointer_move(x_2000, lane2_y, &metrics);
        assert_eq!(screen.paste_notes_at_pointer_or_cursor(), 2);
        let pasted: Vec<&Note> = screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
            .collect();
        assert!(pasted
            .iter()
            .any(|n| n.lane == 2 && (n.time_ms - 2000.0).abs() < 1e-6));
        assert!(pasted
            .iter()
            .any(|n| n.lane == 3 && (n.time_ms - 2500.0).abs() < 1e-6));

        // Hover mouse at bottom lane 3, 3500ms -> clamped so notes stay within 0..4 (lanes 2 and 3).
        let x_3500 = screen.viewport.time_to_x(3500.0, metrics.lanes_rect.x);
        screen.update_pointer_move(x_3500, lane3_y, &metrics);
        assert_eq!(screen.paste_notes_at_pointer_or_cursor(), 2);
        let clamped: Vec<&Note> = screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
            .collect();
        assert!(clamped
            .iter()
            .any(|n| n.lane == 2 && (n.time_ms - 3500.0).abs() < 1e-6));
        assert!(clamped
            .iter()
            .any(|n| n.lane == 3 && (n.time_ms - 4000.0).abs() < 1e-6));

        // Move mouse outside lane canvas -> falls back to cursor_time_ms (5000ms) with original lanes (1, 2).
        screen.update_pointer_move(10.0, metrics.status_bar.y + 5.0, &metrics);
        assert!(screen.hover_target.is_none());
        screen.editor_state.cursor_time_ms = 5000.0;
        assert_eq!(screen.paste_notes_at_pointer_or_cursor(), 2);
        let fallback: Vec<&Note> = screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
            .collect();
        assert!(fallback
            .iter()
            .any(|n| n.lane == 1 && (n.time_ms - 5000.0).abs() < 1e-6));
        assert!(fallback
            .iter()
            .any(|n| n.lane == 2 && (n.time_ms - 5500.0).abs() < 1e-6));
        assert!(screen.editor_state.chart.validate().is_ok());
    }

    #[test]
    fn test_7k_to_4k_guard_and_timing_point_upsert_resort_undo() {
        let mut chart = sample_chart("7K");
        chart.notes.push(Note {
            id: 1,
            lane: 5,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        let mut screen = EditorScreen::new(EditorState::new(chart));

        // 7K -> 4K blocked while lane 5 note exists.
        assert!(!screen.try_set_mode("4K"));
        assert_eq!(screen.editor_state.chart.metadata.mode, "7K");

        // Remove lane 5 note, then 7K -> 4K succeeds.
        screen.editor_state.select_note(1);
        assert_eq!(screen.delete_selected_notes(), 1);
        assert!(screen.try_set_mode("4K"));
        assert_eq!(screen.editor_state.chart.metadata.mode, "4K");

        // Timing point upsert at 2000.0 ms (add), then update at 2000.5 ms (< 1.0 ms proximity).
        screen.editor_state.cursor_time_ms = 2000.0;
        assert!(screen.upsert_timing_point_at_cursor(150.0, (4, 4), 1.0));
        assert_eq!(screen.editor_state.chart.timing_points.len(), 2);

        screen.editor_state.cursor_time_ms = 2000.5;
        assert!(screen.upsert_timing_point_at_cursor(180.0, (3, 4), 1.2));
        assert_eq!(screen.editor_state.chart.timing_points.len(), 2);
        assert_eq!(screen.editor_state.chart.timing_points[1].bpm, 180.0);

        // Add another timing point at 5000.0 ms, then move index 2 before index 1 (to 1000.0 ms) -> re-sorts, undo restores.
        screen.editor_state.cursor_time_ms = 5000.0;
        assert!(screen.upsert_timing_point_at_cursor(200.0, (4, 4), 1.0));
        assert_eq!(screen.editor_state.chart.timing_points.len(), 3);
        let pre_move = screen.editor_state.chart.timing_points.clone();
        assert!(screen.update_timing_point_at(
            2,
            TimingPoint {
                time_ms: 1000.0,
                bpm: 95.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }
        ));
        assert_eq!(screen.editor_state.chart.timing_points[1].time_ms, 1000.0);
        assert!(screen.editor_state.chart.validate().is_ok());
        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.timing_points, pre_move);
    }

    #[test]
    fn test_cursor_stepping_formatting_and_hitsound_scrub_guard() {
        let mut chart = sample_chart("4K");
        chart.notes.push(Note {
            id: 1,
            lane: 0,
            time_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        chart.notes.push(Note {
            id: 2,
            lane: 1,
            time_ms: 520.0,
            note_type: NoteType::Tap,
            sound_effect: Some(SoundEffect {
                sample: "clap.wav".to_string(),
                volume: 1.0,
            }),
        });
        let mut screen = EditorScreen::new(EditorState::new(chart));
        screen.set_grid_division(GridDivision::Quarter); // 500 ms per beat at 120 BPM

        assert_eq!(EditorScreen::format_time_mm_ss_ms(0.0), "00:00.000");
        assert_eq!(EditorScreen::format_time_mm_ss_ms(61385.0), "01:01.385");

        assert_eq!(screen.format_musical_position(0.0), "1:1.0");
        assert_eq!(screen.format_musical_position(500.0), "1:2.0");
        assert_eq!(screen.format_musical_position(2000.0), "2:1.0");

        screen.step_cursor_by_grid(1);
        assert!((screen.editor_state.cursor_time_ms - 500.0).abs() < 1e-6);
        screen.step_cursor_by_grid(-2);
        assert_eq!(screen.editor_state.cursor_time_ms, 0.0);

        // Hitsounds trigger during continuous forward playback (< 250ms delta).
        assert_eq!(screen.collect_hitsounds_in_window(490.0, 530.0), vec![0, 1]);
        // Scrubbing backward or jumping >= 250ms returns empty.
        assert!(screen.collect_hitsounds_in_window(600.0, 400.0).is_empty());
        assert!(screen.collect_hitsounds_in_window(0.0, 600.0).is_empty());

        screen.sfx_enabled = false;
        assert!(screen.collect_hitsounds_in_window(490.0, 530.0).is_empty());
    }

    #[test]
    fn test_playback_controls_inspector_helpers_and_reset() {
        let mut chart = sample_chart("4K");
        chart.notes.push(Note {
            id: 1,
            lane: 0,
            time_ms: 500.0,
            note_type: NoteType::Hold { duration_ms: 250.0 },
            sound_effect: None,
        });
        chart.notes.push(Note {
            id: 2,
            lane: 0,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });

        let mut screen = EditorScreen::new(EditorState::new(chart));
        screen.editor_state.cursor_time_ms = 1200.0;
        assert!(screen.toggle_playback());
        assert_eq!(screen.play_anchor_ms, 1200.0);
        screen.editor_state.cursor_time_ms = 2500.0;
        screen.stop_playback();
        assert!(!screen.editor_state.is_playing);
        assert_eq!(screen.editor_state.cursor_time_ms, 1200.0);
        // Second stop when already at anchor returns to 0.0 ms.
        screen.stop_playback();
        assert_eq!(screen.editor_state.cursor_time_ms, 0.0);

        // Rate & triplet cycles.
        assert!((screen.cycle_playback_rate() - 0.75).abs() < 1e-4);
        assert!((screen.cycle_playback_rate() - 0.5).abs() < 1e-4);
        assert!((screen.cycle_playback_rate() - 1.0).abs() < 1e-4);

        screen.cycle_triplet_or_fine_division();
        assert_eq!(screen.editor_state.active_division, GridDivision::TripletEighth);
        screen.cycle_triplet_or_fine_division();
        assert_eq!(screen.editor_state.active_division, GridDivision::Triplet16th);
        screen.cycle_triplet_or_fine_division();
        assert_eq!(screen.editor_state.active_division, GridDivision::Triplet32nd);
        screen.cycle_triplet_or_fine_division();
        assert_eq!(screen.editor_state.active_division, GridDivision::SixtyFourth);

        // Inspector note edits: sound and hold duration clamped before note 2 at 1000ms.
        screen.editor_state.select_note(1);
        assert_eq!(
            screen.set_selected_note_sound(Some(SoundEffect {
                sample: "clap.wav".to_string(),
                volume: 0.9,
            })),
            1
        );
        assert!(screen.editor_state.chart.notes[0].sound_effect.is_some());
        assert_eq!(screen.nudge_selected_hold_duration(1000.0), 1);
        assert_eq!(screen.editor_state.chart.notes[0].duration_ms(), 500.0);

        // Delete last timing point must fail.
        assert!(!screen.delete_timing_point_at(0));
        assert_eq!(screen.editor_state.chart.timing_points.len(), 1);

        // Reset transient view state.
        screen.unsaved_prompt_open = true;
        screen.viewport.pan_by_ms(1000.0);
        screen.reset_transient_view_state();
        assert!(!screen.unsaved_prompt_open);
        assert_eq!(screen.viewport.scroll_start_ms, TimelineViewport::DEFAULT_SCROLL_START_MS);
        assert!(screen.editor_state.selected_note_ids.is_empty());
        assert_eq!(screen.editor_state.cursor_time_ms, 0.0);
    }

    #[test]
    fn test_step_cursor_across_divisions_and_non_finite_viewport_guards() {
        let mut screen = EditorScreen::new(EditorState::new(sample_chart("4K")));

        // 1/16 at 120 BPM = 125 ms per step.
        screen.set_grid_division(GridDivision::Sixteenth);
        screen.editor_state.cursor_time_ms = 0.0;
        screen.step_cursor_by_grid(1);
        assert!((screen.editor_state.cursor_time_ms - 125.0).abs() < 1e-6);
        screen.step_cursor_by_grid(1);
        assert!((screen.editor_state.cursor_time_ms - 250.0).abs() < 1e-6);
        screen.step_cursor_by_grid(-1);
        assert!((screen.editor_state.cursor_time_ms - 125.0).abs() < 1e-6);

        // 1/1 Whole at 120 BPM = 2000 ms per measure.
        screen.set_grid_division(GridDivision::Whole);
        screen.editor_state.cursor_time_ms = 500.0;
        screen.step_cursor_by_grid(1);
        assert!((screen.editor_state.cursor_time_ms - 2000.0).abs() < 1e-6);
        screen.step_cursor_by_grid(-1);
        assert!((screen.editor_state.cursor_time_ms - 0.0).abs() < 1e-6);

        // Free mode steps by 10 ms clamped >= 0.0.
        screen.set_grid_division(GridDivision::Free);
        screen.step_cursor_by_grid(3);
        assert!((screen.editor_state.cursor_time_ms - 30.0).abs() < 1e-6);
        screen.step_cursor_by_grid(-10);
        assert_eq!(screen.editor_state.cursor_time_ms, 0.0);

        // Non-finite guards on TimelineViewport & EditorScreen::adjust_zoom.
        let vp_nan = TimelineViewport::new(f32::NAN);
        assert_eq!(vp_nan.zoom_level, 1.0);
        let vp_inf = TimelineViewport::new(f32::INFINITY);
        assert_eq!(vp_inf.zoom_level, 1.0);

        let mut vp = TimelineViewport::default();
        vp.pan_by_ms(f64::NAN);
        vp.pan_by_ms(f64::INFINITY);
        vp.pan_by_px(f32::NAN);
        vp.zoom_around_x(f32::NAN, 200.0, 148.0);
        vp.zoom_around_x(2.0, f32::NAN, 148.0);
        vp.zoom_around_x(f32::INFINITY, 200.0, 148.0);
        vp.ensure_cursor_visible(f64::NAN, 500.0);
        vp.ensure_cursor_visible(1000.0, f32::NAN);
        vp.ensure_cursor_visible(1000.0, f32::INFINITY);
        assert_eq!(vp.zoom_level, 1.0);
        assert_eq!(vp.scroll_start_ms, TimelineViewport::DEFAULT_SCROLL_START_MS);

        screen.adjust_zoom(f32::NAN);
        screen.adjust_zoom(f32::INFINITY);
        screen.adjust_zoom(f32::NEG_INFINITY);
        assert_eq!(screen.editor_state.zoom_level, 1.0);
        assert_eq!(screen.viewport.zoom_level, 1.0);
    }

    #[test]
    fn test_hit_test_prefers_boundary_tap_over_hold_tail() {
        let mut chart = sample_chart("4K");
        chart.notes.push(Note {
            id: 10,
            lane: 0,
            time_ms: 500.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        });
        chart.notes.push(Note {
            id: 11,
            lane: 0,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        chart.notes.push(Note {
            id: 12,
            lane: 1,
            time_ms: 500.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        });

        let screen = EditorScreen::new(EditorState::new(chart));
        // Clicking at 1000ms in lane 0 should hit Tap note #11, not Hold #10's tail handle.
        assert_eq!(screen.hit_test_note(0, 1000.0, 20.0), Some((11, false)));
        // Clicking at 500ms in lane 0 hits Hold #10 head.
        assert_eq!(screen.hit_test_note(0, 500.0, 20.0), Some((10, false)));
        // Clicking at 1000ms in lane 1 (no Tap note) hits Hold #12 tail handle.
        assert_eq!(screen.hit_test_note(1, 1000.0, 20.0), Some((12, true)));
    }
}
