//! Real-time input handling, key event mapping, and anti-ghosting buffer.

use std::collections::VecDeque;
use crate::core::mode::{InputEvent, KeyAction};
use crate::engine::lane::LaneConfig;

/// Real-time input processor buffering and dispatching key events to game lanes.
#[derive(Debug, Clone)]
pub struct InputEngine {
    config: LaneConfig,
    event_queue: VecDeque<InputEvent>,
    active_keys: Vec<bool>,
}

impl InputEngine {
    /// Creates a new input engine with the given lane configuration.
    pub fn new(config: LaneConfig) -> Self {
        let lane_count = config.lane_count;
        Self {
            config,
            event_queue: VecDeque::new(),
            active_keys: vec![false; lane_count],
        }
    }

    /// Feeds a raw key event by key name, mapping it to a lane.
    pub fn process_key(&mut self, key_name: &str, action: KeyAction, timestamp_ms: f64) -> Option<InputEvent> {
        if let Some(lane) = self.config.key_to_lane(key_name) {
            let is_pressed = matches!(action, KeyAction::Press);
            
            // Anti-ghosting: ignore redundant key press repeats from OS
            if self.active_keys[lane] == is_pressed && is_pressed {
                return None;
            }
            self.active_keys[lane] = is_pressed;

            let event = InputEvent {
                lane: lane as u32,
                action,
                timestamp_ms,
            };
            self.event_queue.push_back(event);
            Some(event)
        } else {
            None
        }
    }

    /// Enqueues a pre-mapped InputEvent.
    pub fn push_event(&mut self, event: InputEvent) {
        if (event.lane as usize) < self.config.lane_count {
            self.event_queue.push_back(event);
        }
    }

    /// Pops the next input event in chronological order.
    pub fn pop_event(&mut self) -> Option<InputEvent> {
        self.event_queue.pop_front()
    }

    /// Returns the currently active (held) state for all lanes.
    pub fn lane_states(&self) -> &[bool] {
        &self.active_keys
    }

    /// Clears the input queue and active key state.
    pub fn reset(&mut self) {
        self.event_queue.clear();
        self.active_keys.fill(false);
    }
}
