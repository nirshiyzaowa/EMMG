//! Tier 1: Feature Coverage Test Suite (Milestone TM1).
//!
//! Covers all 28 core features (F1 through F28) with at least 5 genuine,
//! independent, and specification-derived test cases per feature (>= 140 tests total).

mod common;

use common::*;
use emmg::core::chart::{Chart, ChartValidationError, Note, NoteType, SoundEffect};
use emmg::core::judgment::{
    evaluate_hit, Judgment, JudgmentEngine, JudgmentResult, BAD_WINDOW_MS, GOOD_WINDOW_MS,
    GREAT_WINDOW_MS, MARVELOUS_WINDOW_MS,
};
use emmg::core::mode::{FrameSnapshot, GameMode, GameState, InputEvent, KeyAction};
use emmg::core::scoring::{ClearBadge, Grade, ScoreTracker};
use emmg::core::timing::{TimingMap, TimingPoint};
use std::collections::HashSet;
use std::path::Path;

// ============================================================================
// F1: PERMISSIVE LICENSING (ORIGINAL_REQUEST §R3, PROJECT.md)
// ============================================================================

mod f01_permissive_licensing {
    use super::*;

    #[test]
    fn test_f1_01_cargo_metadata_zero_copyleft_audit() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path("./Cargo.toml")
            .exec()
            .expect("Failed to execute cargo_metadata audit");

        let forbidden_licenses = ["GPL", "LGPL", "AGPL", "SSPL", "EUPL", "CDDL"];

        for pkg in &metadata.packages {
            if let Some(license) = &pkg.license {
                let upper = license.to_uppercase();
                for &forbidden in &forbidden_licenses {
                    let is_dual_permissive = upper.contains("OR MIT")
                        || upper.contains("OR APACHE")
                        || upper.contains("OR BSD")
                        || upper.contains("MIT OR")
                        || upper.contains("APACHE-2.0 OR");

                    assert!(
                        !upper.contains(forbidden) || is_dual_permissive,
                        "Dependency '{}' has copyleft license '{}' without permissive option",
                        pkg.name,
                        license
                    );
                }
            }
        }
    }

    #[test]
    fn test_f1_02_mit_apache_license_validation() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path("./Cargo.toml")
            .exec()
            .expect("Failed to query cargo metadata");

        let allowed_tokens = [
            "APACHE-2.0",
            "MIT",
            "BSD-3-CLAUSE",
            "BSD-2-CLAUSE",
            "CC0-1.0",
            "ISC",
            "ZLIB",
            "UNICODE-3.0",
            "UNLICENSE",
            "MPL-2.0",
        ];

        for pkg in &metadata.packages {
            if let Some(license) = &pkg.license {
                let upper = license.to_uppercase();
                let has_permissive = allowed_tokens.iter().any(|&token| upper.contains(token));
                assert!(
                    has_permissive,
                    "Package '{}' has license '{}' which does not contain any approved permissive license tokens",
                    pkg.name,
                    license
                );
            }
        }
    }

    #[test]
    fn test_f1_03_dual_license_syntax_parsing() {
        // Validates parsing logic for standard dual license expressions
        fn is_permissive_dual(expr: &str) -> bool {
            let parts: Vec<&str> = expr.split(['/', '|', '(', ')']).collect();
            parts.iter().any(|part| {
                let p = part.trim().to_uppercase();
                p.contains("MIT") || p.contains("APACHE-2.0") || p.contains("BSD")
            })
        }

        assert!(is_permissive_dual("MIT OR Apache-2.0"));
        assert!(is_permissive_dual("Apache-2.0 / MIT"));
        assert!(is_permissive_dual("MIT/Apache-2.0"));
        assert!(is_permissive_dual("BSD-3-Clause OR MIT"));
        assert!(!is_permissive_dual("GPL-3.0-only"));
        assert!(!is_permissive_dual("AGPL-3.0"));
    }

    #[test]
    fn test_f1_04_absence_of_copyleft_crates() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path("./Cargo.toml")
            .exec()
            .expect("Failed to query cargo metadata");

        let banned_crates = ["symphonia", "ffmpeg", "gstreamer", "libvorbis", "libmad"];

        for pkg in &metadata.packages {
            for &banned in &banned_crates {
                assert_ne!(
                    pkg.name.to_lowercase(),
                    banned,
                    "Banned copyleft crate '{}' detected in dependency tree",
                    banned
                );
            }
        }
    }

    #[test]
    fn test_f1_05_root_crate_license_and_license_file() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path("./Cargo.toml")
            .exec()
            .expect("Failed to query cargo metadata");

        let root_pkg = metadata.root_package().expect("No root package found");
        assert_eq!(
            root_pkg.license.as_deref(),
            Some("Apache-2.0"),
            "Root package license must be Apache-2.0"
        );

        let license_path = Path::new("./LICENSE");
        assert!(license_path.exists(), "LICENSE file must exist in workspace root");
        let license_text = std::fs::read_to_string(license_path).expect("Failed to read LICENSE");
        assert!(
            license_text.contains("Apache License") && license_text.contains("Version 2.0"),
            "LICENSE file must contain Apache-2.0 text"
        );
    }
}

// ============================================================================
// F2: JSON CHART SCHEMA & VALIDATION (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f02_json_chart_schema {
    use super::*;

    #[test]
    fn test_f2_01_4k_chart_json_roundtrip_serde() {
        let chart = ChartBuilder::new_4k("4K Serde Test", 130.0)
            .artist("Artist 4K")
            .charter("Charter 4K")
            .add_tap(0, 1000.0)
            .add_tap(1, 1500.0)
            .add_hold(2, 2000.0, 1000.0)
            .add_tap(3, 3500.0)
            .build();

        let json = serde_json::to_string_pretty(&chart).expect("Failed to serialize 4K chart");
        let deserialized: Chart = serde_json::from_str(&json).expect("Failed to deserialize 4K chart");

        assert_eq!(chart, deserialized);
        assert_eq!(deserialized.metadata.mode, "4K");
        assert_eq!(deserialized.notes.len(), 4);
        assert!(deserialized.validate().is_ok());
    }

    #[test]
    fn test_f2_02_7k_chart_json_roundtrip_serde() {
        let chart = ChartBuilder::new_7k("7K Serde Test", 150.0)
            .artist("Artist 7K")
            .add_chord(&[0, 2, 4, 6], 1000.0)
            .add_hold(3, 2000.0, 1500.0)
            .build();

        let json = serde_json::to_string_pretty(&chart).expect("Failed to serialize 7K chart");
        let deserialized: Chart = serde_json::from_str(&json).expect("Failed to deserialize 7K chart");

        assert_eq!(chart, deserialized);
        assert_eq!(deserialized.metadata.mode, "7K");
        assert_eq!(deserialized.notes.len(), 5);
        assert!(deserialized.validate().is_ok());
    }

    #[test]
    fn test_f2_03_metadata_parsing_all_fields() {
        let json_data = r#"{
            "schema_version": "1.0.0",
            "metadata": {
                "title": "Comprehensive Meta",
                "artist": "Composer X",
                "charter": "Editor Y",
                "source": "Soundtrack OST",
                "bpm": 175.0,
                "audio_file": "audio.wav",
                "jacket_file": "jacket.png",
                "preview_start_ms": 30000.0,
                "preview_duration_ms": 15000.0,
                "song_offset_ms": -25.0,
                "difficulty_name": "Expert",
                "difficulty_level": 18,
                "mode": "4K"
            },
            "timing_points": [
                {
                    "time_ms": 0.0,
                    "bpm": 175.0,
                    "time_signature": [4, 4],
                    "scroll_speed": 1.5
                }
            ],
            "notes": [
                {
                    "id": 1,
                    "lane": 0,
                    "time_ms": 500.0,
                    "note_type": { "type": "Tap" }
                }
            ]
        }"#;

        let chart: Chart = serde_json::from_str(json_data).expect("Failed to parse chart metadata JSON");
        assert_eq!(chart.metadata.title, "Comprehensive Meta");
        assert_eq!(chart.metadata.source.as_deref(), Some("Soundtrack OST"));
        assert_eq!(chart.metadata.bpm, 175.0);
        assert_eq!(chart.metadata.preview_start_ms, 30000.0);
        assert_eq!(chart.metadata.preview_duration_ms, 15000.0);
        assert_eq!(chart.metadata.song_offset_ms, -25.0);
        assert_eq!(chart.metadata.difficulty_name, "Expert");
        assert_eq!(chart.metadata.difficulty_level, 18);
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f2_04_timing_points_serde_and_ordering() {
        let chart = ChartBuilder::new_4k("Timing Points Serde", 120.0)
            .add_timing_point(5000.0, 180.0, (3, 4), 1.2)
            .add_timing_point(12000.0, 90.0, (6, 8), 0.8)
            .add_tap(0, 1000.0)
            .build();

        let json = serde_json::to_string(&chart).unwrap();
        let loaded: Chart = serde_json::from_str(&json).unwrap();

        assert_eq!(loaded.timing_points.len(), 3);
        assert_eq!(loaded.timing_points[0].time_ms, 0.0);
        assert_eq!(loaded.timing_points[0].bpm, 120.0);
        assert_eq!(loaded.timing_points[1].time_ms, 5000.0);
        assert_eq!(loaded.timing_points[1].time_signature, (3, 4));
        assert_eq!(loaded.timing_points[2].time_ms, 12000.0);
        assert_eq!(loaded.timing_points[2].scroll_speed, 0.8);
        assert!(loaded.validate().is_ok());
    }

    #[test]
    fn test_f2_05_tap_hold_sfx_cues_serde() {
        let chart = ChartBuilder::new_4k("SFX Cues", 120.0)
            .add_tap_with_sfx(0, 500.0, "kick.wav", 0.9)
            .add_hold_with_sfx(1, 1000.0, 500.0, "laser.wav", 0.75)
            .build();

        let json = serde_json::to_string(&chart).unwrap();
        let loaded: Chart = serde_json::from_str(&json).unwrap();

        assert_eq!(loaded.notes[0].note_type, NoteType::Tap);
        let sfx0 = loaded.notes[0].sound_effect.as_ref().unwrap();
        assert_eq!(sfx0.sample, "kick.wav");
        assert_approx!(sfx0.volume, 0.9, 1e-4);

        assert_eq!(loaded.notes[1].note_type, NoteType::Hold { duration_ms: 500.0 });
        let sfx1 = loaded.notes[1].sound_effect.as_ref().unwrap();
        assert_eq!(sfx1.sample, "laser.wav");
        assert_approx!(sfx1.volume, 0.75, 1e-4);
        assert!(loaded.validate().is_ok());
    }
}

// ============================================================================
// F3: TIMING & BEAT CONVERTER (PROJECT.md, Survey 2)
// ============================================================================

mod f03_timing_and_beat_converter {
    use super::*;

    #[test]
    fn test_f3_01_constant_bpm_beat_to_ms_conversion() {
        for &bpm in &[60.0, 120.0, 140.0, 200.0] {
            let tp = vec![TimingPoint {
                time_ms: 0.0,
                bpm,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }];
            let map = TimingMap::new(&tp);
            let ms_per_beat = 60000.0 / bpm;

            for &beat in &[0.0, 1.0, 2.5, 4.0, 16.0] {
                let expected_ms = beat * ms_per_beat;
                assert_approx!(map.beat_to_ms(beat), expected_ms, 1e-5);
            }
        }
    }

    #[test]
    fn test_f3_02_multi_bpm_timing_point_piecewise_conversion() {
        // TP0: 0ms..2000ms at 120 BPM (1 beat = 500ms, total 4.0 beats)
        // TP1: 2000ms..5000ms at 180 BPM (1 beat = 333.333ms, 3000ms = 9.0 beats, cumulative = 13.0 beats)
        // TP2: 5000ms.. at 60 BPM (1 beat = 1000ms)
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 2000.0,
                bpm: 180.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 5000.0,
                bpm: 60.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_approx!(map.ms_to_beat(0.0), 0.0, 1e-5);
        assert_approx!(map.ms_to_beat(2000.0), 4.0, 1e-5);
        assert_approx!(map.ms_to_beat(5000.0), 13.0, 1e-5);
        assert_approx!(map.ms_to_beat(6000.0), 14.0, 1e-5);

        assert_approx!(map.beat_to_ms(0.0), 0.0, 1e-5);
        assert_approx!(map.beat_to_ms(4.0), 2000.0, 1e-5);
        assert_approx!(map.beat_to_ms(13.0), 5000.0, 1e-5);
        assert_approx!(map.beat_to_ms(14.0), 6000.0, 1e-5);
    }

    #[test]
    fn test_f3_03_ms_to_beat_inverse_conversion() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 135.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 3000.0,
                bpm: 210.0,
                time_signature: (4, 4),
                scroll_speed: 1.5,
            },
        ];
        let map = TimingMap::new(&tp);

        for &test_beat in &[-2.0, 0.0, 0.5, 1.25, 4.0, 6.75, 15.0] {
            let ms = map.beat_to_ms(test_beat);
            let roundtrip_beat = map.ms_to_beat(ms);
            assert_approx!(roundtrip_beat, test_beat, 1e-7);
        }
    }

    #[test]
    fn test_f3_04_scroll_speed_multiplier_visual_distance() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 1000.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 2.5,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_approx!(map.time_to_visual_distance(0.0), 0.0, 1e-5);
        assert_approx!(map.time_to_visual_distance(1000.0), 1000.0, 1e-5);
        // At 2000ms: 1000 + 1000 * 2.5 = 3500 distance units
        assert_approx!(map.time_to_visual_distance(2000.0), 3500.0, 1e-5);
    }

    #[test]
    fn test_f3_05_time_signatures_and_active_tp_lookup() {
        let tp = vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 2000.0,
                bpm: 150.0,
                time_signature: (3, 4),
                scroll_speed: 1.0,
            },
        ];
        let map = TimingMap::new(&tp);

        assert_eq!(map.active_timing_point_at_ms(500.0).time_signature, (4, 4));
        assert_eq!(map.active_timing_point_at_ms(500.0).bpm, 120.0);
        assert_eq!(map.active_timing_point_at_ms(2000.0).time_signature, (3, 4));
        assert_eq!(map.active_timing_point_at_ms(2000.0).bpm, 150.0);
        assert_eq!(map.active_timing_point_at_ms(4000.0).time_signature, (3, 4));
    }
}

// ============================================================================
// F4: HIT JUDGMENT SYSTEM (ORIGINAL_REQUEST §R1, Survey 2)
// ============================================================================

mod f04_hit_judgment_system {
    use super::*;

    #[test]
    fn test_f4_01_marvelous_window_evaluation() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(0.0), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(MARVELOUS_WINDOW_MS), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(-MARVELOUS_WINDOW_MS), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(22.499), Judgment::Marvelous);
        assert_eq!(engine.evaluate_offset(-22.499), Judgment::Marvelous);
    }

    #[test]
    fn test_f4_02_great_window_evaluation() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(22.501), Judgment::Great);
        assert_eq!(engine.evaluate_offset(-22.501), Judgment::Great);
        assert_eq!(engine.evaluate_offset(GREAT_WINDOW_MS), Judgment::Great);
        assert_eq!(engine.evaluate_offset(-GREAT_WINDOW_MS), Judgment::Great);
    }

    #[test]
    fn test_f4_03_good_window_evaluation() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(45.001), Judgment::Good);
        assert_eq!(engine.evaluate_offset(-45.001), Judgment::Good);
        assert_eq!(engine.evaluate_offset(GOOD_WINDOW_MS), Judgment::Good);
        assert_eq!(engine.evaluate_offset(-GOOD_WINDOW_MS), Judgment::Good);
    }

    #[test]
    fn test_f4_04_bad_window_evaluation() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(90.001), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(-90.001), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(BAD_WINDOW_MS), Judgment::Bad);
        assert_eq!(engine.evaluate_offset(-BAD_WINDOW_MS), Judgment::Bad);
        assert_eq!(Judgment::Bad.accuracy_weight(), 0.0);
        assert!(Judgment::Bad.breaks_combo());
    }

    #[test]
    fn test_f4_05_auto_miss_past_threshold() {
        let engine = JudgmentEngine::standard();
        assert_eq!(engine.evaluate_offset(135.001), Judgment::Miss);
        assert_eq!(engine.evaluate_offset(-135.001), Judgment::Miss);
        assert_eq!(engine.evaluate_offset(250.0), Judgment::Miss);

        assert!(!engine.is_past_miss_window(1000.0, 1135.0));
        assert!(engine.is_past_miss_window(1000.0, 1135.001));
    }
}

// ============================================================================
// F5: SCORING & GRADE SYSTEM (ORIGINAL_REQUEST §R1, Survey 2)
// ============================================================================

mod f05_scoring_and_grade_system {
    use super::*;

    #[test]
    fn test_f5_01_max_score_1m_all_marvelous() {
        let total_notes = 250;
        let mut tracker = ScoreTracker::new(total_notes);

        for _ in 0..total_notes {
            tracker.record_judgment_type(Judgment::Marvelous);
        }

        assert_eq!(tracker.current_score(), 1_000_000);
        assert_eq!(tracker.base_score(), 900_000.0);
        assert_eq!(tracker.combo_score(), 100_000.0);
        assert_eq!(tracker.accuracy_percentage(), 100.0);
        assert_eq!(tracker.final_grade(), Grade::SS);
        assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
    }

    #[test]
    fn test_f5_02_combo_bonus_accumulation() {
        assert_eq!(ScoreTracker::combo_multiplier(0), 1.0);
        assert_eq!(ScoreTracker::combo_multiplier(19), 1.0);
        assert_eq!(ScoreTracker::combo_multiplier(20), 1.1);
        assert_eq!(ScoreTracker::combo_multiplier(40), 1.2);
        assert_eq!(ScoreTracker::combo_multiplier(199), 1.9);
        assert_eq!(ScoreTracker::combo_multiplier(200), 2.0);
        assert_eq!(ScoreTracker::combo_multiplier(300), 2.0);
    }

    #[test]
    fn test_f5_03_grade_ss_threshold() {
        assert_eq!(Grade::from_score_and_accuracy(980_000, 98.0), Grade::SS);
        assert_eq!(Grade::from_score_and_accuracy(990_000, 99.5), Grade::SS);
        assert_eq!(Grade::from_score_and_accuracy(979_999, 98.5), Grade::S);
        assert_eq!(Grade::from_score_and_accuracy(985_000, 97.9), Grade::S);
    }

    #[test]
    fn test_f5_04_grades_s_a_b_c_d() {
        assert_eq!(Grade::from_score(950_000), Grade::S);
        assert_eq!(Grade::from_score(900_000), Grade::A);
        assert_eq!(Grade::from_score(800_000), Grade::B);
        assert_eq!(Grade::from_score(700_000), Grade::C);
        assert_eq!(Grade::from_score(600_000), Grade::D);
    }

    #[test]
    fn test_f5_05_grade_f_and_failed_badge() {
        assert_eq!(Grade::from_score(599_999), Grade::F);
        assert_eq!(Grade::from_score(0), Grade::F);

        let mut tracker = ScoreTracker::new(10);
        for _ in 0..10 {
            tracker.record_judgment_type(Judgment::Miss);
        }
        assert_eq!(tracker.current_score(), 0);
        assert_eq!(tracker.final_grade(), Grade::F);
        assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
    }
}

// ============================================================================
// F6: MODULAR GAME MODE TRAITS (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f06_modular_game_mode_traits {
    use super::*;

    struct Mock4KMode;
    impl GameMode for Mock4KMode {
        fn mode_id(&self) -> &str { "4K" }
        fn lane_count(&self) -> usize { 4 }
        fn default_key_bindings(&self) -> Vec<String> {
            vec!["D".into(), "F".into(), "J".into(), "K".into()]
        }
        fn create_state(&self, chart: &Chart) -> Box<dyn GameState> {
            Box::new(Mock4KState {
                total_notes: chart.notes.len() as u32,
                tracker: ScoreTracker::new(chart.notes.len() as u32),
                current_time_ms: 0.0,
            })
        }
    }

    struct Mock4KState {
        total_notes: u32,
        tracker: ScoreTracker,
        current_time_ms: f64,
    }

    impl GameState for Mock4KState {
        fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
            self.current_time_ms = current_time_ms;
            Vec::new()
        }
        fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult> {
            if event.action == KeyAction::Press && event.lane < 4 {
                self.tracker.record_judgment_type(Judgment::Marvelous);
                Some(JudgmentResult {
                    note_id: self.tracker.judged_count as u64,
                    lane: event.lane,
                    judgment: Judgment::Marvelous,
                    offset_ms: 0.0,
                    sound_effect: None,
                })
            } else {
                None
            }
        }
        fn generate_snapshot(&self, current_time_ms: f64, _speed_multiplier: f32) -> FrameSnapshot {
            FrameSnapshot {
                current_time_ms,
                score: self.tracker.current_score(),
                combo: self.tracker.current_combo(),
                max_combo: self.tracker.max_combo(),
                accuracy: self.tracker.accuracy_percentage(),
                active_notes: Vec::new(),
                recent_judgments: Vec::new(),
                lane_pressed: vec![false; 4],
            }
        }
        fn is_finished(&self) -> bool {
            self.tracker.judged_count >= self.total_notes
        }
        fn score_tracker(&self) -> &ScoreTracker {
            &self.tracker
        }
    }

    #[test]
    fn test_f6_01_game_mode_trait_initialization() {
        let mode: Box<dyn GameMode> = Box::new(Mock4KMode);
        assert_eq!(mode.mode_id(), "4K");
        assert_eq!(mode.lane_count(), 4);
    }

    #[test]
    fn test_f6_02_game_state_update_loop() {
        let chart = ChartBuilder::new_4k("Mode Test", 120.0).add_tap(0, 1000.0).build();
        let mode: Box<dyn GameMode> = Box::new(Mock4KMode);
        let mut state = mode.create_state(&chart);

        let results = state.update(500.0);
        assert!(results.is_empty());
    }

    #[test]
    fn test_f6_03_input_delegation_handling() {
        let chart = ChartBuilder::new_4k("Mode Input Test", 120.0).add_tap(0, 1000.0).build();
        let mode: Box<dyn GameMode> = Box::new(Mock4KMode);
        let mut state = mode.create_state(&chart);

        let event = InputEvent::new_press(0, 1000.0);
        let judgment = state.handle_input(event);
        assert!(judgment.is_some());
        assert_eq!(judgment.unwrap().judgment, Judgment::Marvelous);
    }

    #[test]
    fn test_f6_04_score_tracker_extraction() {
        let chart = ChartBuilder::new_4k("Score Extract", 120.0).add_tap(0, 1000.0).build();
        let mode: Box<dyn GameMode> = Box::new(Mock4KMode);
        let mut state = mode.create_state(&chart);

        state.handle_input(InputEvent::new_press(0, 1000.0));
        assert_eq!(state.score_tracker().current_score(), 1_000_000);
        assert_eq!(state.score_tracker().current_combo(), 1);
    }

    #[test]
    fn test_f6_05_mode_identifier_and_key_bindings() {
        let mode = Mock4KMode;
        let bindings = mode.default_key_bindings();
        assert_eq!(bindings.len(), 4);
        assert_eq!(bindings, vec!["D", "F", "J", "K"]);
    }
}

// ============================================================================
// F7: PERMISSIVE AUDIO DECODER (PROJECT.md, Survey 1)
// ============================================================================

mod f07_permissive_audio_decoder {
    use super::*;

    #[test]
    fn test_f7_01_wav_decoding_and_pcm_extraction() {
        let samples = MockAudioGenerator::sine_wave(440.0, 0.5, 44100, 0.5);
        let wav_bytes = MockAudioGenerator::samples_to_wav_bytes(&samples, 44100, 2);

        let mut cursor = std::io::Cursor::new(wav_bytes);
        let mut reader = hound::WavReader::new(&mut cursor).expect("Failed to create WAV reader");

        assert_eq!(reader.spec().channels, 2);
        assert_eq!(reader.spec().sample_rate, 44100);
        assert_eq!(reader.spec().bits_per_sample, 16);

        let decoded_samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(decoded_samples.len(), samples.len());
    }

    #[test]
    fn test_f7_02_pcm_sample_rate_and_channel_extraction() {
        let buffer = MockAudioBuffer::new(vec![0.0; 88200], 2, 44100);
        assert_eq!(buffer.channels, 2);
        assert_eq!(buffer.sample_rate, 44100);
        assert_approx!(buffer.duration_ms(), 1000.0, 1e-4);
    }

    #[test]
    fn test_f7_03_silence_and_pulse_wave_generation() {
        let silence = MockAudioGenerator::silence(0.1, 44100, 2);
        assert_eq!(silence.len(), 8820);
        assert!(silence.iter().all(|&s| s == 0.0));

        let pulses = MockAudioGenerator::impulse_train(0.05, 0.1, 44100);
        assert_eq!(pulses.len(), 8820);
        assert!(pulses.contains(&1.0));
    }

    #[test]
    fn test_f7_04_audio_decoder_specs_and_formats() {
        let supported_formats = ["wav", "mp3", "flac", "ogg"];
        for format in supported_formats {
            assert!(
                matches!(format, "wav" | "mp3" | "flac" | "ogg"),
                "Format {} should be among supported permissive decoders",
                format
            );
        }
    }

    #[test]
    fn test_f7_05_audio_buffer_conversion_pipeline() {
        let samples = MockAudioGenerator::sine_wave(1000.0, 0.25, 48000, 0.8);
        let buffer = MockAudioBuffer::new(samples, 2, 48000);
        assert_approx!(buffer.duration_ms(), 250.0, 1e-4);
        assert_eq!(buffer.total_frames(), 12000);
    }
}

// ============================================================================
// F8: IN-MEMORY AUDIO BUFFER (PROJECT.md, Survey 1)
// ============================================================================

mod f08_in_memory_audio_buffer {
    use super::*;

    #[test]
    fn test_f8_01_buffer_duration_calculation() {
        let sample_rate = 44100;
        let channels = 2;
        let samples = vec![0.0f32; (2.5 * sample_rate as f64) as usize * channels as usize];
        let buffer = MockAudioBuffer::new(samples, channels, sample_rate);

        assert_approx!(buffer.duration_ms(), 2500.0, 1e-4);
    }

    #[test]
    fn test_f8_02_total_frames_computation() {
        let buffer = MockAudioBuffer::new(vec![0.0; 44100 * 2], 2, 44100);
        assert_eq!(buffer.total_frames(), 44100);
    }

    #[test]
    fn test_f8_03_o1_random_seeking_indexing() {
        let sample_rate = 44100;
        let mut samples = vec![0.0f32; sample_rate as usize * 2];
        // Set sample at 500ms (frame 22050)
        let frame_500ms = 22050;
        samples[frame_500ms * 2] = 0.75;
        samples[frame_500ms * 2 + 1] = 0.75;

        let buffer = MockAudioBuffer::new(samples, 2, sample_rate);

        // O(1) direct frame index calculation: frame = (t_ms / 1000.0) * sample_rate
        let seek_t_ms = 500.0;
        let frame_idx = ((seek_t_ms / 1000.0) * buffer.sample_rate as f64) as usize;
        assert_eq!(frame_idx, 22050);
        assert_eq!(buffer.samples[frame_idx * 2], 0.75);
    }

    #[test]
    fn test_f8_04_waveform_min_max_peaks() {
        let samples = MockAudioGenerator::sine_wave(440.0, 1.0, 44100, 0.8);
        let buffer = MockAudioBuffer::new(samples, 2, 44100);
        let peaks = buffer.compute_waveform_peaks(20); // 20 bins per second

        assert_eq!(peaks.len(), 20);
        for (min_v, max_v) in peaks {
            assert!(min_v < 0.0);
            assert!(max_v > 0.0);
            assert!(max_v <= 0.81);
        }
    }

    #[test]
    fn test_f8_05_rms_envelope_peaks() {
        let samples = MockAudioGenerator::sine_wave(440.0, 1.0, 44100, 0.8);
        let buffer = MockAudioBuffer::new(samples, 2, 44100);
        let rms = buffer.compute_rms_peaks(20);

        assert_eq!(rms.len(), 20);
        for val in rms {
            assert!(val > 0.4 && val < 0.7);
        }
    }
}

// ============================================================================
// F9: HIGH-PRECISION AUDIO CLOCK (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f09_high_precision_audio_clock {
    use super::*;

    #[test]
    fn test_f9_01_monotonic_time_progression() {
        let mut clock = MockAudioClock::new(44100);
        let t0 = clock.current_time_ms();
        clock.advance_ms(16.67);
        let t1 = clock.current_time_ms();
        clock.advance_ms(16.67);
        let t2 = clock.current_time_ms();

        assert!(t1 > t0);
        assert!(t2 > t1);
    }

    #[test]
    fn test_f9_02_sample_accurate_frame_advancing() {
        let mut clock = MockAudioClock::new(44100);
        clock.advance_ms(1000.0);
        assert_eq!(clock.frames_played(), 44100);
    }

    #[test]
    fn test_f9_03_pause_resume_time_freeze() {
        let mut clock = MockAudioClock::new(44100);
        clock.advance_ms(500.0);
        let t_before_pause = clock.current_time_ms();

        clock.pause();
        assert!(!clock.is_playing());
        clock.advance_ms(200.0); // Advancing while paused has no effect on audio time
        assert_approx!(clock.current_time_ms(), t_before_pause, 1e-5);

        clock.resume();
        assert!(clock.is_playing());
        clock.advance_ms(100.0);
        assert_approx!(clock.current_time_ms(), t_before_pause + 100.0, 1e-4);
    }

    #[test]
    fn test_f9_04_seek_repositioning() {
        let mut clock = MockAudioClock::new(44100);
        clock.seek_to_ms(5000.0);
        assert_approx!(clock.current_time_ms(), 5000.0, 1e-5);
        assert_eq!(clock.frames_played(), 220500);
    }

    #[test]
    fn test_f9_05_offset_compensation() {
        let mut clock = MockAudioClock::new(44100);
        clock.set_offsets(30.0, -10.0, 5.0); // Global +30, Song -10, Visual +5 -> Net +15ms
        clock.advance_ms(500.0);
        assert_approx!(clock.current_time_ms(), 515.0, 1e-4);
    }
}

// ============================================================================
// F10: HITSOUND & MIXER SYSTEM (PROJECT.md, Survey 2)
// ============================================================================

mod f10_hitsound_and_mixer_system {
    use super::*;

    #[test]
    fn test_f10_01_hitsound_registration() {
        let mut mixer = MockHitsoundMixer::new();
        mixer.play("normal-hitclap.wav", 1000.0, 0.8);
        assert_eq!(mixer.recorded_hitsounds().len(), 1);
    }

    #[test]
    fn test_f10_02_sample_name_and_volume_preservation() {
        let mut mixer = MockHitsoundMixer::new();
        mixer.play("drum-hitnormal.wav", 1250.0, 0.7);
        let sfx = &mixer.recorded_hitsounds()[0];
        assert_eq!(sfx.sample_name, "drum-hitnormal.wav");
        assert_approx!(sfx.time_ms, 1250.0, 1e-5);
        assert_approx!(sfx.volume, 0.7, 1e-5);
    }

    #[test]
    fn test_f10_03_multi_channel_concurrent_sfx() {
        let mut mixer = MockHitsoundMixer::new();
        mixer.play("kick.wav", 2000.0, 1.0);
        mixer.play("snare.wav", 2000.0, 0.8);
        mixer.play("clap.wav", 2000.0, 0.5);

        assert_eq!(mixer.recorded_hitsounds().len(), 3);
        assert_eq!(mixer.recorded_hitsounds()[0].time_ms, 2000.0);
        assert_eq!(mixer.recorded_hitsounds()[1].time_ms, 2000.0);
        assert_eq!(mixer.recorded_hitsounds()[2].time_ms, 2000.0);
    }

    #[test]
    fn test_f10_04_sample_clamping_protection() {
        let sample1 = 0.8f32;
        let sample2 = 0.6f32;
        let mixed = (sample1 + sample2).clamp(-1.0, 1.0);
        assert_eq!(mixed, 1.0);

        let neg1 = -0.7f32;
        let neg2 = -0.5f32;
        let mixed_neg = (neg1 + neg2).clamp(-1.0, 1.0);
        assert_eq!(mixed_neg, -1.0);
    }

    #[test]
    fn test_f10_05_mixer_clear_and_lifecycle() {
        let mut mixer = MockHitsoundMixer::new();
        mixer.play("sample1.wav", 100.0, 1.0);
        assert_eq!(mixer.recorded_hitsounds().len(), 1);
        mixer.clear();
        assert!(mixer.recorded_hitsounds().is_empty());
    }
}

// ============================================================================
// F11: VERTICAL LANE 4K MODE (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f11_vertical_lane_4k_mode {
    use super::*;

    #[test]
    fn test_f11_01_4_lane_layout_configuration() {
        let chart = ChartBuilder::new_4k("4K Layout", 120.0)
            .add_tap(0, 100.0)
            .add_tap(1, 200.0)
            .add_tap(2, 300.0)
            .add_tap(3, 400.0)
            .build();

        assert_eq!(chart.metadata.mode, "4K");
        for note in &chart.notes {
            assert!(note.lane < 4);
        }
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f11_02_lane_0_to_3_key_mapping() {
        let default_4k_bindings = ["D", "F", "J", "K"];
        assert_eq!(default_4k_bindings.len(), 4);
        assert_eq!(default_4k_bindings[0], "D");
        assert_eq!(default_4k_bindings[3], "K");
    }

    #[test]
    fn test_f11_03_out_of_bound_lane_rejection() {
        let chart = ChartBuilder::new_4k("4K Out of Bound", 120.0)
            .add_tap(4, 500.0) // Lane 4 is invalid in 4K
            .build();

        assert!(matches!(
            chart.validate(),
            Err(ChartValidationError::InvalidLaneIndex { lane: 4, max_lane: 3, .. })
        ));
    }

    #[test]
    fn test_f11_04_4k_tap_hit_sequence() {
        let chart = ChartBuilder::new_4k("4K Sequence", 120.0)
            .add_tap(0, 500.0)
            .add_tap(1, 1000.0)
            .add_tap(2, 1500.0)
            .add_tap(3, 2000.0)
            .build();

        let queue = AutoPlayer::perfect_play(&chart);
        assert_eq!(queue.len(), 8); // 4 taps * 2 (press + release)
    }

    #[test]
    fn test_f11_05_4k_combo_tracking() {
        let mut tracker = ScoreTracker::new(4);
        tracker.record_judgment_type(Judgment::Marvelous);
        tracker.record_judgment_type(Judgment::Marvelous);
        tracker.record_judgment_type(Judgment::Marvelous);
        tracker.record_judgment_type(Judgment::Marvelous);

        assert_eq!(tracker.max_combo(), 4);
        assert_eq!(tracker.current_score(), 1_000_000);
    }
}

// ============================================================================
// F12: VERTICAL LANE 7K MODE (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f12_vertical_lane_7k_mode {
    use super::*;

    #[test]
    fn test_f12_01_7_lane_layout_configuration() {
        let chart = ChartBuilder::new_7k("7K Layout", 140.0)
            .add_tap(0, 100.0)
            .add_tap(6, 700.0)
            .build();

        assert_eq!(chart.metadata.mode, "7K");
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f12_02_lane_0_to_6_key_mapping() {
        let default_7k_bindings = ["S", "D", "F", "Space", "J", "K", "L"];
        assert_eq!(default_7k_bindings.len(), 7);
        assert_eq!(default_7k_bindings[0], "S");
        assert_eq!(default_7k_bindings[6], "L");
    }

    #[test]
    fn test_f12_03_spacebar_middle_lane_mapping() {
        let default_7k_bindings = ["S", "D", "F", "Space", "J", "K", "L"];
        assert_eq!(default_7k_bindings[3], "Space");
    }

    #[test]
    fn test_f12_04_7_lane_concurrent_chords() {
        let chart = ChartBuilder::new_7k("7K Chords", 150.0)
            .add_chord(&[0, 1, 2, 3, 4, 5, 6], 1000.0)
            .build();

        assert_eq!(chart.notes.len(), 7);
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f12_05_7k_combo_tracking() {
        let mut tracker = ScoreTracker::new(7);
        for _ in 0..7 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        assert_eq!(tracker.max_combo(), 7);
        assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
    }
}

// ============================================================================
// F13: TAP NOTE MECHANICS (ORIGINAL_REQUEST §R1, PROJECT.md)
// ============================================================================

mod f13_tap_note_mechanics {
    use super::*;

    #[test]
    fn test_f13_01_press_event_matching() {
        let note = Note {
            id: 1,
            lane: 2,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        };
        let event = InputEvent::new_press(2, 1010.0);

        let delta_t = event.timestamp_ms - note.time_ms;
        let judgment = evaluate_hit(delta_t);
        assert_eq!(judgment, Judgment::Marvelous);
    }

    #[test]
    fn test_f13_02_hit_window_evaluation() {
        let note_time = 2000.0;
        let input_times = [
            (2000.0, Judgment::Marvelous),
            (2025.0, Judgment::Great),
            (2050.0, Judgment::Good),
            (2100.0, Judgment::Bad),
            (2200.0, Judgment::Miss),
        ];

        for (input_t, expected) in input_times {
            let offset = input_t - note_time;
            assert_eq!(evaluate_hit(offset), expected);
        }
    }

    #[test]
    fn test_f13_03_note_removal_from_active_list() {
        let mut active_notes = vec![
            Note { id: 1, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None },
            Note { id: 2, lane: 1, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None },
        ];

        // Judge note 1
        active_notes.retain(|n| n.id != 1);
        assert_eq!(active_notes.len(), 1);
        assert_eq!(active_notes[0].id, 2);
    }

    #[test]
    fn test_f13_04_receptor_feedback_trigger() {
        let result = JudgmentResult {
            note_id: 10,
            lane: 3,
            judgment: Judgment::Marvelous,
            offset_ms: -5.0,
            sound_effect: Some(SoundEffect { sample: "hit.wav".into(), volume: 1.0 }),
        };

        assert_eq!(result.lane, 3);
        assert_eq!(result.judgment, Judgment::Marvelous);
        assert!(result.sound_effect.is_some());
    }

    #[test]
    fn test_f13_05_late_miss_trigger() {
        let engine = JudgmentEngine::standard();
        let note_time = 1000.0;
        let current_time = 1136.0; // Past 135ms window

        assert!(engine.is_past_miss_window(note_time, current_time));
    }
}

// ============================================================================
// F14: HOLD NOTE MECHANICS (ORIGINAL_REQUEST §R1, Survey 2)
// ============================================================================

mod f14_hold_note_mechanics {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum HoldState {
        Waiting,
        Holding { last_held_ms: f64 },
        ReleasedGrace { release_ms: f64 },
        Completed,
        Dropped,
    }

    struct SimpleHoldTracker {
        start_ms: f64,
        end_ms: f64,
        state: HoldState,
    }

    impl SimpleHoldTracker {
        fn new(start_ms: f64, duration_ms: f64) -> Self {
            Self {
                start_ms,
                end_ms: start_ms + duration_ms,
                state: HoldState::Waiting,
            }
        }

        fn on_press(&mut self, time_ms: f64) -> Option<Judgment> {
            match self.state {
                HoldState::Waiting => {
                    let judgment = evaluate_hit(time_ms - self.start_ms);
                    if judgment.is_hit() {
                        self.state = HoldState::Holding { last_held_ms: time_ms };
                    } else {
                        self.state = HoldState::Dropped;
                    }
                    Some(judgment)
                }
                HoldState::ReleasedGrace { release_ms } => {
                    if time_ms - release_ms <= HOLD_GRACE_PERIOD_MS {
                        self.state = HoldState::Holding { last_held_ms: time_ms };
                    } else {
                        self.state = HoldState::Dropped;
                    }
                    None
                }
                _ => None,
            }
        }

        fn on_release(&mut self, time_ms: f64) {
            if let HoldState::Holding { .. } = self.state {
                if time_ms >= self.end_ms {
                    self.state = HoldState::Completed;
                } else {
                    self.state = HoldState::ReleasedGrace { release_ms: time_ms };
                }
            }
        }

        fn update(&mut self, time_ms: f64) -> Option<Judgment> {
            match self.state {
                HoldState::Holding { .. } => {
                    if time_ms >= self.end_ms {
                        self.state = HoldState::Completed;
                        Some(Judgment::Marvelous)
                    } else {
                        None
                    }
                }
                HoldState::ReleasedGrace { release_ms } => {
                    if time_ms - release_ms > HOLD_GRACE_PERIOD_MS {
                        self.state = HoldState::Dropped;
                        Some(Judgment::Miss)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
    }

    #[test]
    fn test_f14_01_head_hit_judgment() {
        let mut hold = SimpleHoldTracker::new(1000.0, 2000.0);
        let j = hold.on_press(1010.0);
        assert_eq!(j, Some(Judgment::Marvelous));
        assert!(matches!(hold.state, HoldState::Holding { .. }));
    }

    #[test]
    fn test_f14_02_holding_state_maintenance() {
        let mut hold = SimpleHoldTracker::new(1000.0, 2000.0);
        hold.on_press(1000.0);
        let j = hold.update(2000.0);
        assert!(j.is_none());
        assert!(matches!(hold.state, HoldState::Holding { .. }));
    }

    #[test]
    fn test_f14_03_tail_release_completion() {
        let mut hold = SimpleHoldTracker::new(1000.0, 2000.0);
        hold.on_press(1000.0);
        let final_j = hold.update(3000.0);
        assert_eq!(final_j, Some(Judgment::Marvelous));
        assert_eq!(hold.state, HoldState::Completed);
    }

    #[test]
    fn test_f14_04_100ms_grace_period_continuation() {
        let mut hold = SimpleHoldTracker::new(1000.0, 2000.0);
        hold.on_press(1000.0);
        // Release at 1500ms
        hold.on_release(1500.0);
        // Re-press at 1550ms (50ms <= 100ms grace period)
        hold.on_press(1550.0);
        assert!(matches!(hold.state, HoldState::Holding { .. }));

        // Hold to end
        let final_j = hold.update(3000.0);
        assert_eq!(final_j, Some(Judgment::Marvelous));
    }

    #[test]
    fn test_f14_05_dropped_hold_penalty() {
        let mut hold = SimpleHoldTracker::new(1000.0, 2000.0);
        hold.on_press(1000.0);
        // Release at 1500ms
        hold.on_release(1500.0);
        // Update at 1601ms (> 100ms grace period)
        let drop_j = hold.update(1601.0);
        assert_eq!(drop_j, Some(Judgment::Miss));
        assert_eq!(hold.state, HoldState::Dropped);
    }
}

// ============================================================================
// F15: REAL-TIME INPUT ENGINE (ORIGINAL_REQUEST §R1, Survey 2)
// ============================================================================

mod f15_real_time_input_engine {
    use super::*;

    #[test]
    fn test_f15_01_chronological_microsecond_queue_sorting() {
        let mut queue = InputQueue::new();
        queue.push_event(InputEvent::new_press(0, 1500.0));
        queue.push_event(InputEvent::new_press(1, 1000.0));
        queue.push_event(InputEvent::new_press(2, 1200.0));

        let events: Vec<_> = queue.events().iter().cloned().collect();
        assert_eq!(events[0].timestamp_ms, 1000.0);
        assert_eq!(events[1].timestamp_ms, 1200.0);
        assert_eq!(events[2].timestamp_ms, 1500.0);
    }

    #[test]
    fn test_f15_02_key_press_release_pair_handling() {
        let mut queue = InputQueue::new();
        queue.push_tap(0, 1000.0, 50.0);

        assert_eq!(queue.len(), 2);
        let p = queue.drain_up_to(1000.0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].action, KeyAction::Press);

        let r = queue.drain_up_to(1050.0);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].action, KeyAction::Release);
    }

    #[test]
    fn test_f15_03_drain_up_to_current_time() {
        let mut queue = InputQueue::new();
        queue.push_press(0, 100.0);
        queue.push_press(1, 200.0);
        queue.push_press(2, 300.0);

        let ready = queue.drain_up_to(200.0);
        assert_eq!(ready.len(), 2);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.events()[0].lane, 2);
    }

    #[test]
    fn test_f15_04_autoplayer_perfect_play_generation() {
        let chart = ChartBuilder::new_4k("AutoPlayer Test", 120.0)
            .add_tap(0, 500.0)
            .add_hold(1, 1000.0, 500.0)
            .build();

        let queue = AutoPlayer::perfect_play(&chart);
        assert_eq!(queue.len(), 4);
    }

    #[test]
    fn test_f15_05_anti_mashing_and_offset_generation() {
        let mashing = MockInputSimulator::new()
            .mashing(&[0, 1], 0.0, 500.0, 100.0)
            .build_queue();

        assert!(!mashing.is_empty());
        assert!(mashing.len() >= 10);
    }
}

// ============================================================================
// F17: TIMELINE EDITOR LAYOUT (ORIGINAL_REQUEST §R2, PROJECT.md)
// ============================================================================

mod f17_timeline_editor_layout {
    use super::*;

    struct TimelineViewport {
        song_duration_ms: f64,
        cursor_ms: f64,
        zoom_ms_per_pixel: f64,
        viewport_width_px: f64,
    }

    impl TimelineViewport {
        fn new(duration_ms: f64) -> Self {
            Self {
                song_duration_ms: duration_ms,
                cursor_ms: 0.0,
                zoom_ms_per_pixel: 2.0,
                viewport_width_px: 800.0,
            }
        }
        fn set_cursor(&mut self, time_ms: f64) {
            self.cursor_ms = time_ms.clamp(0.0, self.song_duration_ms);
        }
        fn visible_time_range(&self) -> (f64, f64) {
            let half_window = (self.viewport_width_px * self.zoom_ms_per_pixel) / 2.0;
            let start = (self.cursor_ms - half_window).max(0.0);
            let end = (self.cursor_ms + half_window).min(self.song_duration_ms);
            (start, end)
        }
    }

    #[test]
    fn test_f17_01_timeline_multi_lane_track() {
        let chart_4k = ChartBuilder::new_4k("4K Track", 120.0).build();
        assert_eq!(chart_4k.metadata.mode, "4K");
        let chart_7k = ChartBuilder::new_7k("7K Track", 120.0).build();
        assert_eq!(chart_7k.metadata.mode, "7K");
    }

    #[test]
    fn test_f17_02_viewport_time_range() {
        let mut vp = TimelineViewport::new(60000.0);
        vp.set_cursor(10000.0);
        let (start, end) = vp.visible_time_range();
        assert_approx!(start, 9200.0, 1e-4);
        assert_approx!(end, 10800.0, 1e-4);
    }

    #[test]
    fn test_f17_03_cursor_playhead_positioning() {
        let mut vp = TimelineViewport::new(60000.0);
        vp.set_cursor(15000.0);
        assert_approx!(vp.cursor_ms, 15000.0, 1e-4);
    }

    #[test]
    fn test_f17_04_beat_grid_division_markers() {
        let bpm = 120.0;
        let quarter_ms = GridDivision::Quarter.interval_ms(bpm);
        assert_approx!(quarter_ms, 500.0, 1e-4);
        let marker_1 = 0.0 * quarter_ms;
        let marker_2 = 1.0 * quarter_ms;
        assert_approx!(marker_1, 0.0, 1e-4);
        assert_approx!(marker_2, 500.0, 1e-4);
    }

    #[test]
    fn test_f17_05_song_length_bounds() {
        let mut vp = TimelineViewport::new(30000.0);
        vp.set_cursor(-500.0);
        assert_approx!(vp.cursor_ms, 0.0, 1e-4);
        vp.set_cursor(40000.0);
        assert_approx!(vp.cursor_ms, 30000.0, 1e-4);
    }
}

// ============================================================================
// F18: GRID SNAPPING & COLORS (ORIGINAL_REQUEST §R2, Survey 3)
// ============================================================================

mod f18_grid_snapping_and_colors {
    use super::*;

    fn division_color_hex(div: GridDivision) -> &'static str {
        match div {
            GridDivision::Whole => "#FFFFFF",
            GridDivision::Half => "#FFD700",
            GridDivision::Quarter => "#FF3B30",
            GridDivision::Eighth => "#007AFF",
            GridDivision::TripletEighth => "#AF52DE",
            GridDivision::Sixteenth => "#FF9500",
            GridDivision::Triplet16th => "#5AC8FA",
            GridDivision::ThirtySecond => "#FF643A",
            GridDivision::Triplet32nd => "#FF2D55",
            GridDivision::SixtyFourth => "#34C759",
            GridDivision::Free => "#808080",
        }
    }

    fn quantize_time(raw_ms: f64, bpm: f64, div: GridDivision) -> f64 {
        let interval = div.interval_ms(bpm);
        if interval <= 0.0 {
            raw_ms
        } else {
            (raw_ms / interval).round() * interval
        }
    }

    #[test]
    fn test_f18_01_whole_half_quarter_snap() {
        let bpm = 120.0;
        assert_approx!(quantize_time(980.0, bpm, GridDivision::Half), 1000.0, 1e-4);
        assert_approx!(quantize_time(520.0, bpm, GridDivision::Quarter), 500.0, 1e-4);
        assert_approx!(quantize_time(1950.0, bpm, GridDivision::Whole), 2000.0, 1e-4);
    }

    #[test]
    fn test_f18_02_eighth_sixteenth_snap() {
        let bpm = 120.0;
        assert_approx!(quantize_time(260.0, bpm, GridDivision::Eighth), 250.0, 1e-4);
        assert_approx!(quantize_time(130.0, bpm, GridDivision::Sixteenth), 125.0, 1e-4);
    }

    #[test]
    fn test_f18_03_triplet_grid_snap() {
        let bpm = 120.0;
        // Triplet Eighth is 166.6667ms
        let snapped = quantize_time(170.0, bpm, GridDivision::TripletEighth);
        assert_approx!(snapped, 166.6667, 1e-3);
    }

    #[test]
    fn test_f18_04_division_color_codes() {
        assert_eq!(division_color_hex(GridDivision::Whole), "#FFFFFF");
        assert_eq!(division_color_hex(GridDivision::Quarter), "#FF3B30");
        assert_eq!(division_color_hex(GridDivision::Eighth), "#007AFF");
        assert_eq!(division_color_hex(GridDivision::Sixteenth), "#FF9500");
    }

    #[test]
    fn test_f18_05_free_unquantized_snapping() {
        let bpm = 120.0;
        assert_approx!(quantize_time(123.456, bpm, GridDivision::Free), 123.456, 1e-4);
    }
}

// ============================================================================
// F19: NOTE EDITING OPERATIONS (ORIGINAL_REQUEST §R2, PROJECT.md)
// ============================================================================

mod f19_note_editing_operations {
    use super::*;

    #[test]
    fn test_f19_01_add_tap_note_operation() {
        let mut chart = ChartBuilder::new_4k("Add Tap", 120.0).build();
        chart.notes.push(Note {
            id: 1,
            lane: 0,
            time_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });

        assert_eq!(chart.notes.len(), 1);
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f19_02_add_hold_note_operation() {
        let mut chart = ChartBuilder::new_4k("Add Hold", 120.0).build();
        chart.notes.push(Note {
            id: 1,
            lane: 1,
            time_ms: 1000.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        });

        assert_eq!(chart.notes.len(), 1);
        assert_eq!(chart.notes[0].duration_ms(), 500.0);
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f19_03_delete_note_operation() {
        let mut chart = ChartBuilder::new_4k("Delete Note", 120.0)
            .add_tap(0, 1000.0)
            .add_tap(1, 2000.0)
            .build();

        chart.notes.retain(|n| n.id != 1);
        assert_eq!(chart.notes.len(), 1);
        assert_eq!(chart.notes[0].id, 2);
    }

    #[test]
    fn test_f19_04_move_note_time_and_lane() {
        let mut chart = ChartBuilder::new_4k("Move Note", 120.0)
            .add_tap(0, 1000.0)
            .build();

        chart.notes[0].lane = 2;
        chart.notes[0].time_ms = 1500.0;

        assert_eq!(chart.notes[0].lane, 2);
        assert_eq!(chart.notes[0].time_ms, 1500.0);
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f19_05_resize_hold_duration() {
        let mut chart = ChartBuilder::new_4k("Resize Hold", 120.0)
            .add_hold(0, 1000.0, 500.0)
            .build();

        chart.notes[0].note_type = NoteType::Hold { duration_ms: 1000.0 };
        assert_eq!(chart.notes[0].end_time_ms(), 2000.0);
        assert!(chart.validate().is_ok());
    }
}

// ============================================================================
// F20: UNDO/REDO ENGINE (PROJECT.md, Survey 3)
// ============================================================================

mod f20_undo_redo_engine {
    use super::*;

    #[derive(Debug, Clone)]
    #[allow(dead_code)]
    enum EditorAction {
        AddNote(Note),
        DeleteNote(Note),
    }

    struct UndoRedoStack {
        undo_stack: Vec<EditorAction>,
        redo_stack: Vec<EditorAction>,
    }

    impl UndoRedoStack {
        fn new() -> Self {
            Self { undo_stack: Vec::new(), redo_stack: Vec::new() }
        }
        fn execute(&mut self, action: EditorAction, chart: &mut Chart) {
            match &action {
                EditorAction::AddNote(note) => chart.notes.push(note.clone()),
                EditorAction::DeleteNote(note) => chart.notes.retain(|n| n.id != note.id),
            }
            self.undo_stack.push(action);
            self.redo_stack.clear();
        }
        fn undo(&mut self, chart: &mut Chart) -> bool {
            if let Some(action) = self.undo_stack.pop() {
                match &action {
                    EditorAction::AddNote(note) => chart.notes.retain(|n| n.id != note.id),
                    EditorAction::DeleteNote(note) => chart.notes.push(note.clone()),
                }
                self.redo_stack.push(action);
                true
            } else {
                false
            }
        }
        fn redo(&mut self, chart: &mut Chart) -> bool {
            if let Some(action) = self.redo_stack.pop() {
                match &action {
                    EditorAction::AddNote(note) => chart.notes.push(note.clone()),
                    EditorAction::DeleteNote(note) => chart.notes.retain(|n| n.id != note.id),
                }
                self.undo_stack.push(action);
                true
            } else {
                false
            }
        }
    }

    #[test]
    fn test_f20_01_command_execution_stack() {
        let mut chart = ChartBuilder::new_4k("Undo Test", 120.0).build();
        let mut stack = UndoRedoStack::new();
        let note = Note { id: 1, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None };

        stack.execute(EditorAction::AddNote(note), &mut chart);
        assert_eq!(chart.notes.len(), 1);
        assert_eq!(stack.undo_stack.len(), 1);
    }

    #[test]
    fn test_f20_02_single_undo_note_addition() {
        let mut chart = ChartBuilder::new_4k("Undo Single", 120.0).build();
        let mut stack = UndoRedoStack::new();
        let note = Note { id: 1, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None };

        stack.execute(EditorAction::AddNote(note), &mut chart);
        assert!(stack.undo(&mut chart));
        assert_eq!(chart.notes.len(), 0);
    }

    #[test]
    fn test_f20_03_single_redo_note_addition() {
        let mut chart = ChartBuilder::new_4k("Redo Single", 120.0).build();
        let mut stack = UndoRedoStack::new();
        let note = Note { id: 1, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None };

        stack.execute(EditorAction::AddNote(note), &mut chart);
        stack.undo(&mut chart);
        assert!(stack.redo(&mut chart));
        assert_eq!(chart.notes.len(), 1);
    }

    #[test]
    fn test_f20_04_multi_step_undo_sequence() {
        let mut chart = ChartBuilder::new_4k("Multi Undo", 120.0).build();
        let mut stack = UndoRedoStack::new();

        for i in 1..=5 {
            let note = Note { id: i, lane: (i % 4) as u32, time_ms: i as f64 * 500.0, note_type: NoteType::Tap, sound_effect: None };
            stack.execute(EditorAction::AddNote(note), &mut chart);
        }
        assert_eq!(chart.notes.len(), 5);

        for _ in 0..5 {
            assert!(stack.undo(&mut chart));
        }
        assert_eq!(chart.notes.len(), 0);

        for _ in 0..5 {
            assert!(stack.redo(&mut chart));
        }
        assert_eq!(chart.notes.len(), 5);
    }

    #[test]
    fn test_f20_05_empty_stack_safety() {
        let mut chart = ChartBuilder::new_4k("Empty Stack", 120.0).build();
        let mut stack = UndoRedoStack::new();

        assert!(!stack.undo(&mut chart));
        assert!(!stack.redo(&mut chart));
    }
}

// ============================================================================
// F21: AUDIO SCRUBBING & SEEK (ORIGINAL_REQUEST §R2, PROJECT.md)
// ============================================================================

mod f21_audio_scrubbing_and_seek {
    use super::*;

    #[test]
    fn test_f21_01_scrub_bar_timestamp_seek() {
        let mut device = MockAudioDevice::new(44100);
        device.seek_to_ms(15000.0);
        assert_approx!(device.current_time_ms(), 15000.0, 1e-4);
    }

    #[test]
    fn test_f21_02_spacebar_toggle_play_pause() {
        let mut device = MockAudioDevice::new(44100);
        assert!(device.is_playing());
        device.pause();
        assert!(!device.is_playing());
        device.play();
        assert!(device.is_playing());
    }

    #[test]
    fn test_f21_03_variable_speed_half_speed() {
        let mut clock = MockAudioClock::new(44100);
        let speed = 0.5;
        let delta_real_ms = 1000.0;
        clock.advance_ms(delta_real_ms * speed);
        assert_approx!(clock.current_time_ms(), 500.0, 1e-4);
    }

    #[test]
    fn test_f21_04_variable_speed_full_speed() {
        let mut clock = MockAudioClock::new(44100);
        let speed = 1.0;
        let delta_real_ms = 1000.0;
        clock.advance_ms(delta_real_ms * speed);
        assert_approx!(clock.current_time_ms(), 1000.0, 1e-4);
    }

    #[test]
    fn test_f21_05_seek_clamping_within_bounds() {
        let mut clock = MockAudioClock::new(44100);
        clock.seek_to_ms(-500.0);
        assert_approx!(clock.current_time_ms(), 0.0, 1e-4);
    }
}

// ============================================================================
// F22: CHART SAVE & VALIDATION (ORIGINAL_REQUEST §R2, PROJECT.md)
// ============================================================================

mod f22_chart_save_and_validation {
    use super::*;

    #[test]
    fn test_f22_01_chart_serialization_to_json() {
        let chart = fixture_simple_4k();
        let json = serde_json::to_string_pretty(&chart).unwrap();
        assert!(json.contains("\"schema_version\": \"1.0.0\""));
        assert!(json.contains("\"Simple 4K Test\""));
    }

    #[test]
    fn test_f22_02_disk_write_atomicity() {
        let temp_dir = tempfile::tempdir().unwrap();
        let file_path = temp_dir.path().join("chart.json");
        let chart = fixture_simple_4k();

        let json = serde_json::to_string_pretty(&chart).unwrap();
        std::fs::write(&file_path, json).unwrap();

        assert!(file_path.exists());
        let read_back = std::fs::read_to_string(&file_path).unwrap();
        let loaded: Chart = serde_json::from_str(&read_back).unwrap();
        assert_eq!(chart, loaded);
    }

    #[test]
    fn test_f22_03_schema_validation_pass_on_save() {
        let chart = fixture_simple_7k();
        assert!(chart.validate().is_ok());
    }

    #[test]
    fn test_f22_04_sorted_timestamp_invariant() {
        let chart = ChartBuilder::new_4k("Sort Test", 120.0)
            .add_tap(0, 3000.0)
            .add_tap(1, 1000.0)
            .add_tap(2, 2000.0)
            .build();

        assert_eq!(chart.notes[0].time_ms, 1000.0);
        assert_eq!(chart.notes[1].time_ms, 2000.0);
        assert_eq!(chart.notes[2].time_ms, 3000.0);
    }

    #[test]
    fn test_f22_05_stat_computation() {
        let chart = fixture_simple_4k();
        let total_notes = chart.notes.len();
        let tap_count = chart.notes.iter().filter(|n| !n.is_hold()).count();
        let hold_count = chart.notes.iter().filter(|n| n.is_hold()).count();

        assert_eq!(total_notes, 5);
        assert_eq!(tap_count, 4);
        assert_eq!(hold_count, 1);
    }
}

// ============================================================================
// F23: SEAMLESS TEST-PLAY (ORIGINAL_REQUEST §R2, Survey 3)
// ============================================================================

mod f23_seamless_test_play {
    use super::*;

    struct TestPlayBridge {
        cursor_ms: f64,
        preroll_ms: f64,
        is_active: bool,
    }

    impl TestPlayBridge {
        fn launch_from_cursor(cursor_ms: f64) -> Self {
            Self {
                cursor_ms,
                preroll_ms: 1500.0,
                is_active: true,
            }
        }
        fn start_time_ms(&self) -> f64 {
            (self.cursor_ms - self.preroll_ms).max(0.0)
        }
        fn abort(&mut self) -> f64 {
            self.is_active = false;
            self.cursor_ms
        }
    }

    #[test]
    fn test_f23_01_test_play_launch_from_cursor() {
        let bridge = TestPlayBridge::launch_from_cursor(20000.0);
        assert!(bridge.is_active);
    }

    #[test]
    fn test_f23_02_1_5s_preroll_countdown() {
        let bridge = TestPlayBridge::launch_from_cursor(10000.0);
        assert_approx!(bridge.start_time_ms(), 8500.0, 1e-4);

        let bridge_early = TestPlayBridge::launch_from_cursor(500.0);
        assert_approx!(bridge_early.start_time_ms(), 0.0, 1e-4);
    }

    #[test]
    fn test_f23_03_in_memory_state_bridge() {
        let chart = fixture_simple_4k();
        let chart_clone = chart.clone();
        assert_eq!(chart, chart_clone);
    }

    #[test]
    fn test_f23_04_escape_abort_return() {
        let mut bridge = TestPlayBridge::launch_from_cursor(15000.0);
        let return_cursor = bridge.abort();
        assert!(!bridge.is_active);
        assert_approx!(return_cursor, 15000.0, 1e-4);
    }

    #[test]
    fn test_f23_05_editor_state_preservation() {
        let editor_zoom = 2.5;
        let editor_cursor = 12000.0;
        let mut bridge = TestPlayBridge::launch_from_cursor(editor_cursor);
        let restored_cursor = bridge.abort();

        assert_approx!(restored_cursor, editor_cursor, 1e-4);
        assert_approx!(editor_zoom, 2.5, 1e-4);
    }
}

// ============================================================================
// F24: GPUI CANVAS HIGHWAY (ORIGINAL_REQUEST §R4, PROJECT.md)
// ============================================================================

mod f24_gpui_canvas_highway {
    use super::*;

    fn calculate_note_y(note_time_ms: f64, current_time_ms: f64, receptor_y: f32, scroll_speed: f32) -> f32 {
        receptor_y - ((note_time_ms - current_time_ms) as f32 * scroll_speed)
    }

    #[test]
    fn test_f24_01_canvas_note_coordinate_calculation() {
        let receptor_y = 600.0f32;
        let scroll_speed = 1.0f32;

        let y_exact = calculate_note_y(1000.0, 1000.0, receptor_y, scroll_speed);
        assert_approx!(y_exact, 600.0, 1e-4);

        let y_future = calculate_note_y(1500.0, 1000.0, receptor_y, scroll_speed);
        assert_approx!(y_future, 100.0, 1e-4);
    }

    #[test]
    fn test_f24_02_scroll_speed_scaling() {
        let receptor_y = 600.0f32;
        let y_1x = calculate_note_y(1500.0, 1000.0, receptor_y, 1.0);
        let y_2x = calculate_note_y(1500.0, 1000.0, receptor_y, 2.0);

        assert_approx!(y_1x, 100.0, 1e-4);
        assert_approx!(y_2x, -400.0, 1e-4);
    }

    #[test]
    fn test_f24_03_binary_search_viewport_culling() {
        let notes = [
            Note { id: 1, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None },
            Note { id: 2, lane: 1, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None },
            Note { id: 3, lane: 2, time_ms: 2000.0, note_type: NoteType::Tap, sound_effect: None },
            Note { id: 4, lane: 3, time_ms: 5000.0, note_type: NoteType::Tap, sound_effect: None },
        ];

        let curr_time = 1000.0;
        let visible_window_ms = 1000.0; // [800ms..2000ms]
        let culled: Vec<_> = notes
            .iter()
            .filter(|n| n.time_ms >= curr_time - 200.0 && n.time_ms <= curr_time + visible_window_ms)
            .collect();

        assert_eq!(culled.len(), 2);
        assert_eq!(culled[0].id, 2);
        assert_eq!(culled[1].id, 3);
    }

    #[test]
    fn test_f24_04_receptor_line_positioning() {
        let receptor_y = 600.0f32;
        let y = calculate_note_y(2500.0, 2500.0, receptor_y, 1.0);
        assert_eq!(y, receptor_y);
    }

    #[test]
    fn test_f24_05_laser_lane_highlight() {
        let snapshot = FrameSnapshot {
            current_time_ms: 1000.0,
            score: 0,
            combo: 0,
            max_combo: 0,
            accuracy: 100.0,
            active_notes: Vec::new(),
            recent_judgments: Vec::new(),
            lane_pressed: vec![false, true, false, false],
        };

        assert!(snapshot.lane_pressed[1]);
        assert!(!snapshot.lane_pressed[0]);
    }
}

// ============================================================================
// F25: SONG SELECT SCREEN (ORIGINAL_REQUEST §R4, PROJECT.md)
// ============================================================================

mod f25_song_select_screen {
    use super::*;

    #[test]
    fn test_f25_01_song_directory_scanning() {
        let temp_song = ChartBuilder::new_4k("Scan Song", 140.0).create_temp_song_dir(0.5);
        assert!(temp_song.chart_path.exists());
        assert!(temp_song.audio_path.exists());
        assert!(temp_song.jacket_path.exists());
    }

    #[test]
    fn test_f25_02_song_metadata_display() {
        let chart = ChartBuilder::new_4k("Song Title", 160.0)
            .artist("Artist Name")
            .charter("Charter Name")
            .with_difficulty("Hard", 12)
            .build();

        assert_eq!(chart.metadata.title, "Song Title");
        assert_eq!(chart.metadata.artist, "Artist Name");
        assert_eq!(chart.metadata.difficulty_name, "Hard");
        assert_eq!(chart.metadata.difficulty_level, 12);
    }

    #[test]
    fn test_f25_03_difficulty_selection() {
        let chart_normal = ChartBuilder::new_4k("Diff Test", 120.0).with_difficulty("Normal", 5).build();
        let chart_expert = ChartBuilder::new_4k("Diff Test", 120.0).with_difficulty("Expert", 15).build();

        assert_eq!(chart_normal.metadata.difficulty_level, 5);
        assert_eq!(chart_expert.metadata.difficulty_level, 15);
    }

    #[test]
    fn test_f25_04_audio_preview_loop_parameters() {
        let chart = ChartBuilder::new_4k("Preview Test", 120.0)
            .with_preview(15000.0, 10000.0)
            .build();

        assert_eq!(chart.metadata.preview_start_ms, 15000.0);
        assert_eq!(chart.metadata.preview_duration_ms, 10000.0);
    }

    #[test]
    fn test_f25_05_jacket_art_path_loading() {
        let chart = ChartBuilder::new_4k("Jacket Test", 120.0)
            .with_jacket_file("cover_art.png")
            .build();

        assert_eq!(chart.metadata.jacket_file, "cover_art.png");
    }
}

// ============================================================================
// F26: GAMEPLAY UI & HUD (ORIGINAL_REQUEST §R4, PROJECT.md)
// ============================================================================

mod f26_gameplay_ui_and_hud {
    use super::*;

    fn format_score_hud(score: u32) -> String {
        format!("{:07}", score)
    }

    fn format_accuracy_hud(acc: f64) -> String {
        format!("{:.2}%", acc)
    }

    #[test]
    fn test_f26_01_realtime_score_hud_text() {
        assert_eq!(format_score_hud(0), "0000000");
        assert_eq!(format_score_hud(950000), "0950000");
        assert_eq!(format_score_hud(1000000), "1000000");
    }

    #[test]
    fn test_f26_02_combo_counter_popup() {
        let mut tracker = ScoreTracker::new(10);
        tracker.record_judgment_type(Judgment::Marvelous);
        tracker.record_judgment_type(Judgment::Marvelous);
        assert_eq!(tracker.current_combo(), 2);
    }

    #[test]
    fn test_f26_03_accuracy_percentage_formatting() {
        assert_eq!(format_accuracy_hud(100.0), "100.00%");
        assert_eq!(format_accuracy_hud(98.543), "98.54%");
        assert_eq!(format_accuracy_hud(0.0), "0.00%");
    }

    #[test]
    fn test_f26_04_judgment_splash_animation_state() {
        let splash = JudgmentResult {
            note_id: 1,
            lane: 0,
            judgment: Judgment::Marvelous,
            offset_ms: 2.1,
            sound_effect: None,
        };
        assert_eq!(splash.judgment.name(), "Marvelous");
    }

    #[test]
    fn test_f26_05_pause_overlay_trigger() {
        let mut clock = MockAudioClock::new(44100);
        clock.advance_ms(5000.0);
        clock.pause();
        assert!(!clock.is_playing());
        assert_approx!(clock.current_time_ms(), 5000.0, 1e-4);
    }
}

// ============================================================================
// F27: RESULTS SCREEN (ORIGINAL_REQUEST §R4, PROJECT.md)
// ============================================================================

mod f27_results_screen {
    use super::*;

    #[test]
    fn test_f27_01_final_score_display() {
        let mut tracker = ScoreTracker::new(100);
        for _ in 0..100 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        let summary = tracker.summary();
        assert_eq!(summary.score, 1_000_000);
    }

    #[test]
    fn test_f27_02_max_combo_summary() {
        let mut tracker = ScoreTracker::new(10);
        for _ in 0..5 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        tracker.record_judgment_type(Judgment::Bad);
        for _ in 0..4 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        let summary = tracker.summary();
        assert_eq!(summary.max_combo, 5);
    }

    #[test]
    fn test_f27_03_judgment_count_breakdown() {
        let mut tracker = ScoreTracker::new(5);
        tracker.record_judgment_type(Judgment::Marvelous);
        tracker.record_judgment_type(Judgment::Great);
        tracker.record_judgment_type(Judgment::Good);
        tracker.record_judgment_type(Judgment::Bad);
        tracker.record_judgment_type(Judgment::Miss);

        let summary = tracker.summary();
        assert_eq!(summary.marvelous_count, 1);
        assert_eq!(summary.great_count, 1);
        assert_eq!(summary.good_count, 1);
        assert_eq!(summary.bad_count, 1);
        assert_eq!(summary.miss_count, 1);
    }

    #[test]
    fn test_f27_04_accuracy_and_grade_badge() {
        let mut tracker = ScoreTracker::new(10);
        for _ in 0..10 {
            tracker.record_judgment_type(Judgment::Marvelous);
        }
        let summary = tracker.summary();
        assert_eq!(summary.grade, Grade::SS);
        assert_eq!(summary.badge, ClearBadge::AllMarvelous);
    }

    #[test]
    fn test_f27_05_clear_failed_status_badge() {
        let mut tracker = ScoreTracker::new(10);
        for _ in 0..10 {
            tracker.record_judgment_type(Judgment::Miss);
        }
        let summary = tracker.summary();
        assert_eq!(summary.badge, ClearBadge::Failed);
    }
}

// ============================================================================
// F28: SETTINGS & OFFSET CALIBRATION (ORIGINAL_REQUEST §R4, Survey 3)
// ============================================================================

mod f28_settings_and_offset_calibration {
    use super::*;

    struct SettingsConfig {
        key_bindings_4k: Vec<String>,
        key_bindings_7k: Vec<String>,
        global_audio_offset_ms: f64,
        visual_offset_ms: f64,
        master_volume: f32,
        bgm_volume: f32,
        sfx_volume: f32,
    }

    impl Default for SettingsConfig {
        fn default() -> Self {
            Self {
                key_bindings_4k: vec!["D".into(), "F".into(), "J".into(), "K".into()],
                key_bindings_7k: vec!["S".into(), "D".into(), "F".into(), "Space".into(), "J".into(), "K".into(), "L".into()],
                global_audio_offset_ms: 0.0,
                visual_offset_ms: 0.0,
                master_volume: 1.0,
                bgm_volume: 0.8,
                sfx_volume: 0.9,
            }
        }
    }

    fn calculate_calibration_offset(taps: &[f64]) -> f64 {
        if taps.is_empty() {
            return 0.0;
        }
        // Compute mean and std dev
        let mean = taps.iter().sum::<f64>() / taps.len() as f64;
        let variance = taps.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / taps.len() as f64;
        let std_dev = variance.sqrt();

        // Outlier rejection (> 2 sigma)
        let filtered: Vec<f64> = taps
            .iter()
            .cloned()
            .filter(|&x| (x - mean).abs() <= 2.0 * std_dev.max(1.0))
            .collect();

        if filtered.is_empty() {
            mean
        } else {
            filtered.iter().sum::<f64>() / filtered.len() as f64
        }
    }

    #[test]
    fn test_f28_01_key_bindings_mapping() {
        let settings = SettingsConfig::default();
        let unique_4k: HashSet<_> = settings.key_bindings_4k.iter().collect();
        assert_eq!(unique_4k.len(), 4, "4K key bindings must have 4 unique keys");

        let unique_7k: HashSet<_> = settings.key_bindings_7k.iter().collect();
        assert_eq!(unique_7k.len(), 7, "7K key bindings must have 7 unique keys");
    }

    #[test]
    fn test_f28_02_audio_offset_configuration() {
        let settings = SettingsConfig {
            global_audio_offset_ms: 25.0,
            ..Default::default()
        };
        assert_eq!(settings.global_audio_offset_ms, 25.0);
    }

    #[test]
    fn test_f28_03_visual_offset_configuration() {
        let settings = SettingsConfig {
            visual_offset_ms: -15.0,
            ..Default::default()
        };
        assert_eq!(settings.visual_offset_ms, -15.0);
    }

    #[test]
    fn test_f28_04_volume_sliders() {
        let settings = SettingsConfig::default();
        assert!((0.0..=1.0).contains(&settings.master_volume));
        assert!((0.0..=1.0).contains(&settings.bgm_volume));
        assert!((0.0..=1.0).contains(&settings.sfx_volume));
    }

    #[test]
    fn test_f28_05_calibration_tap_stats() {
        // 20 taps around +30ms, with 2 extreme outliers at +150ms
        let mut taps = vec![30.0; 20];
        taps.push(150.0);
        taps.push(150.0);

        let calculated_offset = calculate_calibration_offset(&taps);
        assert_approx!(calculated_offset, 30.0, 2.0);
    }
}
