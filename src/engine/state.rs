//! Core vertical lane gameplay simulation state machine.

use crate::core::chart::{Chart, NoteType};
use crate::core::judgment::{
    evaluate_hit, Judgment, JudgmentResult, BAD_WINDOW_MS, HOLD_GRACE_PERIOD_MS,
};
use crate::core::mode::{
    FrameSnapshot, GameState, InputEvent, KeyAction, NoteRenderSnapshot,
};
use crate::core::scoring::ScoreTracker;
use crate::engine::note::{HoldState, SimNote};

/// Hitsound trigger event captured during gameplay simulation.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggeredHitsound {
    pub time_ms: f64,
    pub sample_name: String,
    pub volume: f32,
}

/// Vertical lane gameplay simulation state machine for 4K / 7K modes.
#[derive(Debug, Clone)]
pub struct VerticalLaneState {
    pub chart: Chart,
    pub notes: Vec<SimNote>,
    pub score_tracker: ScoreTracker,
    pub lane_count: usize,
    pub lane_pressed: Vec<bool>,
    pub current_time_ms: f64,
    pub recent_judgments: Vec<JudgmentResult>,
    pub triggered_hitsounds: Vec<TriggeredHitsound>,
}

impl VerticalLaneState {
    /// Creates a new gameplay state from a chart and lane count.
    pub fn new(chart: Chart, lane_count: usize) -> Self {
        let total_notes = chart.notes.len() as u32;
        let sim_notes = chart
            .notes
            .iter()
            .cloned()
            .map(SimNote::new)
            .collect();

        Self {
            chart,
            notes: sim_notes,
            score_tracker: ScoreTracker::new(total_notes),
            lane_count,
            lane_pressed: vec![false; lane_count],
            current_time_ms: 0.0,
            recent_judgments: Vec::new(),
            triggered_hitsounds: Vec::new(),
        }
    }

    /// Advances simulation time, checks auto-misses, hold completions, and grace periods.
    pub fn update_sim(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        self.current_time_ms = current_time_ms;
        let mut new_judgments = Vec::new();

        for sim_note in &mut self.notes {
            if sim_note.judged {
                continue;
            }

            match sim_note.note.note_type {
                NoteType::Tap => {
                    // Tap note auto-miss past Bad window (+135ms)
                    if current_time_ms > sim_note.note.time_ms + BAD_WINDOW_MS {
                        sim_note.judged = true;
                        let res = JudgmentResult {
                            note_id: sim_note.note.id,
                            lane: sim_note.note.lane,
                            judgment: Judgment::Miss,
                            offset_ms: BAD_WINDOW_MS + 1.0,
                            sound_effect: None,
                        };
                        self.score_tracker.record_judgment(&res);
                        new_judgments.push(res);
                    }
                }
                NoteType::Hold { duration_ms } => {
                    let end_time = sim_note.note.time_ms + duration_ms;
                    if let Some(ref mut state) = sim_note.hold_state {
                        match state {
                            HoldState::Pending => {
                                // Head missed past Bad window (+135ms)
                                if current_time_ms > sim_note.note.time_ms + BAD_WINDOW_MS {
                                    *state = HoldState::Dropped;
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Miss,
                                        offset_ms: BAD_WINDOW_MS + 1.0,
                                        sound_effect: None,
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::Holding { .. } => {
                                // Completed hold while holding
                                if current_time_ms >= end_time {
                                    *state = HoldState::Completed {
                                        final_judgment: Judgment::Marvelous,
                                    };
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Marvelous,
                                        offset_ms: 0.0,
                                        sound_effect: sim_note.note.sound_effect.clone(),
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::GracePeriod {
                                release_time_ms, ..
                            } => {
                                // Grace period expired (> 100ms) -> Dropped Miss
                                if current_time_ms > *release_time_ms + HOLD_GRACE_PERIOD_MS {
                                    *state = HoldState::Dropped;
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Miss,
                                        offset_ms: HOLD_GRACE_PERIOD_MS + 1.0,
                                        sound_effect: None,
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                } else if current_time_ms >= end_time {
                                    // Reached completion within grace period
                                    *state = HoldState::Completed {
                                        final_judgment: Judgment::Marvelous,
                                    };
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Marvelous,
                                        offset_ms: 0.0,
                                        sound_effect: sim_note.note.sound_effect.clone(),
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::Completed { .. } | HoldState::Dropped => {}
                        }
                    }
                }
            }
        }

        self.recent_judgments = new_judgments.clone();
        new_judgments
    }

    /// Handles a discrete key press/release event.
    pub fn handle_input_event(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        let lane = event.lane as usize;
        if lane >= self.lane_count {
            return None;
        }

        match event.action {
            KeyAction::Press => {
                self.lane_pressed[lane] = true;
                self.handle_key_press(event.lane, event.timestamp_ms)
            }
            KeyAction::Release => {
                self.lane_pressed[lane] = false;
                self.handle_key_release(event.lane, event.timestamp_ms);
                None
            }
        }
    }

    fn handle_key_press(&mut self, lane: u32, time_ms: f64) -> Option<JudgmentResult> {
        // Find earliest unjudged or active note in this lane
        let mut target_idx: Option<usize> = None;

        for (idx, sim_note) in self.notes.iter().enumerate() {
            if sim_note.note.lane != lane || sim_note.judged {
                continue;
            }

            match &sim_note.hold_state {
                Some(HoldState::GracePeriod { release_time_ms, .. }) => {
                    // Check if re-pressed within grace period (<= 100ms)
                    if time_ms <= *release_time_ms + HOLD_GRACE_PERIOD_MS {
                        target_idx = Some(idx);
                        break;
                    }
                }
                Some(HoldState::Pending) | None => {
                    let offset = time_ms - sim_note.note.time_ms;
                    // Inside valid hit window [-135ms, +135ms]
                    if offset.abs() <= BAD_WINDOW_MS {
                        target_idx = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }

        let idx = target_idx?;
        let sim_note = &mut self.notes[idx];

        match sim_note.note.note_type {
            NoteType::Tap => {
                let offset = time_ms - sim_note.note.time_ms;
                let judgment = evaluate_hit(offset);
                sim_note.judged = true;

                let res = JudgmentResult {
                    note_id: sim_note.note.id,
                    lane: sim_note.note.lane,
                    judgment,
                    offset_ms: offset,
                    sound_effect: sim_note.note.sound_effect.clone(),
                };

                self.score_tracker.record_judgment(&res);

                if let Some(sfx) = &sim_note.note.sound_effect {
                    self.triggered_hitsounds.push(TriggeredHitsound {
                        time_ms,
                        sample_name: sfx.sample.clone(),
                        volume: sfx.volume,
                    });
                }

                Some(res)
            }
            NoteType::Hold { .. } => {
                if let Some(ref mut state) = sim_note.hold_state {
                    match state {
                        HoldState::Pending => {
                            let offset = time_ms - sim_note.note.time_ms;
                            let head_judgment = evaluate_hit(offset);

                            if head_judgment == Judgment::Bad {
                                *state = HoldState::Dropped;
                                sim_note.judged = true;
                                let res = JudgmentResult {
                                    note_id: sim_note.note.id,
                                    lane: sim_note.note.lane,
                                    judgment: Judgment::Bad,
                                    offset_ms: offset,
                                    sound_effect: None,
                                };
                                self.score_tracker.record_judgment(&res);
                                Some(res)
                            } else {
                                *state = HoldState::Holding { head_judgment };
                                if let Some(sfx) = &sim_note.note.sound_effect {
                                    self.triggered_hitsounds.push(TriggeredHitsound {
                                        time_ms,
                                        sample_name: sfx.sample.clone(),
                                        volume: sfx.volume,
                                    });
                                }
                                None
                            }
                        }
                        HoldState::GracePeriod { head_judgment, .. } => {
                            // Resume holding
                            *state = HoldState::Holding {
                                head_judgment: *head_judgment,
                            };
                            None
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
        }
    }

    fn handle_key_release(&mut self, lane: u32, time_ms: f64) {
        for sim_note in &mut self.notes {
            if sim_note.note.lane != lane || sim_note.judged {
                continue;
            }

            if let Some(HoldState::Holding { head_judgment }) = sim_note.hold_state {
                if let NoteType::Hold { duration_ms } = sim_note.note.note_type {
                    let end_time = sim_note.note.time_ms + duration_ms;
                    if time_ms < end_time {
                        // Released early -> enter grace period
                        sim_note.hold_state = Some(HoldState::GracePeriod {
                            head_judgment,
                            release_time_ms: time_ms,
                        });
                    }
                }
            }
        }
    }

    /// Returns whether all notes in the simulation have been judged.
    pub fn is_finished(&self) -> bool {
        self.notes.iter().all(|n| n.judged)
    }

    /// Pre-rolls state to target start time, marking past notes as completed.
    pub fn pre_roll_to(&mut self, start_time_ms: f64) {
        self.current_time_ms = start_time_ms;
        for sim_note in &mut self.notes {
            if sim_note.note.end_time_ms() < start_time_ms {
                sim_note.judged = true;
                if let Some(ref mut state) = sim_note.hold_state {
                    *state = HoldState::Completed {
                        final_judgment: Judgment::Marvelous,
                    };
                }
            }
        }
    }
}

impl GameState for VerticalLaneState {
    fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        self.update_sim(current_time_ms)
    }

    fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        self.handle_input_event(event)
    }

    fn generate_snapshot(&self, current_time_ms: f64, _speed_multiplier: f32) -> FrameSnapshot {
        let active_notes: Vec<NoteRenderSnapshot> = self
            .notes
            .iter()
            .filter(|n| !n.judged)
            .map(|n| {
                let duration_ms = match n.note.note_type {
                    NoteType::Tap => None,
                    NoteType::Hold { duration_ms } => Some(duration_ms),
                };
                let is_held = n.is_held();
                let hold_progress = n.hold_progress(current_time_ms);

                NoteRenderSnapshot {
                    id: n.note.id,
                    lane: n.note.lane,
                    target_time_ms: n.note.time_ms,
                    duration_ms,
                    is_held,
                    hold_progress,
                    visual_y: (1.0 - (n.note.time_ms - current_time_ms) / 1000.0).clamp(0.0, 1.0) as f32,
                }
            })
            .collect();

        FrameSnapshot {
            current_time_ms,
            score: self.score_tracker.current_score(),
            combo: self.score_tracker.current_combo(),
            max_combo: self.score_tracker.max_combo(),
            accuracy: self.score_tracker.accuracy_percentage(),
            active_notes,
            recent_judgments: self.recent_judgments.clone(),
            lane_pressed: self.lane_pressed.clone(),
        }
    }

    fn is_finished(&self) -> bool {
        self.notes.iter().all(|n| n.judged)
    }

    fn score_tracker(&self) -> &ScoreTracker {
        &self.score_tracker
    }
}
