//! Seamless test-play bridge between editor timeline and gameplay state.

use crate::core::chart::Chart;
use crate::engine::state::VerticalLaneState;

/// Seamless test-play bridge preserving editor state across gameplay sessions.
#[derive(Debug, Clone)]
pub struct TestPlayBridge {
    pub cursor_ms: f64,
    pub preroll_ms: f64,
    pub is_active: bool,
}

impl TestPlayBridge {
    /// Launches a new test-play session starting from editor cursor timestamp.
    pub fn launch_from_cursor(cursor_ms: f64) -> Self {
        Self {
            cursor_ms,
            preroll_ms: 1500.0, // Standard 1.5s pre-roll
            is_active: true,
        }
    }

    /// Computes the effective simulation start timestamp with pre-roll clamping.
    pub fn start_time_ms(&self) -> f64 {
        (self.cursor_ms - self.preroll_ms).max(0.0)
    }

    /// Creates an in-memory `VerticalLaneState` pre-rolled to the start timestamp.
    pub fn create_simulation(&self, chart: &Chart) -> (VerticalLaneState, f64) {
        let lane_count = if chart.metadata.mode == "7K" { 7 } else { 4 };
        let mut state = VerticalLaneState::new(chart.clone(), lane_count);
        let start_time_ms = self.start_time_ms();
        state.pre_roll_to(start_time_ms);
        (state, start_time_ms)
    }

    /// Aborts the test-play session and returns the original cursor timestamp.
    pub fn abort(&mut self) -> f64 {
        self.is_active = false;
        self.cursor_ms
    }
}
