//! Integration tests for the `package.toml` song/chart package system,
//! `PackageCatalog`, `ContentId`, `LibraryScanner`, `SongLibraryEntry`, and `AppRouter`.

mod common;

use std::fs;
use std::path::Path;

use common::ChartBuilder;
use emmg::core::package::{
    ContentId, PackageCatalog, PackageDiagnostic, PackageError, PACKAGE_MANIFEST_FILENAME,
};
use emmg::ui::app::AppRouter;
use emmg::ui::screens::song_select::{LibraryScanner, SongLibraryEntry};
use tempfile::TempDir;

/// Builds a valid chart JSON string with the requested mode, difficulty metadata, and charter.
fn make_chart_json(mode: &str, diff_name: &str, level: u32, charter: &str) -> String {
    let mut chart = ChartBuilder::new("JsonDefaultTitle", 120.0, mode)
        .artist("JsonDefaultArtist")
        .charter(charter)
        .add_tap(0, 500.0)
        .add_tap(1, 1000.0)
        .build();
    chart.metadata.difficulty_name = diff_name.to_string();
    chart.metadata.difficulty_level = level;
    serde_json::to_string_pretty(&chart).expect("serialize chart JSON")
}

/// Writes a file, creating any missing parent directories first.
fn write_file(path: &Path, contents: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directories");
    }
    fs::write(path, contents).expect("write test file");
}

// =============================================================================
// 1. Standard package with arbitrary subdirectories (4K & 7K)
// =============================================================================

#[test]
fn test_standard_package_arbitrary_subdirectories_4k_and_7k() {
    let tmp = TempDir::new().unwrap();
    let pkg_dir = tmp.path().join("neon_pulse_pack");

    // Place assets in arbitrary nested subdirectories
    write_file(&pkg_dir.join("audio/track.wav"), b"RIFF_DUMMY_WAV");
    write_file(&pkg_dir.join("audio/bonus/bside.wav"), b"RIFF_DUMMY_BSIDE");
    write_file(&pkg_dir.join("images/cover.png"), b"\x89PNG\r\n\x1a\n");
    write_file(&pkg_dir.join("images/bonus/bside_cover.png"), b"\x89PNG\r\n\x1a\n");
    write_file(
        &pkg_dir.join("charts/4k.json"),
        make_chart_json("4K", "Normal", 6, "MapperOne"),
    );
    write_file(
        &pkg_dir.join("charts/nested/7k.json"),
        make_chart_json("7K", "Expert", 15, "MapperTwo"),
    );
    write_file(
        &pkg_dir.join("charts/bonus/bside_4k.json"),
        make_chart_json("4K", "Hard", 10, "MapperOne"),
    );

    write_file(
        &pkg_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "neon_pulse"
name = "Neon Pulse Pack"
version = "1.2.0"
author = "EMMG Test Author"

[[songs]]
id = "main_track"
title = "Neon Pulse"
artist = "Synthwave Unit"
source = "Original"
bpm = 138.0
audio = "audio/track.wav"
jacket = "images/cover.png"
preview_start_ms = 1500.0
preview_duration_ms = 9000.0

[[songs]]
id = "bside_track"
title = "Midnight Echo"
artist = "Synthwave Unit"
bpm = 128.0
audio = "audio/bonus/bside.wav"
jacket = "images/bonus/bside_cover.png"

[[charts]]
id = "4k_normal"
song = "main_track"
file = "charts/4k.json"
difficulty_name = "Normal"
difficulty_level = 6
mode = "4K"

[[charts]]
id = "7k_expert"
song = "neon_pulse/main_track"
file = "charts/nested/7k.json"
difficulty_name = "Expert"
difficulty_level = 15
mode = "7K"

[[charts]]
id = "bside_4k"
song = "bside_track"
file = "charts/bonus/bside_4k.json"
difficulty_name = "Hard"
difficulty_level = 10
mode = "4K"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());
    assert!(
        catalog.diagnostics().is_empty(),
        "Expected zero diagnostics, got: {:?}",
        catalog.diagnostics()
    );
    assert_eq!(catalog.packages().count(), 1);
    assert_eq!(catalog.songs().count(), 2);
    assert_eq!(catalog.charts().count(), 3);

    // Verify canonical song lookups
    let main_song = catalog
        .get_song("neon_pulse/main_track")
        .expect("main_track song");
    assert_eq!(main_song.title, "Neon Pulse");
    assert_eq!(main_song.audio_path, pkg_dir.join("audio/track.wav"));
    assert_eq!(main_song.jacket_path, Some(pkg_dir.join("images/cover.png")));

    let bside_song = catalog
        .get_song("neon_pulse/bside_track")
        .expect("bside_track song");
    assert_eq!(bside_song.audio_path, pkg_dir.join("audio/bonus/bside.wav"));

    // Verify canonical chart lookups and subdirectory resolution
    let chart_4k = catalog
        .get_chart("neon_pulse/4k_normal")
        .expect("4k_normal chart");
    assert_eq!(chart_4k.song_id.as_canonical(), "neon_pulse/main_track");
    assert_eq!(chart_4k.chart_path, pkg_dir.join("charts/4k.json"));
    assert_eq!(chart_4k.audio_path, pkg_dir.join("audio/track.wav"));
    assert_eq!(chart_4k.jacket_path, pkg_dir.join("images/cover.png"));
    assert_eq!(chart_4k.chart.metadata.mode, "4K");
    assert_eq!(chart_4k.chart.metadata.title, "Neon Pulse");

    let chart_7k = catalog
        .get_chart("neon_pulse/7k_expert")
        .expect("7k_expert chart");
    assert_eq!(chart_7k.song_id.as_canonical(), "neon_pulse/main_track");
    assert_eq!(chart_7k.chart_path, pkg_dir.join("charts/nested/7k.json"));
    assert_eq!(chart_7k.chart.metadata.mode, "7K");
    assert_eq!(chart_7k.chart.metadata.difficulty_level, 15);

    // Verify LibraryScanner produces all 3 playable entries sorted by title then difficulty
    let entries: Vec<SongLibraryEntry> = LibraryScanner::scan_directory(tmp.path());
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].chart_id.as_canonical(), "neon_pulse/bside_4k");
    assert_eq!(entries[1].chart_id.as_canonical(), "neon_pulse/4k_normal");
    assert_eq!(entries[2].chart_id.as_canonical(), "neon_pulse/7k_expert");
    assert_eq!(entries[1].package_id, "neon_pulse");
    assert_eq!(entries[1].song_id.as_canonical(), "neon_pulse/main_track");
    assert_eq!(entries[1].audio_file_path, pkg_dir.join("audio/track.wav"));
    assert_eq!(entries[1].jacket_file_path, pkg_dir.join("images/cover.png"));
}

// =============================================================================
// 2. Song-only package
// =============================================================================

#[test]
fn test_song_only_package_registers_song_without_playable_charts() {
    let tmp = TempDir::new().unwrap();
    let pkg_dir = tmp.path().join("ost_collection");

    write_file(&pkg_dir.join("audio/overture.wav"), b"RIFF_OVERTURE");
    write_file(&pkg_dir.join("art/overture.png"), b"\x89PNG\r\n\x1a\n");
    write_file(
        &pkg_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "ost_pack"
name = "Soundtrack Only Pack"

[[songs]]
id = "overture"
title = "Grand Overture"
artist = "Orchestra X"
bpm = 112.0
audio = "audio/overture.wav"
jacket = "art/overture.png"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());
    assert!(
        catalog.diagnostics().is_empty(),
        "Unexpected diagnostics: {:?}",
        catalog.diagnostics()
    );
    assert_eq!(catalog.packages().count(), 1);
    assert_eq!(catalog.songs().count(), 1);
    assert_eq!(catalog.charts().count(), 0);

    let pkg = catalog.get_package("ost_pack").expect("ost_pack package");
    assert_eq!(pkg.song_ids.len(), 1);
    assert_eq!(pkg.song_ids[0].as_canonical(), "ost_pack/overture");
    assert!(pkg.chart_ids.is_empty());

    let song = catalog
        .get_song("ost_pack/overture")
        .expect("song retrievable by canonical ID");
    assert_eq!(song.title, "Grand Overture");
    assert_eq!(song.artist, "Orchestra X");
    assert_eq!(song.audio_path, pkg_dir.join("audio/overture.wav"));
    assert_eq!(song.jacket_path, Some(pkg_dir.join("art/overture.png")));
    assert!(catalog.charts_for_song("ost_pack/overture").is_empty());

    // Must not produce spurious playable entries
    let playable = LibraryScanner::scan_directory(tmp.path());
    assert!(playable.is_empty());

    let router = AppRouter::new(tmp.path());
    assert!(router.songs.is_empty());
    assert!(router.get_song("ost_pack/overture").is_some());
    assert!(router.get_chart("ost_pack/overture").is_none());
}

// =============================================================================
// 3. Chart-only package & cross-package song reference (scan-order independent)
// =============================================================================

#[test]
fn test_chart_only_package_cross_package_reference_scan_order_independent() {
    let tmp = TempDir::new().unwrap();

    // Directory name "aaa_chart_pack" intentionally sorts alphabetically BEFORE "zzz_song_pack"
    // to prove 2-pass resolution works regardless of directory traversal order.
    let chart_pkg_a = tmp.path().join("aaa_chart_pack");
    write_file(
        &chart_pkg_a.join("charts/anthem_4k.json"),
        make_chart_json("4K", "Hard", 11, "MapperA"),
    );
    write_file(
        &chart_pkg_a.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "aaa_charts"
name = "Community 4K Charts"

[[charts]]
id = "anthem_4k"
song = "zzz_music/anthem"
file = "charts/anthem_4k.json"
difficulty_name = "Hard"
difficulty_level = 11
mode = "4K"
"#,
    );

    // Second chart-only package referencing the same external song
    let chart_pkg_b = tmp.path().join("mmm_extra_charts");
    write_file(
        &chart_pkg_b.join("7k/anthem_7k.json"),
        make_chart_json("7K", "Insane", 16, "MapperB"),
    );
    write_file(
        &chart_pkg_b.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "mmm_charts"
name = "Community 7K Charts"

[[charts]]
id = "anthem_7k"
song = "zzz_music/anthem"
file = "7k/anthem_7k.json"
difficulty_name = "Insane"
difficulty_level = 16
mode = "7K"
"#,
    );

    // Song-only package sorting alphabetically LAST
    let song_pkg = tmp.path().join("zzz_song_pack");
    write_file(&song_pkg.join("sound/anthem.wav"), b"RIFF_ANTHEM");
    write_file(&song_pkg.join("covers/anthem.png"), b"\x89PNG\r\n\x1a\n");
    write_file(
        &song_pkg.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "zzz_music"
name = "Base Music Pack"

[[songs]]
id = "anthem"
title = "Starlight Anthem"
artist = "Composer Z"
bpm = 165.0
audio = "sound/anthem.wav"
jacket = "covers/anthem.png"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());
    assert!(
        catalog.diagnostics().is_empty(),
        "Expected zero diagnostics with reverse-alphabetical cross-package ref, got: {:?}",
        catalog.diagnostics()
    );
    assert_eq!(catalog.packages().count(), 3);
    assert_eq!(catalog.songs().count(), 1);
    assert_eq!(catalog.charts().count(), 2);

    let c4k = catalog
        .get_chart("aaa_charts/anthem_4k")
        .expect("aaa_charts/anthem_4k");
    assert_eq!(c4k.song_id.as_canonical(), "zzz_music/anthem");
    assert_eq!(c4k.chart_path, chart_pkg_a.join("charts/anthem_4k.json"));
    assert_eq!(c4k.audio_path, song_pkg.join("sound/anthem.wav"));
    assert_eq!(c4k.jacket_path, song_pkg.join("covers/anthem.png"));
    assert_eq!(c4k.chart.metadata.title, "Starlight Anthem");
    assert_eq!(c4k.chart.metadata.artist, "Composer Z");
    assert_eq!(c4k.chart.metadata.bpm, 165.0);

    let c7k = catalog
        .get_chart("mmm_charts/anthem_7k")
        .expect("mmm_charts/anthem_7k");
    assert_eq!(c7k.song_id.as_canonical(), "zzz_music/anthem");
    assert_eq!(c7k.audio_path, song_pkg.join("sound/anthem.wav"));
    assert_eq!(c7k.jacket_path, song_pkg.join("covers/anthem.png"));

    // Reverse lookup across multiple chart-only packages
    let linked = catalog.charts_for_song("zzz_music/anthem");
    let linked_ids: Vec<String> = linked.iter().map(|c| c.id.as_canonical()).collect();
    assert_eq!(
        linked_ids,
        vec![
            "aaa_charts/anthem_4k".to_string(),
            "mmm_charts/anthem_7k".to_string(),
        ]
    );

    // LibraryScanner returns both playable cross-package charts
    let entries = LibraryScanner::scan_directory(tmp.path());
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].chart_id.as_canonical(), "aaa_charts/anthem_4k");
    assert_eq!(entries[1].chart_id.as_canonical(), "mmm_charts/anthem_7k");
}

// =============================================================================
// 4. Canonical ID reference API & AppRouter lookups
// =============================================================================

#[test]
fn test_canonical_id_api_and_app_router_lookups() {
    // ContentId::parse valid cases
    let id = ContentId::parse("pack-1.0/song_01.v2").expect("valid ContentId");
    assert_eq!(id.package_id(), "pack-1.0");
    assert_eq!(id.item_id(), "song_01.v2");
    assert_eq!(id.as_canonical(), "pack-1.0/song_01.v2");
    assert_eq!(id.to_string(), "pack-1.0/song_01.v2");

    // FromStr and serde round-trip
    let parsed_from_str: ContentId = "pack-1.0/song_01.v2".parse().expect("FromStr");
    assert_eq!(parsed_from_str, id);
    let json = serde_json::to_string(&id).expect("serialize ContentId");
    assert_eq!(json, "\"pack-1.0/song_01.v2\"");
    let deser: ContentId = serde_json::from_str(&json).expect("deserialize ContentId");
    assert_eq!(deser, id);

    // ContentId::parse invalid cases
    assert!(matches!(
        ContentId::parse("missing_slash"),
        Err(PackageError::InvalidContentIdFormat { .. })
    ));
    assert!(matches!(
        ContentId::parse("a/b/c"),
        Err(PackageError::InvalidContentIdFormat { .. })
    ));
    assert!(matches!(
        ContentId::parse("/item"),
        Err(PackageError::InvalidIdSegment { .. })
    ));
    assert!(matches!(
        ContentId::parse("pkg/"),
        Err(PackageError::InvalidIdSegment { .. })
    ));
    assert!(matches!(
        ContentId::parse("../item"),
        Err(PackageError::InvalidIdSegment { .. })
    ));
    assert!(matches!(
        ContentId::parse("pkg/."),
        Err(PackageError::InvalidIdSegment { .. })
    ));
    assert!(matches!(
        ContentId::parse("pkg/bad space"),
        Err(PackageError::InvalidIdSegment { .. })
    ));

    // ContentId::resolve for local shorthand vs explicit cross-package
    let local = ContentId::resolve("track_a", "base_pkg").expect("local resolve");
    assert_eq!(local.as_canonical(), "base_pkg/track_a");

    let cross = ContentId::resolve("other_pkg/track_b", "base_pkg").expect("cross resolve");
    assert_eq!(cross.as_canonical(), "other_pkg/track_b");

    assert!(ContentId::resolve("bad id", "base_pkg").is_err());
    assert!(ContentId::resolve("other_pkg/..", "base_pkg").is_err());

    // Set up multi-package library and test PackageCatalog + AppRouter APIs
    let tmp = TempDir::new().unwrap();

    let base_dir = tmp.path().join("base_pkg");
    write_file(&base_dir.join("track.wav"), b"RIFF");
    write_file(
        &base_dir.join("base_4k.json"),
        make_chart_json("4K", "Normal", 5, "BaseCharter"),
    );
    write_file(
        &base_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "base_pkg"

[[songs]]
id = "track_a"
title = "Track A"
artist = "Artist A"
audio = "track.wav"

[[charts]]
id = "official_4k"
song = "track_a"
file = "base_4k.json"
"#,
    );

    let dlc_dir = tmp.path().join("dlc_pkg");
    write_file(
        &dlc_dir.join("dlc_7k.json"),
        make_chart_json("7K", "Master", 16, "DlcCharter"),
    );
    write_file(
        &dlc_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "dlc_pkg"

[[charts]]
id = "remix_7k"
song = "base_pkg/track_a"
file = "dlc_7k.json"
"#,
    );

    let mut router = AppRouter::new(tmp.path());
    assert_eq!(router.songs.len(), 2);

    // AppRouter::get_song and AppRouter::get_chart
    let song = router.get_song("base_pkg/track_a").expect("router get_song");
    assert_eq!(song.title, "Track A");
    assert!(router.get_song("base_pkg/nonexistent").is_none());
    assert!(router.get_song("invalid_id_no_slash").is_none());

    let c1 = router
        .get_chart("base_pkg/official_4k")
        .expect("router get_chart official_4k");
    assert_eq!(c1.chart.metadata.charter, "BaseCharter");

    let c2 = router
        .get_chart("dlc_pkg/remix_7k")
        .expect("router get_chart remix_7k");
    assert_eq!(c2.song_id.as_canonical(), "base_pkg/track_a");
    assert_eq!(c2.chart.metadata.charter, "DlcCharter");

    // PackageCatalog::charts_for_song returns charts from both base_pkg and dlc_pkg
    let all_for_song = router.catalog.charts_for_song("base_pkg/track_a");
    let ids: Vec<String> = all_for_song.iter().map(|c| c.id.as_canonical()).collect();
    assert_eq!(
        ids,
        vec![
            "base_pkg/official_4k".to_string(),
            "dlc_pkg/remix_7k".to_string(),
        ]
    );
    assert!(router.catalog.charts_for_song("not_a_canonical_id").is_empty());

    // Add a third package on disk and verify AppRouter::refresh_library picks it up
    let bonus_dir = tmp.path().join("bonus_pkg");
    write_file(
        &bonus_dir.join("bonus.json"),
        make_chart_json("4K", "Expert", 13, "BonusCharter"),
    );
    write_file(
        &bonus_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "bonus_pkg"

[[charts]]
id = "bonus_4k"
song = "base_pkg/track_a"
file = "bonus.json"
"#,
    );

    router.refresh_library();
    assert_eq!(router.songs.len(), 3);
    assert!(router.get_chart("bonus_pkg/bonus_4k").is_some());
    assert_eq!(router.catalog.charts_for_song("base_pkg/track_a").len(), 3);
}

// =============================================================================
// 5. Chart-specific overrides take precedence over song/chart JSON defaults
// =============================================================================

#[test]
fn test_chart_manifest_overrides_take_precedence() {
    let tmp = TempDir::new().unwrap();
    let pkg_dir = tmp.path().join("override_pkg");

    write_file(&pkg_dir.join("audio/song.wav"), b"RIFF_OVERRIDE");
    write_file(&pkg_dir.join("images/song_default.png"), b"\x89PNG\r\n\x1a\n");
    write_file(&pkg_dir.join("images/chart_custom.png"), b"\x89PNG\r\n\x1a\n");

    // Chart JSON has intentionally different defaults that should be overridden
    write_file(
        &pkg_dir.join("charts/overridden.json"),
        make_chart_json("4K", "Easy", 2, "JsonCharter"),
    );
    write_file(
        &pkg_dir.join("charts/fallback.json"),
        make_chart_json("4K", "Standard", 7, "FallbackCharter"),
    );

    write_file(
        &pkg_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "override_pkg"

[[songs]]
id = "hero"
title = "Manifest Title"
artist = "Manifest Artist"
source = "Manifest Album"
bpm = 155.5
audio = "audio/song.wav"
jacket = "images/song_default.png"
preview_start_ms = 3200.0
preview_duration_ms = 12000.0
song_offset_ms = -12.5

[[charts]]
id = "master_override"
song = "hero"
file = "charts/overridden.json"
charter = "ManifestMapper"
difficulty_name = "Master"
difficulty_level = 17
mode = "7K"
jacket = "images/chart_custom.png"

[[charts]]
id = "standard_default"
song = "hero"
file = "charts/fallback.json"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());
    assert!(
        catalog.diagnostics().is_empty(),
        "Unexpected diagnostics: {:?}",
        catalog.diagnostics()
    );

    // Chart with full overrides
    let overridden = catalog
        .get_chart("override_pkg/master_override")
        .expect("master_override");
    assert_eq!(overridden.chart.metadata.title, "Manifest Title");
    assert_eq!(overridden.chart.metadata.artist, "Manifest Artist");
    assert_eq!(
        overridden.chart.metadata.source.as_deref(),
        Some("Manifest Album")
    );
    assert!((overridden.chart.metadata.bpm - 155.5).abs() < 1e-6);
    assert!((overridden.chart.metadata.preview_start_ms - 3200.0).abs() < 1e-6);
    assert!((overridden.chart.metadata.preview_duration_ms - 12000.0).abs() < 1e-6);
    assert!((overridden.chart.metadata.song_offset_ms - (-12.5)).abs() < 1e-6);

    // Chart-level manifest overrides must win over JSON & song defaults
    assert_eq!(overridden.chart.metadata.charter, "ManifestMapper");
    assert_eq!(overridden.chart.metadata.difficulty_name, "Master");
    assert_eq!(overridden.chart.metadata.difficulty_level, 17);
    assert_eq!(overridden.chart.metadata.mode, "7K");
    assert_eq!(
        overridden.chart.metadata.jacket_file,
        "images/chart_custom.png"
    );
    assert_eq!(
        overridden.jacket_path,
        pkg_dir.join("images/chart_custom.png")
    );

    // Chart without overrides preserves chart JSON difficulty/charter/mode and inherits song jacket
    let fallback = catalog
        .get_chart("override_pkg/standard_default")
        .expect("standard_default");
    assert_eq!(fallback.chart.metadata.charter, "FallbackCharter");
    assert_eq!(fallback.chart.metadata.difficulty_name, "Standard");
    assert_eq!(fallback.chart.metadata.difficulty_level, 7);
    assert_eq!(fallback.chart.metadata.mode, "4K");
    assert_eq!(
        fallback.chart.metadata.jacket_file,
        "images/song_default.png"
    );
    assert_eq!(fallback.jacket_path, pkg_dir.join("images/song_default.png"));
}

// =============================================================================
// 6. Graceful error handling & diagnostics
// =============================================================================

#[test]
fn test_unresolved_song_reference_emits_diagnostic_without_breaking_valid_content() {
    let tmp = TempDir::new().unwrap();

    // Valid package
    let valid_dir = tmp.path().join("valid_pkg");
    write_file(&valid_dir.join("audio.wav"), b"RIFF");
    write_file(
        &valid_dir.join("chart.json"),
        make_chart_json("4K", "Normal", 5, "ValidMapper"),
    );
    write_file(
        &valid_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "valid_pkg"

[[songs]]
id = "good_song"
title = "Good Song"
artist = "Good Artist"
audio = "audio.wav"

[[charts]]
id = "good_chart"
song = "good_song"
file = "chart.json"
"#,
    );

    // Package with unresolved cross-package reference and malformed song reference
    let broken_dir = tmp.path().join("broken_refs");
    write_file(
        &broken_dir.join("orphan.json"),
        make_chart_json("4K", "Hard", 9, "OrphanMapper"),
    );
    write_file(
        &broken_dir.join("bad_syntax.json"),
        make_chart_json("4K", "Hard", 9, "OrphanMapper"),
    );
    write_file(
        &broken_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "broken_refs"

[[charts]]
id = "orphan_chart"
song = "missing_pkg/missing_song"
file = "orphan.json"

[[charts]]
id = "bad_ref_chart"
song = "too/many/slashes"
file = "bad_syntax.json"

[[charts]]
id = "still_valid_cross"
song = "valid_pkg/good_song"
file = "orphan.json"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());

    // Valid charts from both packages still load
    assert!(catalog.get_chart("valid_pkg/good_chart").is_some());
    assert!(catalog.get_chart("broken_refs/still_valid_cross").is_some());
    assert!(catalog.get_chart("broken_refs/orphan_chart").is_none());
    assert!(catalog.get_chart("broken_refs/bad_ref_chart").is_none());

    // Both unresolved references emit UnresolvedSongReference diagnostics
    assert!(catalog.diagnostics().iter().any(|d| matches!(
        d,
        PackageDiagnostic::UnresolvedSongReference { chart_id, song_ref }
        if chart_id.as_canonical() == "broken_refs/orphan_chart"
            && song_ref == "missing_pkg/missing_song"
    )));
    assert!(catalog.diagnostics().iter().any(|d| matches!(
        d,
        PackageDiagnostic::UnresolvedSongReference { chart_id, song_ref }
        if chart_id.as_canonical() == "broken_refs/bad_ref_chart"
            && song_ref == "too/many/slashes"
    )));
}

#[test]
fn test_path_traversal_and_absolute_paths_rejected() {
    let tmp = TempDir::new().unwrap();
    let pkg_dir = tmp.path().join("unsafe_paths_pkg");

    write_file(&pkg_dir.join("safe.wav"), b"RIFF");
    write_file(
        &pkg_dir.join("safe.json"),
        make_chart_json("4K", "Normal", 4, "SafeMapper"),
    );
    write_file(
        &pkg_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "unsafe_pkg"

[[songs]]
id = "traversal_audio"
title = "Bad Audio Traversal"
artist = "Bad"
audio = "../outside.wav"

[[songs]]
id = "abs_audio"
title = "Bad Audio Absolute"
artist = "Bad"
audio = "/abs/path.wav"

[[songs]]
id = "traversal_jacket"
title = "Bad Jacket Traversal"
artist = "Bad"
audio = "safe.wav"
jacket = "../secret.png"

[[songs]]
id = "safe_song"
title = "Safe Song"
artist = "Good"
audio = "safe.wav"

[[charts]]
id = "traversal_chart"
song = "safe_song"
file = "../outside_chart.json"

[[charts]]
id = "abs_chart"
song = "safe_song"
file = "/abs/chart.json"

[[charts]]
id = "traversal_chart_jacket"
song = "safe_song"
file = "safe.json"
jacket = "../../cover.png"

[[charts]]
id = "safe_chart"
song = "safe_song"
file = "safe.json"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());

    // Only the safe song and safe chart are registered
    assert_eq!(catalog.songs().count(), 1);
    assert_eq!(catalog.charts().count(), 1);
    assert!(catalog.get_song("unsafe_pkg/safe_song").is_some());
    assert!(catalog.get_chart("unsafe_pkg/safe_chart").is_some());

    // Verify InvalidSongEntry diagnostics for all 3 unsafe songs
    for expected_song_id in ["traversal_audio", "abs_audio", "traversal_jacket"] {
        assert!(
            catalog.diagnostics().iter().any(|d| matches!(
                d,
                PackageDiagnostic::InvalidSongEntry { package_id, song_id, .. }
                if package_id == "unsafe_pkg" && song_id == expected_song_id
            )),
            "Expected InvalidSongEntry for {expected_song_id}, diagnostics: {:?}",
            catalog.diagnostics()
        );
    }

    // Verify InvalidChartEntry diagnostics for all 3 unsafe charts
    for expected_chart_id in ["traversal_chart", "abs_chart", "traversal_chart_jacket"] {
        assert!(
            catalog.diagnostics().iter().any(|d| matches!(
                d,
                PackageDiagnostic::InvalidChartEntry { package_id, chart_id, .. }
                if package_id == "unsafe_pkg" && chart_id == expected_chart_id
            )),
            "Expected InvalidChartEntry for {expected_chart_id}, diagnostics: {:?}",
            catalog.diagnostics()
        );
    }
}

#[test]
fn test_duplicate_ids_invalid_segments_and_malformed_manifest_diagnostics() {
    let tmp = TempDir::new().unwrap();

    // 1. Malformed package.toml
    let malformed_dir = tmp.path().join("01_malformed");
    write_file(
        &malformed_dir.join(PACKAGE_MANIFEST_FILENAME),
        "[package\nid = \"broken_toml",
    );

    // 2. Invalid package IDs (space, slash, dot-dot)
    for (dir_name, bad_pkg_id) in [
        ("02_bad_pkg_space", "bad pkg"),
        ("03_bad_pkg_slash", "bad/pkg"),
        ("04_bad_pkg_dotdot", ".."),
    ] {
        let dir = tmp.path().join(dir_name);
        write_file(
            &dir.join(PACKAGE_MANIFEST_FILENAME),
            format!("[package]\nid = \"{bad_pkg_id}\"\n"),
        );
    }

    // 3. First valid package with duplicate song ID, duplicate chart ID, invalid song/chart IDs,
    //    and a missing chart file
    let first_dup_dir = tmp.path().join("05_dup_first");
    write_file(&first_dup_dir.join("audio.wav"), b"RIFF");
    write_file(
        &first_dup_dir.join("chart.json"),
        make_chart_json("4K", "Normal", 5, "Mapper"),
    );
    write_file(
        &first_dup_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "dup_pkg"

[[songs]]
id = "s1"
title = "First Song"
artist = "Artist"
audio = "audio.wav"

[[songs]]
id = "s1"
title = "Duplicate Song"
artist = "Artist"
audio = "audio.wav"

[[songs]]
id = "bad song"
title = "Invalid Space ID"
artist = "Artist"
audio = "audio.wav"

[[songs]]
id = ".."
title = "Invalid DotDot ID"
artist = "Artist"
audio = "audio.wav"

[[charts]]
id = "c1"
song = "s1"
file = "chart.json"

[[charts]]
id = "c1"
song = "s1"
file = "chart.json"

[[charts]]
id = "bad/chart"
song = "s1"
file = "chart.json"

[[charts]]
id = ".."
song = "s1"
file = "chart.json"

[[charts]]
id = "missing_file_chart"
song = "s1"
file = "does_not_exist.json"
"#,
    );

    // 4. Second package with the same package ID ("dup_pkg")
    let second_dup_dir = tmp.path().join("06_dup_second");
    write_file(
        &second_dup_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "dup_pkg"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());

    // Valid content from the first "dup_pkg" still loaded
    assert_eq!(catalog.packages().count(), 1);
    assert!(catalog.get_song("dup_pkg/s1").is_some());
    assert!(catalog.get_chart("dup_pkg/c1").is_some());

    let diags = catalog.diagnostics();

    // Malformed manifest
    assert!(
        diags
            .iter()
            .any(|d| matches!(d, PackageDiagnostic::ManifestParseError { .. })),
        "Expected ManifestParseError, got: {diags:?}"
    );

    // Invalid package IDs
    for bad_id in ["bad pkg", "bad/pkg", ".."] {
        assert!(
            diags.iter().any(|d| matches!(
                d,
                PackageDiagnostic::InvalidPackageId { package_id, .. } if package_id == bad_id
            )),
            "Expected InvalidPackageId for '{bad_id}', got: {diags:?}"
        );
    }

    // Duplicate package ID
    assert!(
        diags.iter().any(|d| matches!(
            d,
            PackageDiagnostic::DuplicatePackageId { package_id, .. } if package_id == "dup_pkg"
        )),
        "Expected DuplicatePackageId, got: {diags:?}"
    );

    // Duplicate song ID
    assert!(
        diags.iter().any(|d| matches!(
            d,
            PackageDiagnostic::DuplicateSongId { song_id } if song_id.as_canonical() == "dup_pkg/s1"
        )),
        "Expected DuplicateSongId, got: {diags:?}"
    );

    // Invalid song IDs
    for bad_song_id in ["bad song", ".."] {
        assert!(
            diags.iter().any(|d| matches!(
                d,
                PackageDiagnostic::InvalidSongEntry { song_id, .. } if song_id == bad_song_id
            )),
            "Expected InvalidSongEntry for '{bad_song_id}', got: {diags:?}"
        );
    }

    // Duplicate chart ID
    assert!(
        diags.iter().any(|d| matches!(
            d,
            PackageDiagnostic::DuplicateChartId { chart_id } if chart_id.as_canonical() == "dup_pkg/c1"
        )),
        "Expected DuplicateChartId, got: {diags:?}"
    );

    // Invalid chart IDs
    for bad_chart_id in ["bad/chart", ".."] {
        assert!(
            diags.iter().any(|d| matches!(
                d,
                PackageDiagnostic::InvalidChartEntry { chart_id, .. } if chart_id == bad_chart_id
            )),
            "Expected InvalidChartEntry for '{bad_chart_id}', got: {diags:?}"
        );
    }

    // Missing chart JSON file
    assert!(
        diags.iter().any(|d| matches!(
            d,
            PackageDiagnostic::ChartLoadError { chart_id, .. }
            if chart_id.as_canonical() == "dup_pkg/missing_file_chart"
        )),
        "Expected ChartLoadError, got: {diags:?}"
    );
}

#[test]
fn test_directories_without_package_toml_are_cleanly_ignored() {
    let tmp = TempDir::new().unwrap();

    // Stray file in root
    write_file(&tmp.path().join("README.txt"), b"not a package");

    // Empty subdirectory
    fs::create_dir_all(tmp.path().join("empty_dir")).unwrap();

    // Legacy-looking directory without package.toml
    let no_manifest = tmp.path().join("legacy_folder");
    write_file(&no_manifest.join("audio.wav"), b"RIFF");
    write_file(
        &no_manifest.join("chart.json"),
        make_chart_json("4K", "Normal", 5, "Legacy"),
    );

    // One valid package
    let valid_dir = tmp.path().join("real_package");
    write_file(&valid_dir.join("audio.wav"), b"RIFF");
    write_file(
        &valid_dir.join("chart.json"),
        make_chart_json("4K", "Normal", 5, "Real"),
    );
    write_file(
        &valid_dir.join(PACKAGE_MANIFEST_FILENAME),
        r#"
[package]
id = "real_pkg"

[[songs]]
id = "real_song"
title = "Real Song"
artist = "Real Artist"
audio = "audio.wav"

[[charts]]
id = "real_chart"
song = "real_song"
file = "chart.json"
"#,
    );

    let catalog = PackageCatalog::scan_directory(tmp.path());
    assert!(
        catalog.diagnostics().is_empty(),
        "Directories without package.toml should emit no diagnostics, got: {:?}",
        catalog.diagnostics()
    );
    assert_eq!(catalog.packages().count(), 1);
    assert_eq!(catalog.songs().count(), 1);
    assert_eq!(catalog.charts().count(), 1);
    assert!(catalog.get_chart("real_pkg/real_chart").is_some());
}

// =============================================================================
// 7. Built-in assets/songs/ verification
// =============================================================================

#[test]
fn test_builtin_assets_songs_catalog_and_router() {
    let songs_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/songs");
    assert!(
        songs_root.is_dir(),
        "Built-in assets/songs directory must exist at {:?}",
        songs_root
    );

    let catalog = LibraryScanner::scan_catalog(&songs_root);
    assert!(
        catalog.diagnostics().is_empty(),
        "Built-in assets/songs/ produced unexpected diagnostics: {:?}",
        catalog.diagnostics()
    );

    // Verify expected built-in songs
    for song_ref in ["sample_song/cyber_groove", "wedding_march/wedding_march"] {
        let song = catalog
            .get_song(song_ref)
            .unwrap_or_else(|| panic!("Missing built-in song '{song_ref}'"));
        assert!(
            song.audio_path.is_file(),
            "Audio file for '{song_ref}' must exist at {:?}",
            song.audio_path
        );
        if let Some(ref jacket) = song.jacket_path {
            assert!(
                jacket.is_file(),
                "Jacket file for '{song_ref}' must exist at {:?}",
                jacket
            );
        }
    }

    // Verify expected built-in charts
    let expected_charts = [
        ("sample_song/4k_normal", "sample_song/cyber_groove", "4K"),
        ("sample_song/7k_expert", "sample_song/cyber_groove", "7K"),
        (
            "wedding_march/4k_normal",
            "wedding_march/wedding_march",
            "4K",
        ),
    ];

    for (chart_ref, expected_song_ref, expected_mode) in expected_charts {
        let chart = catalog
            .get_chart(chart_ref)
            .unwrap_or_else(|| panic!("Missing built-in chart '{chart_ref}'"));
        assert_eq!(chart.song_id.as_canonical(), expected_song_ref);
        assert_eq!(chart.chart.metadata.mode, expected_mode);
        assert!(
            chart.chart_path.is_file(),
            "Chart file for '{chart_ref}' must exist at {:?}",
            chart.chart_path
        );
        assert!(
            chart.audio_path.is_file(),
            "Audio file for '{chart_ref}' must exist at {:?}",
            chart.audio_path
        );
        assert!(
            chart.jacket_path.is_file(),
            "Jacket file for '{chart_ref}' must exist at {:?}",
            chart.jacket_path
        );
    }

    assert_eq!(catalog.charts_for_song("sample_song/cyber_groove").len(), 2);
    assert_eq!(
        catalog.charts_for_song("wedding_march/wedding_march").len(),
        1
    );

    // Verify LibraryScanner & AppRouter end-to-end against assets/songs/
    let entries = LibraryScanner::scan_directory(&songs_root);
    assert_eq!(entries.len(), 3);

    let router = AppRouter::new(&songs_root);
    assert!(router.catalog.diagnostics().is_empty());
    assert_eq!(router.songs.len(), 3);
    assert!(router.get_song("sample_song/cyber_groove").is_some());
    assert!(router.get_song("wedding_march/wedding_march").is_some());
    assert!(router.get_chart("sample_song/4k_normal").is_some());
    assert!(router.get_chart("sample_song/7k_expert").is_some());
    assert!(router.get_chart("wedding_march/4k_normal").is_some());

    // Direct EditorState::load_from_file on a metadata-free chart JSON resolves package.toml
    let direct_7k = emmg::EditorState::load_from_file(&songs_root.join("sample_song/chart_7k.json"))
        .expect("Loading metadata-free 7K chart should resolve metadata from package.toml");
    assert_eq!(direct_7k.chart.metadata.title, "Cyber Groove");
    assert_eq!(direct_7k.chart.metadata.mode, "7K");
    assert_eq!(
        direct_7k.audio_path,
        Some(songs_root.join("sample_song/audio.wav"))
    );
}
