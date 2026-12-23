//! Gameplay screen, real-time HUD, score/combo animations, and pause overlay.

use std::collections::HashSet;

use crate::core::judgment::{Judgment, JudgmentResult};
use crate::core::mode::{InputEvent, KeyAction};
use crate::engine::state::VerticalLaneState;
use crate::ui::canvas::{HighwayLayout, JudgmentSplashAnimation};
use crate::ui::components::modal::Modal;

/// Formats a 7-digit score string for the HUD.
#[inline]
pub fn format_score_hud(score: u32) -> String {
    format!("{:07}", score)
}

/// Formats an accuracy percentage string with two decimal places.
#[inline]
pub fn format_accuracy_hud(acc: f64) -> String {
    format!("{:.2}%", acc)
}

/// Minimum time gap between consecutive judgment splash start times (ms).
const SPLASH_STAGGER_MS: f64 = 70.0;

/// Duration of each floating judgment text animation (ms).
const SPLASH_DURATION_MS: f64 = 550.0;

/// Real-time Gameplay screen managing simulation ticks, canvas highway rendering, HUD, and pause.
#[derive(Debug, Clone)]
pub struct GameplayScreen {
    pub state: VerticalLaneState,
    pub highway_layout: HighwayLayout,
    pub splash_animations: Vec<JudgmentSplashAnimation>,
    pub pending_splashes: Vec<JudgmentSplashAnimation>,
    pub is_paused: bool,
    pub pause_modal: Modal,
    pub hit_note_ids: HashSet<u64>,
}

impl GameplayScreen {
    /// Creates a new gameplay screen from a simulation state and screen dimensions.
    pub fn new(state: VerticalLaneState, receptor_y: f32, height: f32, hi_speed: f32) -> Self {
        let lane_count = state.lane_count;
        let highway_layout = if lane_count == 7 {
            HighwayLayout::new_7k(receptor_y, height, hi_speed)
        } else {
            HighwayLayout::new_4k(receptor_y, height, hi_speed)
        };

        Self {
            state,
            highway_layout,
            splash_animations: Vec::new(),
            pending_splashes: Vec::new(),
            is_paused: false,
            pause_modal: Modal::pause_menu(),
            hit_note_ids: HashSet::new(),
        }
    }

    /// Enqueues a judgment splash, staggering its start time if another splash just appeared.
    fn push_splash(&mut self, judgment: Judgment, offset_ms: f64, lane: u32, timestamp_ms: f64) {
        let last_start = self
            .pending_splashes
            .last()
            .or_else(|| self.splash_animations.last())
            .map(|s| s.start_time_ms);

        let start_time_ms = match last_start {
            Some(prev) if prev + SPLASH_STAGGER_MS > timestamp_ms => {
                (prev + SPLASH_STAGGER_MS).min(timestamp_ms + 300.0)
            }
            _ => timestamp_ms,
        };

        let mut anim = JudgmentSplashAnimation::new(judgment, offset_ms, lane, start_time_ms);
        anim.duration_ms = SPLASH_DURATION_MS;

        if start_time_ms <= timestamp_ms {
            self.splash_animations.push(anim);
        } else {
            self.pending_splashes.push(anim);
        }
    }

    /// Advances simulation time and updates active splash animations.
    pub fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        if self.is_paused {
            return Vec::new();
        }

        let new_judgments = self.state.update_sim(current_time_ms);
        for res in &new_judgments {
            if res.judgment != Judgment::Miss {
                self.hit_note_ids.insert(res.note_id);
            }
            self.push_splash(res.judgment, res.offset_ms, res.lane, current_time_ms);
        }

        // Promote staggered splashes whose start time has arrived.
        let mut ready = Vec::new();
        self.pending_splashes.retain(|anim| {
            if anim.start_time_ms <= current_time_ms {
                ready.push(anim.clone());
                false
            } else {
                true
            }
        });
        self.splash_animations.extend(ready);

        // Retain only active animations
        self.splash_animations.retain_mut(|anim| anim.update(current_time_ms));
        new_judgments
    }

    /// Handles a key input action.
    pub fn handle_key_input(&mut self, key_name: &str, is_press: bool, timestamp_ms: f64) -> Option<JudgmentResult> {
        if self.is_paused {
            return None;
        }

        if let Some(lane) = self.highway_layout.key_bindings.iter().position(|k| k.eq_ignore_ascii_case(key_name)) {
            let action = if is_press { KeyAction::Press } else { KeyAction::Release };
            let event = InputEvent {
                lane: lane as u32,
                action,
                timestamp_ms,
            };
            let result = self.state.handle_input_event(event);
            if let Some(ref res) = result {
                if res.judgment != Judgment::Miss {
                    self.hit_note_ids.insert(res.note_id);
                }
                self.push_splash(res.judgment, res.offset_ms, res.lane, timestamp_ms);
            }
            result
        } else {
            None
        }
    }

    /// Toggles pause overlay.
    pub fn toggle_pause(&mut self) {
        self.is_paused = !self.is_paused;
        self.pause_modal.is_open = self.is_paused;
    }

    /// Returns whether the chart has completed (all notes judged).
    pub fn is_finished(&self) -> bool {
        self.state.is_finished()
    }
}
