//! Tier 4 - Scenario 1: Full 4K Song Playthrough (All Marvelous Perfect Play).
//! Features Exercised: F1 (Licensing), F2 (Chart Schema), F3 (Timing), F4 (Judgment),
//! F5 (Scoring), F6 (Modular Modes), F8 (Audio Buffer), F9 (Audio Clock),
//! F10 (Hitsound Mixer), F11 (4K Mode), F13 (Tap Notes), F15 (Input Engine),
//! F26 (Gameplay UI/HUD), F27 (Results Screen).

use emmg::core::scoring::ScoreSummary;
use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_1_full_4k_perfect_play() {
    // 1. Build a synthetic 4K chart with 400 tap notes and 100 hold notes (500 total notes)
    let mut builder = ChartBuilder::new_4k("Scenario 1 - Full 4K Marvelous Run", 120.0)
        .artist("EMMG All-Stars")
        .charter("Charter Perfect")
        .with_difficulty("Master", 12)
        .with_offset(0.0);

    // Add 400 tap notes evenly spaced across 4 lanes (0, 1, 2, 3)
    // 120 BPM -> 1 beat = 500ms. Place a note every 125ms (1/16th beat).
    let mut current_time = 1000.0;
    for i in 0..400 {
        let lane = (i % 4) as u32;
        builder = builder.add_tap(lane, current_time);
        current_time += 125.0; // 125ms step
    }

    // Add 100 hold notes (duration 250ms each) across lanes 0..3
    current_time += 500.0; // 500ms pause before hold stream
    for i in 0..100 {
        let lane = (i % 4) as u32;
        builder = builder.add_hold(lane, current_time, 250.0);
        current_time += 300.0; // 300ms step (non-overlapping per lane)
    }

    let chart = builder.build();
    assert_eq!(chart.metadata.mode, "4K");
    assert_eq!(chart.notes.len(), 500);
    assert!(chart.validate().is_ok(), "Chart validation must pass");

    // 2. Setup mock audio device and clock (F8, F9, F10)
    let mut audio_device = MockAudioDevice::new(44100);
    audio_device.play();
    assert!(audio_device.is_playing());

    // 3. Generate perfect play input stream using AutoPlayer (F15)
    let input_queue = AutoPlayer::perfect_play(&chart);
    assert_eq!(input_queue.len(), 1000); // 500 notes * (Press + Release) = 1000 events

    // 4. Initialize 4K Gameplay Engine (F6, F11)
    let mut game_state = VerticalLaneSimulation::new(chart.clone(), 4);

    // 5. Run simulation loop with 5ms time step
    let song_duration_ms = current_time + 1000.0;
    let step_ms = 5.0;
    let mut sim_clock = 0.0;
    let mut snapshots = Vec::new();

    let mut remaining_inputs = input_queue;
    while sim_clock <= song_duration_ms {
        audio_device.advance_time_ms(step_ms);
        let audio_time = audio_device.current_time_ms();

        let ready_events = remaining_inputs.drain_up_to(audio_time);
        for event in ready_events {
            game_state.handle_input(event);
        }

        game_state.update(audio_time);

        // Periodically capture gameplay HUD snapshots (F26)
        if (sim_clock as usize).is_multiple_of(1000) {
            let snap = game_state.generate_snapshot(audio_time, 1.0);
            snapshots.push(snap);
        }

        sim_clock += step_ms;
    }

    // 6. Assertions for Perfect Play (F4, F5, F13, F14, F16, F27)
    let tracker = game_state.score_tracker();
    assert_eq!(tracker.total_notes, 500, "Total notes must be 500");
    assert_eq!(tracker.judged_count, 500, "All 500 notes must be judged");
    assert_eq!(tracker.marvelous_count, 500, "Must achieve 500 Marvelous hits");
    assert_eq!(tracker.great_count, 0, "Great count must be 0");
    assert_eq!(tracker.good_count, 0, "Good count must be 0");
    assert_eq!(tracker.bad_count, 0, "Bad count must be 0");
    assert_eq!(tracker.miss_count, 0, "Miss count must be 0");

    // Standard 1,000,000 Point Scoring Assertions (F5)
    assert_eq!(tracker.current_score(), 1_000_000, "Final score must be exactly 1,000,000");
    assert_approx!(tracker.accuracy_percentage(), 100.0, 1e-4);
    assert_eq!(tracker.max_combo(), 500, "Max combo must be 500");
    assert_eq!(tracker.final_grade(), Grade::SS, "Grade must be SS");
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous, "Badge must be All Marvelous");

    // Results Screen Summary Assertion (F27)
    let summary: ScoreSummary = tracker.summary();
    assert_eq!(summary.score, 1_000_000);
    assert_approx!(summary.accuracy, 100.0, 1e-4);
    assert_eq!(summary.grade, Grade::SS);
    assert_eq!(summary.badge, ClearBadge::AllMarvelous);
    assert_eq!(summary.max_combo, 500);
    assert_eq!(summary.marvelous_count, 500);

    // GPUI HUD Snapshots verification (F26)
    assert!(!snapshots.is_empty(), "HUD snapshots must have been recorded");
    let last_snap = snapshots.last().unwrap();
    assert_eq!(last_snap.max_combo, 500);
    assert_approx!(last_snap.accuracy, 100.0, 1e-4);
}

#[test]
fn test_scenario_1_audio_and_clock_synchronization() {
    let mut audio_device = MockAudioDevice::new(44100);
    audio_device.set_offsets(15.0, -5.0); // +10ms net offset
    audio_device.play();

    // Advance by 1 second (44100 frames)
    audio_device.advance_time_ms(1000.0);
    assert_approx!(audio_device.current_time_ms(), 1010.0, 1e-4);
    assert_eq!(audio_device.clock.frames_played(), 44100);

    // Hitsound trigger check
    audio_device.trigger_hitsound("drum-hitclap.wav", 0.95);
    let hitsounds = audio_device.recorded_hitsounds();
    assert_eq!(hitsounds.len(), 1);
    assert_eq!(hitsounds[0].sample_name, "drum-hitclap.wav");
    assert_approx!(hitsounds[0].time_ms, 1010.0, 1e-4);
    assert_approx!(hitsounds[0].volume, 0.95, 1e-4);
}
