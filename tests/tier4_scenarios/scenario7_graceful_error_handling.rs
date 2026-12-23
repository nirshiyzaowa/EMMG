//! Tier 4 - Scenario 7: Graceful Error Handling: Corrupted JSON, Missing Audio File, Malformed Image.
//! Features Exercised: F2 (Chart Schema Validation), F7 (Audio Decoder),
//! F22 (Chart Validation Engine), F25 (Song Asset Fallback & Recovery).

use tempfile::tempdir;

use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_7_corrupted_json_syntax_error() {
    let broken_json_cases = [
        "{ \"schema_version\": \"1.0.0\", unquoted_bad_key: 123 }",
        "{ \"schema_version\": \"1.0.0\", \"notes\": [ { \"id\": 1, \"lane\": 0, ",
        "not even a json string at all",
        "",
    ];

    for bad_json in broken_json_cases {
        let result: Result<Chart, _> = serde_json::from_str(bad_json);
        assert!(
            result.is_err(),
            "Malformed JSON syntax must return deserialization error"
        );
    }
}

#[test]
fn test_scenario_7_chart_validation_typed_errors() {
    let base_builder = ChartBuilder::new_4k("Validation Error Test", 120.0);

    // 1. Negative BPM
    let mut chart_neg_bpm = base_builder.clone().build();
    chart_neg_bpm.metadata.bpm = -120.0;
    assert!(matches!(
        chart_neg_bpm.validate(),
        Err(ChartValidationError::InvalidBpm(bpm)) if bpm == -120.0
    ));

    // 2. Zero BPM
    let mut chart_zero_bpm = base_builder.clone().build();
    chart_zero_bpm.metadata.bpm = 0.0;
    assert!(matches!(
        chart_zero_bpm.validate(),
        Err(ChartValidationError::InvalidBpm(bpm)) if bpm == 0.0
    ));

    // 3. Empty Timing Points
    let chart_empty_tp = base_builder.clone().build_with_empty_timing_points();
    assert_eq!(
        chart_empty_tp.validate(),
        Err(ChartValidationError::EmptyTimingPoints)
    );

    // 4. Invalid Lane Index 9 for 4K Mode
    let chart_bad_lane = base_builder.clone().build_with_out_of_bound_lane(9);
    assert!(matches!(
        chart_bad_lane.validate(),
        Err(ChartValidationError::InvalidLaneIndex {
            lane: 9,
            max_lane: 3,
            ..
        })
    ));

    // 5. Overlapping Hold Notes in Same Lane
    let chart_overlap = base_builder.clone().build_with_overlapping_holds(0, 1000.0);
    assert!(matches!(
        chart_overlap.validate(),
        Err(ChartValidationError::OverlappingNotes { lane: 0, .. })
    ));

    // 6. Negative Hold Duration
    let chart_neg_duration = base_builder
        .clone()
        .build_with_negative_hold_duration(0, 1000.0);
    assert!(matches!(
        chart_neg_duration.validate(),
        Err(ChartValidationError::InvalidNoteDuration { .. })
    ));

    // 7. Unsupported Game Mode
    let mut chart_bad_mode = base_builder.clone().build();
    chart_bad_mode.metadata.mode = "9K_UNSUPPORTED".to_string();
    assert!(matches!(
        chart_bad_mode.validate(),
        Err(ChartValidationError::UnsupportedMode(mode)) if mode == "9K_UNSUPPORTED"
    ));
}

#[test]
fn test_scenario_7_missing_audio_file_typed_error() {
    let temp_dir = tempdir().expect("Failed to create temporary directory");
    let non_existent_audio_path = temp_dir.path().join("missing_song_audio.wav");

    assert!(!non_existent_audio_path.exists());

    let load_result = AudioLoader::load(&non_existent_audio_path);
    assert!(
        matches!(load_result, Err(AudioError::FileNotFound(_))),
        "Missing audio file must return AudioError::FileNotFound"
    );

    // Unsupported format error check
    let unsupported_file_path = temp_dir.path().join("song.midi");
    std::fs::write(&unsupported_file_path, b"MThd dummy midi").unwrap();
    let unsupported_result = AudioLoader::load(&unsupported_file_path);
    assert!(
        matches!(unsupported_result, Err(AudioError::UnsupportedFormat(_))),
        "Unsupported audio format must return AudioError::UnsupportedFormat"
    );
}

#[test]
fn test_scenario_7_malformed_jacket_image_graceful_fallback() {
    let temp_dir = tempdir().expect("Failed to create temporary directory");

    // 1. Create a corrupted jacket file with random non-image binary bytes
    let corrupt_jacket_path = temp_dir.path().join("corrupted_jacket.png");
    let garbage_bytes = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55];
    std::fs::write(&corrupt_jacket_path, garbage_bytes).unwrap();

    // Load with fallback: Must not crash or panic, but gracefully return fallback texture
    let (bytes, was_fallback) = JacketLoader::load_or_fallback(&corrupt_jacket_path);
    assert!(was_fallback, "Corrupted jacket must trigger fallback");
    assert_eq!(bytes, JacketLoader::FALLBACK_PNG_BYTES);

    // 2. Non-existent jacket file path: Also gracefully fallback
    let missing_jacket_path = temp_dir.path().join("missing_jacket.png");
    let (missing_bytes, missing_was_fallback) = JacketLoader::load_or_fallback(&missing_jacket_path);
    assert!(missing_was_fallback, "Missing jacket must trigger fallback");
    assert_eq!(missing_bytes, JacketLoader::FALLBACK_PNG_BYTES);

    // 3. Valid jacket file: Loads successfully without fallback
    let valid_jacket_path = temp_dir.path().join("valid_jacket.png");
    std::fs::write(&valid_jacket_path, JacketLoader::FALLBACK_PNG_BYTES).unwrap();
    let (valid_bytes, valid_was_fallback) = JacketLoader::load_or_fallback(&valid_jacket_path);
    assert!(!valid_was_fallback, "Valid jacket must load without fallback");
    assert_eq!(valid_bytes, JacketLoader::FALLBACK_PNG_BYTES);
}
