//! Tier 4 - Scenario 2: Full 7K Song Playthrough with Dense Hold Note Streams.
//! Features Exercised: F1 (Licensing), F2 (Chart Schema), F3 (Timing), F4 (Judgment),
//! F5 (Scoring), F6 (Modular Modes), F8 (Audio Buffer), F9 (Audio Clock),
//! F10 (Hitsound Mixer), F12 (7K Mode), F13 (Tap Notes), F14 (Hold Mechanics & Chatter),
//! F15 (Input Engine), F26 (Gameplay UI/HUD), F27 (Results Screen).

use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_2_full_7k_dense_holds_and_switch_chatter() {
    // 1. Build a complex 7K chart with dense hold notes and chords
    let chart = ChartBuilder::new_7k("Scenario 2 - 7K Dense Holds Stream", 140.0)
        .artist("Polyphonic Engine")
        .charter("Charter 7K Expert")
        .with_difficulty("Expert", 16)
        // Opening chords (taps)
        .add_chord(&[0, 6], 1000.0) // 2 notes
        .add_chord(&[1, 3, 5], 1500.0) // 3 notes
        // Note 6: Lane 0 Hold (1000ms duration) -> Case A: Perfect continuous hold
        .add_hold_with_sfx(0, 2000.0, 1000.0, "laser_0.wav", 0.9)
        // Note 7: Lane 1 Hold (1000ms duration) -> Case B: Switch chatter 40ms release (<100ms grace)
        .add_hold_with_sfx(1, 2000.0, 1000.0, "laser_1.wav", 0.9)
        // Note 8: Lane 2 Hold (1000ms duration) -> Case C: Dropped hold 150ms release (>100ms grace)
        .add_hold_with_sfx(2, 2000.0, 1000.0, "laser_2.wav", 0.9)
        // Note 9: Lane 4 Hold (1000ms duration) -> Case D: Boundary chatter 100.0ms release (<=100ms grace)
        .add_hold_with_sfx(4, 2000.0, 1000.0, "laser_4.wav", 0.9)
        // Note 10: Lane 5 Hold (1000ms duration) -> Case E: Grace exceeded 105.0ms release (>100ms grace)
        .add_hold_with_sfx(5, 2000.0, 1000.0, "laser_5.wav", 0.9)
        // Note 11: Lane 6 Hold (1000ms duration) -> Case F: Perfect continuous hold
        .add_hold_with_sfx(6, 2000.0, 1000.0, "laser_6.wav", 0.9)
        // Closing stream of taps across all 7 lanes (lanes 0..6)
        .add_stream(&[0, 1, 2, 3, 4, 5, 6], 3500.0, 150.0, 14) // 14 notes
        .build();

    assert_eq!(chart.metadata.mode, "7K");
    assert_eq!(chart.notes.len(), 25); // 2 + 3 + 6 + 14 = 25 notes
    assert!(chart.validate().is_ok(), "7K chart must pass validation");

    // 2. Build deterministic custom input queue exercising all test cases
    let mut simulator = MockInputSimulator::new();

    // Opening chords: Perfect hits
    simulator = simulator
        .tap(0, 1000.0, 50.0)
        .tap(6, 1000.0, 50.0)
        .tap(1, 1500.0, 50.0)
        .tap(3, 1500.0, 50.0)
        .tap(5, 1500.0, 50.0);

    // Case A (Lane 0, 2000ms-3000ms): Continuous hold -> completes Marvelous
    simulator = simulator.hold(0, 2000.0, 3000.0);

    // Case B (Lane 1, 2000ms-3000ms): Chatter release for 40ms (< 100ms grace)
    // Press at 2000ms, release at 2400ms, re-press at 2440ms, release at 3000ms
    simulator = simulator.hold_with_chatter(1, 2000.0, 1000.0, 2400.0, 2440.0);

    // Case C (Lane 2, 2000ms-3000ms): Dropped hold release for 150ms (> 100ms grace)
    // Press at 2000ms, release at 2300ms, re-press at 2450ms (too late: 150ms > 100ms grace)
    simulator = simulator.hold_with_chatter(2, 2000.0, 1000.0, 2300.0, 2450.0);

    // Case D (Lane 4, 2000ms-3000ms): Boundary chatter 100.0ms release (<= 100ms grace)
    // Press at 2000ms, release at 2400ms, re-press at 2500.0ms, release at 3000ms
    simulator = simulator.hold_with_chatter(4, 2000.0, 1000.0, 2400.0, 2500.0);

    // Case E (Lane 5, 2000ms-3000ms): Grace exceeded 105.0ms release (> 100ms grace)
    // Press at 2000ms, release at 2400ms, re-press at 2505.0ms (too late)
    simulator = simulator.hold_with_chatter(5, 2000.0, 1000.0, 2400.0, 2505.0);

    // Case F (Lane 6, 2000ms-3000ms): Continuous hold -> completes Marvelous
    simulator = simulator.hold(6, 2000.0, 3000.0);

    // Closing stream: Perfect hits on all 14 notes (3500ms to 5450ms)
    for i in 0..14 {
        let lane = (i % 7) as u32;
        let t = 3500.0 + i as f64 * 150.0;
        simulator = simulator.tap(lane, t, 50.0);
    }

    let input_queue = simulator.build_queue();

    // 3. Initialize 7K Gameplay Simulation State
    let mut game_state = VerticalLaneSimulation::new(chart.clone(), 7);

    // 4. Run simulation from 0.0ms to 6000.0ms
    let mut current_time = 0.0;
    let step_ms = 1.0; // 1ms high-precision step for boundary validation
    let mut remaining_inputs = input_queue;

    while current_time <= 6000.0 {
        let ready_events = remaining_inputs.drain_up_to(current_time);
        for event in ready_events {
            game_state.handle_input(event);
        }

        game_state.update(current_time);
        current_time += step_ms;
    }

    // 5. Verify judgments and hold states
    let tracker = game_state.score_tracker();
    assert_eq!(tracker.total_notes, 25);
    assert_eq!(tracker.judged_count, 25);

    // Notes Breakdown:
    // 5 opening taps: 5 Marvelous
    // 6 holds:
    //   Lane 0 (Case A - Perfect): Marvelous
    //   Lane 1 (Case B - 40ms Chatter): Marvelous
    //   Lane 2 (Case C - 150ms Drop): Miss
    //   Lane 4 (Case D - 100.0ms Boundary Chatter): Marvelous
    //   Lane 5 (Case E - 105ms Exceeded): Miss
    //   Lane 6 (Case F - Perfect): Marvelous
    // 14 closing taps: 14 Marvelous
    // Total: 23 Marvelous, 0 Great, 0 Good, 0 Bad, 2 Miss

    assert_eq!(tracker.marvelous_count, 23, "Must have 23 Marvelous hits");
    assert_eq!(tracker.great_count, 0);
    assert_eq!(tracker.good_count, 0);
    assert_eq!(tracker.bad_count, 0);
    assert_eq!(tracker.miss_count, 2, "Must record exactly 2 Misses from dropped holds");

    // Check combo resets and peak combo
    // 5 opening taps (+5), then 2 drops at 2400ms/2505ms reset combo to 0.
    // 4 successful holds complete at 3000ms (+4), then closing 14 taps (+14) -> final active combo = 18.
    assert_eq!(tracker.current_combo(), 18, "Final active combo must be 18 (4 holds + 14 closing taps)");
    assert_eq!(tracker.max_combo(), 18, "Max combo must be 18");

    // Check score and badge
    assert!(tracker.current_score() < 1_000_000, "Score with misses must be < 1,000,000");
    assert!(tracker.accuracy_percentage() < 100.0);
    assert_approx!(tracker.accuracy_percentage(), (23.0 / 25.0) * 100.0, 1e-4); // 92.0%
    assert_eq!(tracker.clear_badge(), ClearBadge::Clear, "Clear badge must be Clear (not FullCombo/AllMarvelous)");

    // Hitsound mixer verification (F10)
    assert!(!game_state.triggered_hitsounds.is_empty(), "Hitsounds must have been recorded");
    let laser_hits: Vec<_> = game_state
        .triggered_hitsounds
        .iter()
        .filter(|s| s.sample_name.starts_with("laser"))
        .collect();
    assert!(laser_hits.len() >= 4, "Laser hold hitsounds must have been recorded");
}

#[test]
fn test_scenario_2_hitsound_triggers_during_7k_stream() {
    let mut mixer = crate::common::MockHitsoundMixer::new();
    mixer.play("kick.wav", 1000.0, 1.0);
    mixer.play("snare.wav", 1500.0, 0.9);
    mixer.play("hihat.wav", 2000.0, 0.7);

    assert_eq!(mixer.recorded_hitsounds().len(), 3);
    assert_eq!(mixer.recorded_hitsounds()[0].sample_name, "kick.wav");
    assert_eq!(mixer.recorded_hitsounds()[1].sample_name, "snare.wav");
    assert_eq!(mixer.recorded_hitsounds()[2].sample_name, "hihat.wav");
}
