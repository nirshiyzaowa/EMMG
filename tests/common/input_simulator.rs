//! Deterministic input sequence simulation, automated player strategies, and headless simulation runner.

#![allow(dead_code)]

pub use emmg::core::chart::{Chart, NoteType};
pub use emmg::core::judgment::{HitJudgment, JudgmentResult};
pub use emmg::core::mode::{GameMode, GameState, InputEvent, KeyAction};
pub use emmg::core::scoring::{ClearBadge, Grade, ScoreTracker};
use std::collections::VecDeque;

/// Deterministic chronological event queue for input events.
#[derive(Debug, Clone, Default)]
pub struct InputQueue {
    events: VecDeque<InputEvent>,
}

impl InputQueue {
    pub fn new() -> Self {
        Self {
            events: VecDeque::new(),
        }
    }

    pub fn push_press(&mut self, lane: u32, timestamp_ms: f64) {
        self.push_event(InputEvent {
            lane,
            action: KeyAction::Press,
            timestamp_ms,
        });
    }

    pub fn push_release(&mut self, lane: u32, timestamp_ms: f64) {
        self.push_event(InputEvent {
            lane,
            action: KeyAction::Release,
            timestamp_ms,
        });
    }

    pub fn push_tap(&mut self, lane: u32, timestamp_ms: f64, hold_duration_ms: f64) {
        self.push_press(lane, timestamp_ms);
        self.push_release(lane, timestamp_ms + hold_duration_ms);
    }

    pub fn push_hold(&mut self, lane: u32, start_time_ms: f64, end_time_ms: f64) {
        self.push_press(lane, start_time_ms);
        self.push_release(lane, end_time_ms);
    }

    pub fn push_event(&mut self, event: InputEvent) {
        let idx = self
            .events
            .iter()
            .position(|e| e.timestamp_ms > event.timestamp_ms);
        match idx {
            Some(i) => self.events.insert(i, event),
            None => self.events.push_back(event),
        }
    }

    pub fn drain_up_to(&mut self, current_time_ms: f64) -> Vec<InputEvent> {
        let mut ready = Vec::new();
        while let Some(front) = self.events.front() {
            if front.timestamp_ms <= current_time_ms {
                ready.push(self.events.pop_front().unwrap());
            } else {
                break;
            }
        }
        ready
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn events(&self) -> &VecDeque<InputEvent> {
        &self.events
    }
}

/// Fluent builder and injector for mock input event streams.
#[derive(Debug, Default, Clone)]
pub struct MockInputSimulator {
    queue: InputQueue,
}

impl MockInputSimulator {
    pub fn new() -> Self {
        Self {
            queue: InputQueue::new(),
        }
    }

    pub fn press(mut self, lane: u32, timestamp_ms: f64) -> Self {
        self.queue.push_press(lane, timestamp_ms);
        self
    }

    pub fn release(mut self, lane: u32, timestamp_ms: f64) -> Self {
        self.queue.push_release(lane, timestamp_ms);
        self
    }

    pub fn tap(mut self, lane: u32, timestamp_ms: f64, duration_ms: f64) -> Self {
        self.queue.push_tap(lane, timestamp_ms, duration_ms);
        self
    }

    pub fn hold(mut self, lane: u32, start_time_ms: f64, end_time_ms: f64) -> Self {
        self.queue.push_hold(lane, start_time_ms, end_time_ms);
        self
    }

    /// Automatically generates an All-Marvelous perfect play input stream for a chart.
    pub fn perfect_play(mut self, chart: &Chart) -> Self {
        for note in &chart.notes {
            match note.note_type {
                NoteType::Tap => {
                    self = self.tap(note.lane, note.time_ms, 50.0);
                }
                NoteType::Hold { duration_ms } => {
                    self = self.hold(note.lane, note.time_ms, note.time_ms + duration_ms);
                }
            }
        }
        self
    }

    /// Generates an input stream with a constant timing offset (in ms) applied to every note.
    pub fn offset_play(mut self, chart: &Chart, offset_ms: f64) -> Self {
        for note in &chart.notes {
            let hit_t = (note.time_ms + offset_ms).max(0.0);
            match note.note_type {
                NoteType::Tap => {
                    self = self.tap(note.lane, hit_t, 50.0);
                }
                NoteType::Hold { duration_ms } => {
                    self = self.hold(note.lane, hit_t, note.time_ms + duration_ms);
                }
            }
        }
        self
    }

    /// Simulates hold note execution with key release and re-press (chatter/bounce).
    pub fn hold_with_chatter(
        mut self,
        lane: u32,
        start_ms: f64,
        duration_ms: f64,
        release_ms: f64,
        re_press_ms: f64,
    ) -> Self {
        self = self
            .press(lane, start_ms)
            .release(lane, release_ms)
            .press(lane, re_press_ms)
            .release(lane, start_ms + duration_ms);
        self
    }

    /// Simulates rapid key mashing bursts across multiple lanes.
    pub fn mashing(mut self, lanes: &[u32], start_ms: f64, end_ms: f64, interval_ms: f64) -> Self {
        let mut t = start_ms;
        while t <= end_ms {
            for &lane in lanes {
                self = self.tap(lane, t, (interval_ms * 0.4).max(1.0));
            }
            t += interval_ms;
        }
        self
    }

    pub fn build_queue(self) -> InputQueue {
        self.queue
    }

    pub fn events(&self) -> &VecDeque<InputEvent> {
        self.queue.events()
    }
}

/// Automated player generator creating synthetic input streams from charts.
pub struct AutoPlayer;

impl AutoPlayer {
    /// Perfect Play: Hits every tap note at exact timestamp and holds until duration completes.
    pub fn perfect_play(chart: &Chart) -> InputQueue {
        MockInputSimulator::new().perfect_play(chart).build_queue()
    }

    /// Offset Play: Hits notes with a constant early/late bias.
    pub fn offset_play(chart: &Chart, offset_ms: f64) -> InputQueue {
        MockInputSimulator::new().offset_play(chart, offset_ms).build_queue()
    }

    /// Hold Chatter Play: Releases key during hold for given duration to test grace period.
    pub fn hold_with_chatter(chart: &Chart, chatter_release_duration_ms: f64) -> InputQueue {
        let mut queue = InputQueue::new();
        for note in &chart.notes {
            match note.note_type {
                NoteType::Tap => {
                    queue.push_tap(note.lane, note.time_ms, 50.0);
                }
                NoteType::Hold { duration_ms } => {
                    let mid_time = note.time_ms + (duration_ms * 0.5);
                    // Initial press
                    queue.push_press(note.lane, note.time_ms);
                    // Key released briefly
                    queue.push_release(note.lane, mid_time);
                    // Key re-pressed after chatter duration
                    queue.push_press(note.lane, mid_time + chatter_release_duration_ms);
                    // Final release at end of hold
                    queue.push_release(note.lane, note.time_ms + duration_ms);
                }
            }
        }
        queue
    }

    /// Mashing Play: Spams inputs on given lanes across the song range.
    pub fn mashing(lanes: &[u32], start_ms: f64, end_ms: f64, interval_ms: f64) -> InputQueue {
        MockInputSimulator::new().mashing(lanes, start_ms, end_ms, interval_ms).build_queue()
    }
}

/// Individual simulation judgment record.
#[derive(Debug, Clone, PartialEq)]
pub struct SimulationJudgement {
    pub note_id: u64,
    pub lane: u32,
    pub judgment: HitJudgment,
    pub offset_ms: f64,
}

/// Results summary after running a simulated song playthrough.
#[derive(Debug, Clone)]
pub struct SimulationSummary {
    pub final_score: u32,
    pub final_grade: Grade,
    pub final_accuracy: f64,
    pub max_combo: u32,
    pub marvelous_count: u32,
    pub great_count: u32,
    pub good_count: u32,
    pub bad_count: u32,
    pub miss_count: u32,
    pub clear_badge: ClearBadge,
    pub total_judgements: usize,
    pub all_judgments: Vec<JudgmentResult>,
}

/// Headless simulation driver for advancing game state against an input stream.
pub struct SimulationDriver;

impl SimulationDriver {
    /// Runs a deterministic headless simulation of gameplay.
    pub fn run_simulation(
        state: &mut dyn GameState,
        mut input_queue: InputQueue,
        duration_ms: f64,
        step_ms: f64,
    ) -> SimulationSummary {
        let mut current_time = 0.0;
        let mut all_results = Vec::new();

        while current_time <= duration_ms {
            let ready_inputs = input_queue.drain_up_to(current_time);
            for event in ready_inputs {
                if let Some(res) = state.handle_input(event) {
                    all_results.push(res);
                }
            }

            let tick_results = state.update(current_time);
            all_results.extend(tick_results);

            current_time += step_ms;
        }

        let tracker = state.score_tracker();
        SimulationSummary {
            final_score: tracker.current_score(),
            final_grade: tracker.final_grade(),
            final_accuracy: tracker.accuracy_percentage(),
            max_combo: tracker.max_combo,
            marvelous_count: tracker.marvelous_count,
            great_count: tracker.great_count,
            good_count: tracker.good_count,
            bad_count: tracker.bad_count,
            miss_count: tracker.miss_count,
            clear_badge: tracker.clear_badge(),
            total_judgements: all_results.len(),
            all_judgments: all_results,
        }
    }
}
