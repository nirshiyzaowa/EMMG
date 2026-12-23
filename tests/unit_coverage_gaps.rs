//! Targeted unit/integration tests closing remaining coverage gaps in
//! UI components, canvas geometry, input engine, song select, and audio decoders.

use emmg::audio::decoders::{
    flac::FlacDecoder, mp3::Mp3Decoder, ogg::OggDecoder, wav::WavDecoder, AudioDecoder,
    AudioDecoderDispatcher, AudioDecoderError, AudioFormat,
};
use emmg::core::chart::{Note, NoteType};
use emmg::core::mode::{InputEvent, KeyAction};
use emmg::engine::input::InputEngine;
use emmg::engine::lane::LaneConfig;
use emmg::ui::canvas::{cull_visible_notes, HighwayLayout, JudgmentSplashAnimation};
use emmg::ui::components::button::{Button, ButtonState, ButtonStyle};
use emmg::ui::components::modal::Modal;
use emmg::ui::components::slider::Slider;
use emmg::ui::screens::song_select::{JacketLoader, LibraryScanner, FALLBACK_PNG_BYTES};
use std::path::Path;

#[test]
fn test_ui_button_component_full_lifecycle() {
    let style = ButtonStyle::default();
    assert!(style.border_radius_px > 0.0);

    let mut btn = Button::new("Start")
        .with_shortcut("Enter")
        .with_dimensions(200.0, 50.0);
    assert_eq!(btn.label, "Start");
    assert_eq!(btn.shortcut.as_deref(), Some("Enter"));
    assert_eq!(btn.width, 200.0);
    assert_eq!(btn.height, 50.0);
    assert!(btn.is_enabled());

    btn.set_state(ButtonState::Hovered);
    assert!(btn.is_enabled());
    btn.set_state(ButtonState::Pressed);
    assert!(btn.is_enabled());
    btn.set_state(ButtonState::Disabled);
    assert!(!btn.is_enabled());
}

#[test]
fn test_ui_slider_component_full_lifecycle() {
    let mut slider = Slider::new("Volume", 0.0, 100.0, 150.0, 5.0, "%");
    assert_eq!(slider.current_value, 100.0);
    assert!((slider.progress_ratio() - 1.0).abs() < 1e-6);
    assert_eq!(slider.formatted_value(), "100%");

    slider.set_value(43.0);
    assert_eq!(slider.current_value, 45.0);
    assert!((slider.progress_ratio() - 0.45).abs() < 1e-6);

    let mut fine_slider = Slider::new("Hi-Speed", 0.5, 8.0, 2.0, 0.25, "x");
    fine_slider.set_value(3.33);
    assert_eq!(fine_slider.current_value, 3.25);
    assert_eq!(fine_slider.formatted_value(), "3.2x");

    let mut ultra_fine = Slider::new("Offset", -50.0, 50.0, 0.0, 0.05, "ms");
    ultra_fine.set_value(1.23);
    assert_eq!(ultra_fine.formatted_value(), "1.25ms");

    let mut stepless = Slider::new("Stepless", 0.0, 10.0, 5.0, 0.0, "");
    stepless.set_value(3.7);
    assert!((stepless.current_value - 3.7).abs() < 1e-6);

    let degenerate = Slider::new("Empty", 10.0, 10.0, 10.0, 1.0, "");
    assert_eq!(degenerate.progress_ratio(), 0.0);
}

#[test]
fn test_ui_modal_navigation_and_wrapping() {
    let mut modal = Modal::pause_menu();
    assert_eq!(modal.current_selection(), Some("Resume"));
    modal.select_prev();
    assert_eq!(modal.current_selection(), Some("Exit to Song Select"));
    modal.select_prev();
    assert_eq!(modal.current_selection(), Some("Settings"));
    modal.select_next();
    assert_eq!(modal.current_selection(), Some("Exit to Song Select"));

    let mut empty = Modal::new("Empty", "None", vec![]);
    empty.select_next();
    empty.select_prev();
    assert_eq!(empty.current_selection(), None);
}

#[test]
fn test_input_engine_queue_and_reset() {
    let mut engine = InputEngine::new(LaneConfig::default_4k());
    assert!(engine.process_key("Z", KeyAction::Press, 10.0).is_none());

    // Anti-ghosting: duplicate press ignored
    assert!(engine.process_key("D", KeyAction::Press, 20.0).is_some());
    assert!(engine.process_key("D", KeyAction::Press, 25.0).is_none());
    assert_eq!(engine.lane_states(), &[true, false, false, false]);

    // Pre-mapped event push (valid + out-of-bounds ignored)
    engine.push_event(InputEvent {
        lane: 2,
        action: KeyAction::Press,
        timestamp_ms: 30.0,
    });
    engine.push_event(InputEvent {
        lane: 99,
        action: KeyAction::Press,
        timestamp_ms: 40.0,
    });

    assert_eq!(engine.pop_event().unwrap().lane, 0);
    assert_eq!(engine.pop_event().unwrap().lane, 2);
    assert!(engine.pop_event().is_none());

    engine.push_event(InputEvent {
        lane: 1,
        action: KeyAction::Press,
        timestamp_ms: 50.0,
    });
    engine.reset();
    assert!(engine.pop_event().is_none());
    assert_eq!(engine.lane_states(), &[false, false, false, false]);
}

#[test]
fn test_ui_canvas_perspective_and_note_preparation() {
    let layout_4k = HighwayLayout::new_4k(600.0, 720.0, 1.5);
    assert!((layout_4k.perspective_scale_at_y(0.0) - 0.35).abs() < 1e-5);
    assert!((layout_4k.perspective_scale_at_y(600.0) - 1.0).abs() < 1e-5);
    assert!(layout_4k.lane_width_at_y(300.0) < layout_4k.lane_width_px);
    assert!(layout_4k.lane_x_at_y(1, 300.0, 640.0) > layout_4k.highway_origin_at_y(300.0, 640.0));
    assert_eq!(layout_4k.lane_color(99), (1.0, 1.0, 1.0, 1.0));

    let layout_7k = HighwayLayout::new_7k(600.0, 720.0, 1.5);
    assert_eq!(layout_7k.lane_color(0), (1.0, 1.0, 1.0, 1.0));
    assert_eq!(layout_7k.lane_color(1), (0.0, 0.941, 1.0, 1.0));
    assert_eq!(layout_7k.lane_color(2), (1.0, 0.231, 0.588, 1.0));
    assert_eq!(layout_7k.lane_color(3), (1.0, 0.843, 0.0, 1.0));
    assert_eq!(layout_7k.lane_color(99), (1.0, 1.0, 1.0, 1.0));

    let tap = Note {
        id: 1,
        lane: 1,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    let tap_render = layout_4k.prepare_tap_note(&tap, 500.0, 100.0);
    assert_eq!(tap_render.lane, 1);

    let hold = Note {
        id: 2,
        lane: 2,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    };
    let hold_render = layout_4k.prepare_hold_note(&hold, 1200.0, 100.0, true, 0.4);
    assert!(hold_render.is_held);
    assert_eq!(hold_render.head_y, layout_4k.receptor_y_px);

    let mut splash = JudgmentSplashAnimation::new(
        emmg::core::judgment::Judgment::Marvelous,
        0.0,
        0,
        100.0,
    );
    assert!(splash.update(200.0));
    assert!(!splash.update(500.0));

    let notes = [tap, hold];
    let culled = cull_visible_notes(&notes, 5000.0, 1000.0);
    assert!(culled.is_empty());
}

#[test]
fn test_song_select_jacket_loader_and_scanner_edge_cases() {
    let temp = tempfile::tempdir().unwrap();

    // Missing jacket -> fallback
    let (bytes, is_fallback) = JacketLoader::load_or_fallback(&temp.path().join("missing.png"));
    assert!(is_fallback);
    assert_eq!(bytes, FALLBACK_PNG_BYTES);

    // Valid PNG header
    let valid_png = temp.path().join("valid.png");
    std::fs::write(&valid_png, FALLBACK_PNG_BYTES).unwrap();
    let (bytes, is_fallback) = JacketLoader::load_or_fallback(&valid_png);
    assert!(!is_fallback);
    assert_eq!(bytes, FALLBACK_PNG_BYTES);

    // Valid JPEG header
    let valid_jpg = temp.path().join("valid.jpg");
    std::fs::write(&valid_jpg, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
    let (_, is_fallback) = JacketLoader::load_or_fallback(&valid_jpg);
    assert!(!is_fallback);

    // Invalid file -> fallback
    let invalid = temp.path().join("bad.png");
    std::fs::write(&invalid, b"not an image").unwrap();
    let (_, is_fallback) = JacketLoader::load_or_fallback(&invalid);
    assert!(is_fallback);

    // Non-existent library root -> empty vec
    let scanned = LibraryScanner::scan_directory(Path::new("/nonexistent_emmg_library_path"));
    assert!(scanned.is_empty());
}

#[test]
fn test_audio_decoders_formats_and_error_paths() {
    assert_eq!(FlacDecoder.format(), AudioFormat::Flac);
    assert_eq!(Mp3Decoder.format(), AudioFormat::Mp3);
    assert_eq!(OggDecoder.format(), AudioFormat::Ogg);
    assert_eq!(WavDecoder.format(), AudioFormat::Wav);

    assert!(matches!(
        FlacDecoder.decode_bytes(&[]),
        Err(AudioDecoderError::EmptyData)
    ));
    assert!(matches!(
        Mp3Decoder.decode_bytes(&[]),
        Err(AudioDecoderError::EmptyData)
    ));
    assert!(matches!(
        OggDecoder.decode_bytes(&[]),
        Err(AudioDecoderError::EmptyData)
    ));
    assert!(matches!(
        WavDecoder.decode_bytes(&[]),
        Err(AudioDecoderError::EmptyData)
    ));

    // Corrupted headers / non-empty garbage
    assert!(FlacDecoder.decode_bytes(b"not a flac file").is_err());
    assert!(Mp3Decoder.decode_bytes(b"not an mp3 file").is_err());
    assert!(OggDecoder.decode_bytes(b"not an ogg file").is_err());
    assert!(WavDecoder.decode_bytes(b"not a wav file").is_err());

    // Unsupported extension / missing file via dispatcher
    let temp = tempfile::tempdir().unwrap();
    let aac_path = temp.path().join("song.aac");
    std::fs::write(&aac_path, b"dummy").unwrap();
    assert!(matches!(
        AudioDecoderDispatcher::decode_file(&aac_path),
        Err(AudioDecoderError::UnsupportedFormat)
    ));
    assert!(AudioDecoderDispatcher::decode_file(Path::new("nonexistent_audio.wav")).is_err());
}

#[test]
fn test_chart_serde_defaults_when_fields_omitted() {
    let minimal_json = r#"{
        "metadata": {
            "title": "Defaults Song",
            "artist": "Artist",
            "charter": "Charter",
            "bpm": 120.0,
            "audio_file": "audio.wav",
            "jacket_file": "jacket.png",
            "difficulty_name": "Normal",
            "difficulty_level": 5
        },
        "timing_points": [
            { "time_ms": 0.0, "bpm": 120.0 }
        ],
        "notes": [
            {
                "id": 1,
                "lane": 0,
                "time_ms": 500.0,
                "note_type": { "type": "Tap" },
                "sound_effect": { "sample": "tap.wav" }
            }
        ]
    }"#;

    let chart: emmg::core::chart::Chart =
        serde_json::from_str(minimal_json).expect("minimal chart JSON should deserialize");
    assert_eq!(chart.schema_version, "1.0.0");
    assert_eq!(chart.metadata.preview_duration_ms, 10000.0);
    assert_eq!(chart.metadata.mode, "4K");
    assert_eq!(chart.timing_points[0].time_signature, (4, 4));
    assert_eq!(chart.timing_points[0].scroll_speed, 1.0);
    assert_eq!(
        chart.notes[0]
            .sound_effect
            .as_ref()
            .expect("sound_effect present")
            .volume,
        1.0
    );
    assert!(chart.validate().is_ok());
}

#[test]
fn test_chart_validate_boundary_conditions_zero_hold_volume_and_overlap() {
    use emmg::core::chart::{Chart, ChartValidationError, SongMetadata, SoundEffect, TimingPoint};

    let base_meta = SongMetadata {
        title: "Boundary".to_string(),
        artist: "A".to_string(),
        charter: "C".to_string(),
        source: None,
        bpm: 120.0,
        audio_file: "a.wav".to_string(),
        jacket_file: "j.png".to_string(),
        preview_start_ms: 0.0,
        preview_duration_ms: 10000.0,
        song_offset_ms: 0.0,
        difficulty_name: "Normal".to_string(),
        difficulty_level: 1,
        mode: "4K".to_string(),
    };
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 120.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];

    // Zero-duration hold and boundary volumes (0.0 and 1.0) must be valid
    let valid_boundary_chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: base_meta.clone(),
        timing_points: tp.clone(),
        notes: vec![
            Note {
                id: 1,
                lane: 0,
                time_ms: 500.0,
                note_type: NoteType::Hold { duration_ms: 0.0 },
                sound_effect: Some(SoundEffect {
                    sample: "tap.wav".to_string(),
                    volume: 0.0,
                }),
            },
            Note {
                id: 2,
                lane: 0,
                time_ms: 600.0,
                note_type: NoteType::Tap,
                sound_effect: Some(SoundEffect {
                    sample: "tap.wav".to_string(),
                    volume: 1.0,
                }),
            },
        ],
    };
    assert!(valid_boundary_chart.validate().is_ok());

    // Negative volume and NaN volume must fail validation
    for bad_vol in [-0.01_f32, 1.01_f32, f32::NAN] {
        let mut bad_chart = valid_boundary_chart.clone();
        bad_chart.notes[0].sound_effect.as_mut().unwrap().volume = bad_vol;
        assert!(matches!(
            bad_chart.validate(),
            Err(ChartValidationError::InvalidSoundVolume { .. })
        ));
    }

    // Zero-duration hold colliding at exact same timestamp with a tap in the same lane must fail
    let overlapping_zero_hold = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: base_meta,
        timing_points: tp,
        notes: vec![
            Note {
                id: 1,
                lane: 0,
                time_ms: 500.0,
                note_type: NoteType::Hold { duration_ms: 0.0 },
                sound_effect: None,
            },
            Note {
                id: 2,
                lane: 0,
                time_ms: 500.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        ],
    };
    assert!(matches!(
        overlapping_zero_hold.validate(),
        Err(ChartValidationError::OverlappingNotes { .. })
    ));
}

#[test]
fn test_judgment_weights_combo_and_custom_windows() {
    use emmg::core::judgment::{Judgment, JudgmentEngine, TimingWindows};

    // score_weight exact values
    assert_eq!(Judgment::Marvelous.score_weight(), 1.0);
    assert_eq!(Judgment::Great.score_weight(), 0.8);
    assert_eq!(Judgment::Good.score_weight(), 0.5);
    assert_eq!(Judgment::Bad.score_weight(), 0.0);
    assert_eq!(Judgment::Miss.score_weight(), 0.0);

    // increases_combo exact values
    assert!(Judgment::Marvelous.increases_combo());
    assert!(Judgment::Great.increases_combo());
    assert!(Judgment::Good.increases_combo());
    assert!(!Judgment::Bad.increases_combo());
    assert!(!Judgment::Miss.increases_combo());

    // TimingWindows::is_valid strictly positive marvelous_ms boundary (0.0 must be invalid)
    let zero_marvelous = TimingWindows {
        marvelous_ms: 0.0,
        great_ms: 45.0,
        good_ms: 90.0,
        bad_ms: 135.0,
    };
    assert!(!zero_marvelous.is_valid());

    // JudgmentEngine::windows must return custom configured windows
    let custom = TimingWindows {
        marvelous_ms: 10.0,
        great_ms: 25.0,
        good_ms: 55.0,
        bad_ms: 100.0,
    };
    assert!(custom.is_valid());
    let engine = JudgmentEngine::new(custom);
    assert_eq!(engine.windows(), &custom);
}

#[test]
fn test_scoring_grade_names_clear_badges_and_record_judgment_boundaries() {
    use emmg::core::judgment::{Judgment, JudgmentResult};
    use emmg::core::scoring::{ClearBadge, Grade, ScoreTracker};

    // Grade::from_score_and_accuracy requires BOTH score >= 950_000 AND accuracy >= 95.0 for S
    assert_eq!(Grade::from_score_and_accuracy(960_000, 90.0), Grade::A);
    assert_eq!(Grade::from_score_and_accuracy(910_000, 96.0), Grade::A);
    assert_eq!(Grade::from_score_and_accuracy(950_000, 95.0), Grade::S);

    // Grade::name exact strings
    assert_eq!(Grade::SS.name(), "SS");
    assert_eq!(Grade::S.name(), "S");
    assert_eq!(Grade::A.name(), "A");
    assert_eq!(Grade::B.name(), "B");
    assert_eq!(Grade::C.name(), "C");
    assert_eq!(Grade::D.name(), "D");
    assert_eq!(Grade::F.name(), "F");

    // ClearBadge::name exact strings
    assert_eq!(ClearBadge::AllMarvelous.name(), "All Marvelous");
    assert_eq!(ClearBadge::FullCombo.name(), "Full Combo");
    assert_eq!(ClearBadge::Clear.name(), "Clear");
    assert_eq!(ClearBadge::Failed.name(), "Failed");

    // ScoreTracker::record_judgment via Judgment and JudgmentResult
    let mut tracker = ScoreTracker::new(2);
    tracker.record_judgment(Judgment::Marvelous);
    // Incomplete chart (1 of 2 judged) must report Failed badge
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
    let res = JudgmentResult {
        note_id: 2,
        lane: 0,
        judgment: Judgment::Marvelous,
        offset_ms: 0.0,
        sound_effect: None,
    };
    tracker.record_judgment(&res);
    assert_eq!(tracker.current_combo(), 2);
    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);

    // Extra judgment beyond total_notes with a Great must NOT be AllMarvelous
    let mut extra = ScoreTracker::new(2);
    extra.record_judgment(Judgment::Marvelous);
    extra.record_judgment(Judgment::Marvelous);
    extra.record_judgment(Judgment::Great);
    assert_eq!(extra.clear_badge(), ClearBadge::FullCombo);

    // Zero-note tracker with a recorded judgment must not falsely claim FullCombo
    let mut zero_tracker = ScoreTracker::new(0);
    assert_eq!(zero_tracker.clear_badge(), ClearBadge::Failed);
    zero_tracker.record_judgment(Judgment::Great);
    assert_eq!(zero_tracker.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_timing_visual_distance_single_point_and_fallback_bpm_guards() {
    use emmg::core::timing::{beat_to_ms, ms_to_beat, TimingMap, TimingPoint};

    // Single non-zero timing point with non-unit scroll speed exercises (time - tp.time) * speed
    let tp = TimingPoint {
        time_ms: 500.0,
        bpm: 120.0,
        time_signature: (4, 4),
        scroll_speed: 2.0,
    };
    let map = TimingMap::new(&[tp]);
    assert!((map.time_to_visual_distance(1500.0) - 2000.0).abs() < 1e-6);
    assert!((map.time_to_visual_distance(250.0) - (-500.0)).abs() < 1e-6);

    // Empty timing points fallback_bpm guard: positive uses fallback_bpm, <= 0.0 falls back to 120.0
    assert!((beat_to_ms(&[], 1.0, 150.0) - 400.0).abs() < 1e-6);
    assert!((beat_to_ms(&[], 1.0, 0.0) - 500.0).abs() < 1e-6);
    assert!((beat_to_ms(&[], 1.0, -60.0) - 500.0).abs() < 1e-6);

    assert!((ms_to_beat(&[], 400.0, 150.0) - 1.0).abs() < 1e-6);
    assert!((ms_to_beat(&[], 500.0, 0.0) - 1.0).abs() < 1e-6);
    assert!((ms_to_beat(&[], 500.0, -60.0) - 1.0).abs() < 1e-6);
}
