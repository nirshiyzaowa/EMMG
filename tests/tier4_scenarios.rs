//! Tier 4: Real-World Application Scenario Test Suite for Even More Music Games (EMMG).
//!
//! Comprehensive end-to-end integration tests validating all 7 real-world application scenarios
//! defined in `TEST_INFRA.md`:
//!
//! - Scenario 1: Full 4K Song Playthrough (All Marvelous Perfect Play)
//! - Scenario 2: Full 7K Song Playthrough with Dense Hold Note Streams
//! - Scenario 3: Complex Multi-BPM Chart Creation, Quantized Note Placement, Undo/Redo, and File Export/Reload
//! - Scenario 4: Chart Editor to Gameplay Seamless Test-Play Cycle & Return
//! - Scenario 5: Song Library Scanning, Audio Offset Calibration Wizard, & Settings Persistence
//! - Scenario 6: Stress Test: Extreme 999 BPM, Negative Offsets, Dense Chords & Rapid Scrubbing
//! - Scenario 7: Graceful Error Handling: Corrupted JSON, Missing Audio File, Malformed Image

#[macro_use]
mod common;

#[path = "tier4_scenarios/sim_engine.rs"]
pub mod sim_engine;

#[path = "tier4_scenarios/scenario1_full_4k_perfect_play.rs"]
pub mod scenario1_full_4k_perfect_play;

#[path = "tier4_scenarios/scenario2_full_7k_dense_holds.rs"]
pub mod scenario2_full_7k_dense_holds;

#[path = "tier4_scenarios/scenario3_multi_bpm_chart_editor.rs"]
pub mod scenario3_multi_bpm_chart_editor;

#[path = "tier4_scenarios/scenario4_editor_testplay_seamless.rs"]
pub mod scenario4_editor_testplay_seamless;

#[path = "tier4_scenarios/scenario5_library_calibration_settings.rs"]
pub mod scenario5_library_calibration_settings;

#[path = "tier4_scenarios/scenario6_stress_extreme_bpm_scrub.rs"]
pub mod scenario6_stress_extreme_bpm_scrub;

#[path = "tier4_scenarios/scenario7_graceful_error_handling.rs"]
pub mod scenario7_graceful_error_handling;
