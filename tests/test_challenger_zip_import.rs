//! Adversarial QA / Challenger tests for the ZIP song package importer
//! (`src/core/import.rs`, `src/ui/screens/song_select.rs`, `src/ui/app.rs`).
//!
//! Targets:
//! 1. Zip-Slip & path traversal attacks (`../`, `a/../../evil`, `/abs/path`, `\windows\abs`,
//!    `C:\evil`, `./C:\evil`, colon/ADS segments, null bytes, `__MACOSX/../../traversal`).
//! 2. Symlink entries in ZIP archives (`ZipWriter::add_symlink`) rejected with `SymlinkNotAllowed`.
//! 3. Duplicate normalized paths inside an archive (`song/audio.wav` vs `./song/audio.wav` or
//!    `song\audio.wav`) rejected cleanly with zero leftover staging directories.
//! 4. Existing `package.id` skipping under different folder names, colliding folder names with
//!    distinct `package.id` values, and duplicate `package.id` entries within the same ZIP.
//! 5. Nested packages, flat root `package.toml`, Windows backslash entry paths, malformed/unsafe
//!    `package.toml` manifests, resource limits, and mid-extraction corruption rollback leaving
//!    zero `.emmg_import_staging_*` directories or half-committed packages behind.
//! 6. End-to-end `AppRouter::import_songs_from_zips` integration across `SongSelectPlay` and
//!    `SongSelectEditor`, including partial multi-ZIP batch failure state and status banners.

mod common;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use common::chart_builder::ChartBuilder;
use emmg::core::import::{
    import_song_packages_from_zip, sanitize_zip_entry_path, ZipImportError, MAX_ARCHIVE_ENTRIES,
    MAX_MANIFEST_BYTES,
};
use emmg::core::package::PackageCatalog;
use emmg::ui::app::{AppRouter, Screen};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Asserts that no `.emmg_import_staging_*` temporary directories remain in `songs_root`.
fn assert_no_staging_dirs(songs_root: &Path) {
    if !songs_root.exists() {
        return;
    }
    let leftovers: Vec<PathBuf> = fs::read_dir(songs_root)
        .expect("read songs_root")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with(".emmg_import_staging_"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "Expected zero leftover staging directories in {}, found: {:?}",
        songs_root.display(),
        leftovers
    );
}

/// Builds a valid minimal 4K chart JSON byte vector for playable catalog scanning.
fn valid_chart_json_bytes(title: &str, bpm: f64, level: u32) -> Vec<u8> {
    let chart = ChartBuilder::new_4k(title, bpm)
        .with_difficulty("Normal", level)
        .add_tap(0, 500.0)
        .add_tap(1, 1000.0)
        .build();
    serde_json::to_vec_pretty(&chart).expect("serialize test chart JSON")
}

/// Builds a minimal valid `package.toml` string with custom asset paths.
fn make_manifest_toml(
    pkg_id: &str,
    title: &str,
    audio_rel: &str,
    chart_rel: &str,
    jacket_rel: Option<&str>,
) -> String {
    let jacket_line = match jacket_rel {
        Some(j) => format!("jacket = \"{j}\"\n"),
        None => String::new(),
    };
    format!(
        r#"[package]
id = "{pkg_id}"
name = "{title} Package"

[[songs]]
id = "main"
title = "{title}"
artist = "Challenger QA"
bpm = 150.0
audio = "{audio_rel}"
{jacket_line}
[[charts]]
id = "4k_normal"
song = "main"
file = "{chart_rel}"
difficulty_name = "Normal"
difficulty_level = 6
mode = "4K"
"#
    )
}

/// Writes a `.zip` archive from a list of `(entry_name, bytes)` tuples.
type ZipEntrySpec<'a> = (&'a str, &'a [u8]);

fn write_zip_archive(dir: &Path, file_name: &str, entries: &[ZipEntrySpec<'_>]) -> PathBuf {
    let zip_path = dir.join(file_name);
    let file = File::create(&zip_path).expect("create test zip");
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for (name, bytes) in entries {
        if name.ends_with('/') || name.ends_with('\\') {
            writer.add_directory(*name, opts).expect("add zip dir");
        } else {
            writer.start_file(*name, opts).expect("start zip file");
            writer.write_all(bytes).expect("write zip file bytes");
        }
    }

    writer.finish().expect("finish test zip");
    zip_path
}

// ============================================================================
// 1. Zip-Slip & Path Traversal Attacks
// ============================================================================

#[test]
fn test_challenger_zip_slip_and_path_traversal_vectors() {
    let malicious_paths = [
        "../evil.txt",
        "../../etc/passwd",
        "a/../../evil/package.toml",
        "song/charts/../../../outside.json",
        "/abs/path/package.toml",
        "//network/share/package.toml",
        "\\windows\\abs\\package.toml",
        "\\\\server\\share\\evil.toml",
        "C:\\evil\\package.toml",
        "C:/evil/package.toml",
        "D:relative_drive_evil.toml",
        "song/audio\0evil.wav",
        "\0package.toml",
        "__MACOSX/../../traversal",
        "__MACOSX/song/../../../evil.sh",
        "song/.DS_Store/../../evil.txt",
        "._resource/../../evil.txt",
        "Thumbs.db/../../evil.txt",
    ];

    for bad_path in malicious_paths {
        let res = sanitize_zip_entry_path(bad_path);
        assert!(
            matches!(res, Err(ZipImportError::UnsafeArchivePath { .. })),
            "Expected sanitize_zip_entry_path({bad_path:?}) to return UnsafeArchivePath, got: {res:?}"
        );
    }

    // Verify benign OS metadata paths still filter to Ok(None) when free of traversal.
    assert_eq!(
        sanitize_zip_entry_path("__MACOSX/song/._package.toml").unwrap(),
        None
    );
    assert_eq!(
        sanitize_zip_entry_path("song/.DS_Store").unwrap(),
        None
    );
    assert_eq!(
        sanitize_zip_entry_path("song/thumbs.db").unwrap(),
        None
    );

    // End-to-end archive checks: malicious entry paired alongside a valid package must abort
    // the entire import without writing outside or inside `songs_root`.
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs_root");
    let valid_manifest = make_manifest_toml("legit_pkg", "Legit", "audio.wav", "chart.json", None);
    let chart_bytes = valid_chart_json_bytes("Legit", 150.0, 5);

    for (idx, bad_entry) in [
        "../escaped_outside.txt",
        "a/../../escaped_outside.txt",
        "/tmp/emmg_zip_slip_probe_should_never_exist",
        "\\windows\\abs\\evil.dll",
        "C:\\evil\\payload.exe",
        "legit_pkg/audio\0.wav",
        "__MACOSX/../../escaped_from_macosx.txt",
    ]
    .iter()
    .enumerate()
    {
        let zip_path = write_zip_archive(
            tmp.path(),
            &format!("attack_{idx}.zip"),
            &[
                ("legit_pkg/package.toml", valid_manifest.as_bytes()),
                ("legit_pkg/audio.wav", b"RIFF_SAFE"),
                ("legit_pkg/chart.json", &chart_bytes),
                (bad_entry, b"MALICIOUS_PAYLOAD"),
            ],
        );

        let err = import_song_packages_from_zip(&zip_path, &songs_root)
            .expect_err("archive containing unsafe path must fail");
        assert!(
            matches!(err, ZipImportError::UnsafeArchivePath { .. }),
            "Expected UnsafeArchivePath for {bad_entry:?}, got: {err:?}"
        );
        assert!(
            !songs_root.join("legit_pkg").exists(),
            "Valid sibling package must not be extracted when archive fails validation"
        );
        assert!(
            !tmp.path().join("escaped_outside.txt").exists(),
            "Traversal target must never be created"
        );
        assert!(
            !tmp.path().join("escaped_from_macosx.txt").exists(),
            "__MACOSX traversal target must never be created"
        );
        assert_no_staging_dirs(&songs_root);
    }
}

#[test]
fn test_challenger_dot_slash_windows_drive_and_colon_ads_segments_rejected() {
    // Leading `./` or `.\` before a Windows drive prefix (`./C:\evil`) and colons inside
    // path segments (`file.wav:Zone.Identifier` NTFS ADS) must be rejected consistently across OSes.
    for bad_colon_path in [
        "./C:\\evil\\package.toml",
        ".\\C:\\evil\\package.toml",
        "./D:/evil/audio.wav",
        "song/C:\\evil\\audio.wav",
        "song/audio.wav:Zone.Identifier",
        "song/payload::$DATA",
    ] {
        let res = sanitize_zip_entry_path(bad_colon_path);
        assert!(
            matches!(res, Err(ZipImportError::UnsafeArchivePath { .. })),
            "Expected sanitize_zip_entry_path({bad_colon_path:?}) to return UnsafeArchivePath, got: {res:?}"
        );
    }
}

// ============================================================================
// 2. Symlink Entries Rejected with `SymlinkNotAllowed`
// ============================================================================

#[test]
fn test_challenger_zip_symlink_entries_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs");
    let manifest = make_manifest_toml("sym_pkg", "Symlink Test", "audio.wav", "chart.json", None);
    let chart_bytes = valid_chart_json_bytes("Symlink Test", 140.0, 4);

    for (idx, (link_name, link_target)) in [
        ("sym_pkg/audio.wav", "../outside_secret.wav"),
        ("sym_pkg/escape_dir", "/etc"),
        ("__MACOSX/sym_pkg/._hidden_symlink", "../../outside"),
    ]
    .iter()
    .enumerate()
    {
        let zip_path = tmp.path().join(format!("symlink_{idx}.zip"));
        let file = File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        writer
            .start_file("sym_pkg/package.toml", opts)
            .unwrap();
        writer.write_all(manifest.as_bytes()).unwrap();

        writer.start_file("sym_pkg/chart.json", opts).unwrap();
        writer.write_all(&chart_bytes).unwrap();

        writer.add_symlink(*link_name, *link_target, opts).unwrap();
        writer.finish().unwrap();

        let err = import_song_packages_from_zip(&zip_path, &songs_root)
            .expect_err("symlink entry inside ZIP must be rejected");
        assert!(
            matches!(
                &err,
                ZipImportError::SymlinkNotAllowed { entry } if entry == link_name
            ),
            "Expected SymlinkNotAllowed for {link_name:?}, got: {err:?}"
        );
        assert!(!songs_root.join("sym_pkg").exists());
        assert_no_staging_dirs(&songs_root);
    }
}

// ============================================================================
// 3. Duplicate Normalized Paths Rejected Cleanly
// ============================================================================

#[test]
fn test_challenger_duplicate_normalized_paths_rejected_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs");
    fs::create_dir_all(&songs_root).unwrap();

    let manifest = make_manifest_toml("dup_path_pkg", "DupPath", "audio.wav", "chart.json", None);
    let chart_bytes = valid_chart_json_bytes("DupPath", 130.0, 3);

    let cases: &[(&str, &[ZipEntrySpec<'_>])] = &[
        (
            "dot_slash_duplicate.zip",
            &[
                ("song/package.toml", manifest.as_bytes()),
                ("song/audio.wav", b"AUDIO_ONE"),
                ("./song/audio.wav", b"AUDIO_TWO"),
                ("song/chart.json", &chart_bytes),
            ],
        ),
        (
            "backslash_duplicate.zip",
            &[
                ("song/package.toml", manifest.as_bytes()),
                ("song/audio.wav", b"AUDIO_ONE"),
                ("song\\audio.wav", b"AUDIO_TWO"),
                ("song/chart.json", &chart_bytes),
            ],
        ),
        (
            "redundant_separators_duplicate.zip",
            &[
                ("song/package.toml", manifest.as_bytes()),
                ("song//chart.json", &chart_bytes),
                ("song/./chart.json", &chart_bytes),
                ("song/audio.wav", b"AUDIO_ONE"),
            ],
        ),
        (
            "root_manifest_duplicate.zip",
            &[
                ("package.toml", manifest.as_bytes()),
                ("./package.toml", manifest.as_bytes()),
                ("audio.wav", b"AUDIO_ONE"),
                ("chart.json", &chart_bytes),
            ],
        ),
    ];

    for (zip_name, entries) in cases {
        let zip_path = write_zip_archive(tmp.path(), zip_name, entries);
        let err = import_song_packages_from_zip(&zip_path, &songs_root)
            .expect_err("duplicate normalized path must be rejected");
        assert!(
            matches!(err, ZipImportError::ArchiveInvalid { .. }),
            "Expected ArchiveInvalid for {zip_name}, got: {err:?}"
        );
        assert_no_staging_dirs(&songs_root);
        assert_eq!(
            fs::read_dir(&songs_root).unwrap().count(),
            0,
            "songs_root must remain completely empty after failed duplicate-path archive {zip_name}"
        );
    }
}

// ============================================================================
// 4. Existing `package.id` Skipping & On-Disk Folder Collision Handling
// ============================================================================

#[test]
fn test_challenger_existing_package_id_and_folder_collision_invariants() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs");

    // 4a. Pre-populate `songs_root/original_folder` with `id = "shared_id"`.
    let orig_dir = songs_root.join("original_folder");
    fs::create_dir_all(&orig_dir).unwrap();
    let orig_manifest = make_manifest_toml("shared_id", "Original Song", "audio.wav", "chart.json", None);
    let orig_chart = valid_chart_json_bytes("Original Song", 128.0, 4);
    fs::write(orig_dir.join("package.toml"), orig_manifest.as_bytes()).unwrap();
    fs::write(orig_dir.join("audio.wav"), b"ORIGINAL_AUDIO_SENTINEL").unwrap();
    fs::write(orig_dir.join("chart.json"), &orig_chart).unwrap();

    // Import ZIP with a *different* folder name (`other_folder/`) but the same `id = "shared_id"`.
    let dup_id_manifest = make_manifest_toml("shared_id", "Tampered Clone", "audio.wav", "chart.json", None);
    let dup_id_zip = write_zip_archive(
        tmp.path(),
        "different_folder_same_id.zip",
        &[
            ("other_folder/package.toml", dup_id_manifest.as_bytes()),
            ("other_folder/audio.wav", b"OVERWRITE_ATTEMPT"),
            ("other_folder/chart.json", b"{}"),
        ],
    );

    let rep_a = import_song_packages_from_zip(&dup_id_zip, &songs_root).unwrap();
    assert_eq!(rep_a.imported_count(), 0);
    assert_eq!(rep_a.skipped_existing, vec!["shared_id".to_string()]);
    assert!(!songs_root.join("other_folder").exists());
    assert_eq!(
        fs::read(orig_dir.join("audio.wav")).unwrap(),
        b"ORIGINAL_AUDIO_SENTINEL"
    );
    assert_no_staging_dirs(&songs_root);

    // 4b. Pre-populate `songs_root/pack` with `id = "old_pkg"`, then import a ZIP whose folder
    // is ALSO `pack/` (`pack/package.toml`) with a *new* `id = "new_pkg"`.
    let existing_pack_dir = songs_root.join("pack");
    fs::create_dir_all(&existing_pack_dir).unwrap();
    let old_pkg_manifest = make_manifest_toml("old_pkg", "Old Pack", "audio.wav", "chart.json", None);
    fs::write(existing_pack_dir.join("package.toml"), old_pkg_manifest.as_bytes()).unwrap();
    fs::write(existing_pack_dir.join("audio.wav"), b"OLD_PKG_AUDIO").unwrap();
    fs::write(existing_pack_dir.join("chart.json"), &orig_chart).unwrap();

    let new_pkg_manifest = make_manifest_toml("new_pkg", "New Pack", "audio.wav", "chart.json", None);
    let new_pkg_chart = valid_chart_json_bytes("New Pack", 160.0, 8);
    let colliding_folder_zip = write_zip_archive(
        tmp.path(),
        "colliding_folder.zip",
        &[
            ("pack/package.toml", new_pkg_manifest.as_bytes()),
            ("pack/audio.wav", b"NEW_PKG_AUDIO"),
            ("pack/chart.json", &new_pkg_chart),
        ],
    );

    let rep_b = import_song_packages_from_zip(&colliding_folder_zip, &songs_root).unwrap();
    assert_eq!(rep_b.imported_count(), 1);
    assert_eq!(rep_b.skipped_count(), 0);
    assert_eq!(rep_b.imported[0].package_id, "new_pkg");
    assert_eq!(rep_b.imported[0].dest_dir, songs_root.join("new_pkg"));
    assert_eq!(
        fs::read(existing_pack_dir.join("audio.wav")).unwrap(),
        b"OLD_PKG_AUDIO",
        "Existing songs_root/pack directory must not be overwritten"
    );
    assert_eq!(
        fs::read(songs_root.join("new_pkg/audio.wav")).unwrap(),
        b"NEW_PKG_AUDIO"
    );

    // Secondary collision: both `songs_root/pack` AND `songs_root/third_pkg` already exist under
    // different package IDs when importing `pack/package.toml` with `id = "third_pkg"`.
    let blocker_dir = songs_root.join("third_pkg");
    fs::create_dir_all(&blocker_dir).unwrap();
    let blocker_manifest = make_manifest_toml("blocker_id", "Blocker", "audio.wav", "chart.json", None);
    fs::write(blocker_dir.join("package.toml"), blocker_manifest.as_bytes()).unwrap();
    fs::write(blocker_dir.join("audio.wav"), b"BLOCKER_AUDIO").unwrap();
    fs::write(blocker_dir.join("chart.json"), &orig_chart).unwrap();

    let third_manifest = make_manifest_toml("third_pkg", "Third", "audio.wav", "chart.json", None);
    let double_collide_zip = write_zip_archive(
        tmp.path(),
        "double_collide.zip",
        &[
            ("pack/package.toml", third_manifest.as_bytes()),
            ("pack/audio.wav", b"THIRD_AUDIO"),
            ("pack/chart.json", &new_pkg_chart),
        ],
    );
    let rep_b2 = import_song_packages_from_zip(&double_collide_zip, &songs_root).unwrap();
    assert_eq!(rep_b2.imported_count(), 1);
    assert_eq!(rep_b2.imported[0].dest_dir, songs_root.join("third_pkg_1"));
    assert_eq!(
        fs::read(blocker_dir.join("audio.wav")).unwrap(),
        b"BLOCKER_AUDIO"
    );

    // 4c. Duplicate `package.id` appearing twice inside the *same* multi-package ZIP.
    let twin_first = make_manifest_toml("twin_pkg", "Twin First", "audio.wav", "chart.json", None);
    let twin_second = make_manifest_toml("twin_pkg", "Twin Second", "audio.wav", "chart.json", None);
    let twin_zip = write_zip_archive(
        tmp.path(),
        "same_zip_duplicate_id.zip",
        &[
            ("a_first/package.toml", twin_first.as_bytes()),
            ("a_first/audio.wav", b"FIRST_WINS"),
            ("a_first/chart.json", &orig_chart),
            ("b_second/package.toml", twin_second.as_bytes()),
            ("b_second/audio.wav", b"SECOND_SKIPPED"),
            ("b_second/chart.json", &new_pkg_chart),
        ],
    );

    let rep_c = import_song_packages_from_zip(&twin_zip, &songs_root).unwrap();
    assert_eq!(rep_c.imported_count(), 1);
    assert_eq!(rep_c.imported[0].package_id, "twin_pkg");
    assert_eq!(rep_c.imported[0].dest_dir, songs_root.join("a_first"));
    assert_eq!(rep_c.skipped_existing, vec!["twin_pkg".to_string()]);
    assert!(!songs_root.join("b_second").exists());
    assert_eq!(
        fs::read(songs_root.join("a_first/audio.wav")).unwrap(),
        b"FIRST_WINS"
    );
    assert_no_staging_dirs(&songs_root);
}

// ============================================================================
// 5. Nested Packages, Flat Root, Backslash Paths, Malformed Manifests & Rollback
// ============================================================================

#[test]
fn test_challenger_nested_flat_backslash_and_malformed_manifests_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs");

    // 5a. Nested packages (`outer/package.toml` and `outer/inner/package.toml`).
    let outer_manifest = make_manifest_toml("outer_pkg", "Outer Song", "audio.wav", "chart.json", None);
    let inner_manifest = make_manifest_toml("inner_pkg", "Inner Song", "audio.wav", "chart.json", None);
    let outer_chart = valid_chart_json_bytes("Outer Song", 135.0, 5);
    let inner_chart = valid_chart_json_bytes("Inner Song", 175.0, 9);

    let nested_zip = write_zip_archive(
        tmp.path(),
        "nested.zip",
        &[
            ("outer/package.toml", outer_manifest.as_bytes()),
            ("outer/audio.wav", b"OUTER_AUDIO"),
            ("outer/chart.json", &outer_chart),
            ("outer/inner/package.toml", inner_manifest.as_bytes()),
            ("outer/inner/audio.wav", b"INNER_AUDIO"),
            ("outer/inner/chart.json", &inner_chart),
        ],
    );

    let rep_nested = import_song_packages_from_zip(&nested_zip, &songs_root).unwrap();
    assert_eq!(rep_nested.imported_count(), 2);
    assert!(songs_root.join("outer/package.toml").is_file());
    assert!(songs_root.join("inner/package.toml").is_file());
    assert!(
        !songs_root.join("outer/inner").exists(),
        "Inner package files must belong exclusively to the inner package, not duplicated inside outer"
    );
    assert_eq!(
        fs::read(songs_root.join("outer/audio.wav")).unwrap(),
        b"OUTER_AUDIO"
    );
    assert_eq!(
        fs::read(songs_root.join("inner/audio.wav")).unwrap(),
        b"INNER_AUDIO"
    );

    // 5b. Flat root `package.toml` with dot-prefixed package.id AND Windows backslash ZIP entries.
    let flat_manifest = make_manifest_toml(".dot_flat_pkg", "Dot Flat", "audio.wav", "chart.json", None);
    let flat_chart = valid_chart_json_bytes("Dot Flat", 120.0, 2);
    let flat_zip = write_zip_archive(
        tmp.path(),
        "flat_dot.zip",
        &[
            ("package.toml", flat_manifest.as_bytes()),
            ("audio.wav", b"FLAT_AUDIO"),
            ("chart.json", &flat_chart),
        ],
    );
    let rep_flat = import_song_packages_from_zip(&flat_zip, &songs_root).unwrap();
    assert_eq!(rep_flat.imported_count(), 1);
    assert_eq!(
        rep_flat.imported[0].dest_dir,
        songs_root.join("pkg_dot_flat_pkg"),
        "Dot-prefixed package IDs at flat root must not create hidden directories"
    );

    let win_manifest = make_manifest_toml(
        "win_backslash_pkg",
        "Windows Archive",
        "sub/audio.wav",
        "charts/4k.json",
        None,
    );
    let win_chart = valid_chart_json_bytes("Windows Archive", 145.0, 6);
    let win_zip = write_zip_archive(
        tmp.path(),
        "windows_paths.zip",
        &[
            ("win_dir\\", b""),
            ("win_dir\\package.toml", win_manifest.as_bytes()),
            ("win_dir\\sub\\audio.wav", b"WIN_AUDIO"),
            ("win_dir\\charts\\4k.json", &win_chart),
        ],
    );
    let rep_win = import_song_packages_from_zip(&win_zip, &songs_root).unwrap();
    assert_eq!(rep_win.imported_count(), 1);
    assert!(songs_root.join("win_dir/sub/audio.wav").is_file());
    assert!(songs_root.join("win_dir/charts/4k.json").is_file());

    let catalog = PackageCatalog::scan_directory(&songs_root);
    assert!(catalog.get_chart("outer_pkg/4k_normal").is_some());
    assert!(catalog.get_chart("inner_pkg/4k_normal").is_some());
    assert!(catalog.get_chart(".dot_flat_pkg/4k_normal").is_some());
    assert!(catalog.get_chart("win_backslash_pkg/4k_normal").is_some());
    assert_no_staging_dirs(&songs_root);

    // 5c. Malformed / unsafe `package.toml` manifests and resource limits.
    let bad_manifests: Vec<(&str, Vec<u8>)> = vec![
        ("invalid_utf8", vec![0xFF, 0xFE, 0x00, 0x81]),
        ("syntax_error", b"[package\nid = \"broken\"".to_vec()),
        (
            "bad_pkg_id",
            make_manifest_toml("../escape", "BadId", "audio.wav", "chart.json", None).into_bytes(),
        ),
        (
            "unsafe_audio_traversal",
            make_manifest_toml("bad_audio", "BadAudio", "../outside.wav", "chart.json", None)
                .into_bytes(),
        ),
        (
            "unsafe_audio_abs",
            make_manifest_toml("bad_audio_abs", "BadAudioAbs", "/etc/passwd", "chart.json", None)
                .into_bytes(),
        ),
        (
            "unsafe_chart_traversal",
            make_manifest_toml("bad_chart", "BadChart", "audio.wav", "../../evil.json", None)
                .into_bytes(),
        ),
        (
            "unsafe_jacket_backslash",
            make_manifest_toml(
                "bad_jacket",
                "BadJacket",
                "audio.wav",
                "chart.json",
                Some("..\\outside.png"),
            )
            .into_bytes(),
        ),
    ];

    for (label, manifest_bytes) in &bad_manifests {
        let bad_zip = write_zip_archive(
            tmp.path(),
            &format!("bad_manifest_{label}.zip"),
            &[
                ("good_sibling/package.toml", outer_manifest.as_bytes()),
                ("good_sibling/audio.wav", b"AUDIO"),
                ("good_sibling/chart.json", &outer_chart),
                ("bad_pkg/package.toml", manifest_bytes.as_slice()),
                ("bad_pkg/audio.wav", b"AUDIO"),
                ("bad_pkg/chart.json", &outer_chart),
            ],
        );

        let err = import_song_packages_from_zip(&bad_zip, &songs_root)
            .expect_err("malformed or unsafe manifest must be rejected");
        assert!(
            matches!(err, ZipImportError::InvalidManifest { .. }),
            "Expected InvalidManifest for {label}, got: {err:?}"
        );
        assert!(!songs_root.join("good_sibling").exists());
        assert!(!songs_root.join("bad_pkg").exists());
        assert_no_staging_dirs(&songs_root);
    }

    // Oversized manifest (> MAX_MANIFEST_BYTES) and archive entry count (> MAX_ARCHIVE_ENTRIES).
    let huge_manifest = vec![b'#'; (MAX_MANIFEST_BYTES as usize) + 64];
    let huge_manifest_zip = write_zip_archive(
        tmp.path(),
        "huge_manifest.zip",
        &[("huge/package.toml", &huge_manifest)],
    );
    assert!(matches!(
        import_song_packages_from_zip(&huge_manifest_zip, &songs_root),
        Err(ZipImportError::ResourceLimitExceeded { .. })
    ));
    assert_no_staging_dirs(&songs_root);

    let too_many_zip = tmp.path().join("too_many_entries.zip");
    {
        let f = File::create(&too_many_zip).unwrap();
        let mut writer = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for i in 0..=(MAX_ARCHIVE_ENTRIES) {
            writer
                .start_file(format!("spam/file_{i}.txt"), opts)
                .unwrap();
        }
        writer.finish().unwrap();
    }
    assert!(matches!(
        import_song_packages_from_zip(&too_many_zip, &songs_root),
        Err(ZipImportError::ResourceLimitExceeded { .. })
    ));
    assert_no_staging_dirs(&songs_root);
}

#[test]
fn test_challenger_mid_extraction_corruption_rolls_back_entire_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("songs_atomic");

    let m1 = make_manifest_toml("atomic_first", "Atomic First", "audio.wav", "chart.json", None);
    let m2 = make_manifest_toml("atomic_second", "Atomic Second", "audio.wav", "chart.json", None);
    let c1 = valid_chart_json_bytes("Atomic First", 140.0, 5);
    let c2 = valid_chart_json_bytes("Atomic Second", 150.0, 6);

    // Distinct marker payload in `b_second/audio.wav` stored uncompressed so we can corrupt
    // a byte inside its payload (triggering a CRC32 failure during Pass 2 extraction of pkg 2)
    // while keeping the ZIP central directory and both `package.toml` manifests 100% valid in Pass 1.
    let marker_payload = b"SECOND_PACKAGE_UNIQUE_AUDIO_PAYLOAD_FOR_CRC_CORRUPTION_TEST";
    let zip_path = tmp.path().join("corrupt_second_pkg.zip");
    {
        let f = File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(f);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        writer.start_file("a_first/package.toml", stored).unwrap();
        writer.write_all(m1.as_bytes()).unwrap();
        writer.start_file("a_first/audio.wav", stored).unwrap();
        writer.write_all(b"FIRST_PACKAGE_VALID_AUDIO").unwrap();
        writer.start_file("a_first/chart.json", stored).unwrap();
        writer.write_all(&c1).unwrap();

        writer.start_file("b_second/package.toml", stored).unwrap();
        writer.write_all(m2.as_bytes()).unwrap();
        writer.start_file("b_second/audio.wav", stored).unwrap();
        writer.write_all(marker_payload).unwrap();
        writer.start_file("b_second/chart.json", stored).unwrap();
        writer.write_all(&c2).unwrap();

        writer.finish().unwrap();
    }

    // Flip one byte inside `marker_payload` in the raw ZIP file to cause a CRC32 mismatch in Pass 2.
    let mut raw_zip = fs::read(&zip_path).unwrap();
    let pos = raw_zip
        .windows(marker_payload.len())
        .position(|w| w == marker_payload)
        .expect("locate stored audio payload in zip");
    raw_zip[pos + 4] ^= 0xFF;
    fs::write(&zip_path, &raw_zip).unwrap();

    let err = import_song_packages_from_zip(&zip_path, &songs_root)
        .expect_err("corrupted second package payload must fail archive import");
    assert!(
        matches!(err, ZipImportError::ArchiveInvalid { .. }),
        "Expected ArchiveInvalid on CRC32 mismatch, got: {err:?}"
    );

    assert_no_staging_dirs(&songs_root);
    assert!(
        !songs_root.join("a_first").exists(),
        "First package must be rolled back (or staged until full archive validation) when a later package in the same ZIP fails extraction"
    );
}

// ============================================================================
// 6. End-to-End `AppRouter::import_songs_from_zips` Across Play & Editor Screens
// ============================================================================

#[test]
fn test_challenger_app_router_end_to_end_play_and_editor_partial_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let songs_root = tmp.path().join("router_songs");

    let mut router = AppRouter::new(&songs_root);
    router.goto_song_select_play();
    assert!(router.songs.is_empty());

    // Build 3 valid ZIPs and 1 invalid ZIP.
    let zip_alpha = write_zip_archive(
        tmp.path(),
        "alpha.zip",
        &[
            (
                "alpha/package.toml",
                make_manifest_toml("pkg_alpha", "Alpha Track", "audio.wav", "chart.json", None)
                    .as_bytes(),
            ),
            ("alpha/audio.wav", b"RIFF_ALPHA"),
            ("alpha/chart.json", &valid_chart_json_bytes("Alpha Track", 140.0, 5)),
        ],
    );
    let zip_bravo = write_zip_archive(
        tmp.path(),
        "bravo.zip",
        &[
            (
                "bravo/package.toml",
                make_manifest_toml("pkg_bravo", "Bravo Track", "audio.wav", "chart.json", None)
                    .as_bytes(),
            ),
            ("bravo/audio.wav", b"RIFF_BRAVO"),
            ("bravo/chart.json", &valid_chart_json_bytes("Bravo Track", 155.0, 7)),
        ],
    );
    let zip_charlie = write_zip_archive(
        tmp.path(),
        "charlie.zip",
        &[
            (
                "charlie/package.toml",
                make_manifest_toml("pkg_charlie", "Charlie Track", "audio.wav", "chart.json", None)
                    .as_bytes(),
            ),
            ("charlie/audio.wav", b"RIFF_CHARLIE"),
            (
                "charlie/chart.json",
                &valid_chart_json_bytes("Charlie Track", 170.0, 9),
            ),
        ],
    );
    let zip_malicious = write_zip_archive(
        tmp.path(),
        "malicious.zip",
        &[("../evil/package.toml", b"[package]\nid = \"evil\"\n")],
    );

    // Step 1: Import `alpha.zip` while on `SongSelectPlay`.
    let rep1 = router
        .import_songs_from_zip(&zip_alpha)
        .expect("import alpha on SongSelectPlay");
    assert_eq!(rep1.imported_count(), 1);
    assert_eq!(router.songs.len(), 1);
    match &router.current_screen {
        Screen::SongSelectPlay(screen) => {
            assert_eq!(screen.songs.len(), 1);
            assert_eq!(screen.selected_song().unwrap().package_id, "pkg_alpha");
            assert_eq!(
                screen.import_status,
                Some(("Imported 1 package(s)".to_string(), false))
            );
        }
        _ => panic!("Expected Screen::SongSelectPlay"),
    }

    // Step 2: Re-import `alpha.zip` on `SongSelectPlay` -> skipped banner, non-error, selection kept.
    let rep_dup = router
        .import_songs_from_zips(std::slice::from_ref(&zip_alpha))
        .expect("re-import duplicate alpha");
    assert_eq!(rep_dup.imported_count(), 0);
    assert_eq!(rep_dup.skipped_count(), 1);
    if let Screen::SongSelectPlay(ref screen) = router.current_screen {
        assert_eq!(screen.songs.len(), 1);
        assert_eq!(screen.selected_song().unwrap().package_id, "pkg_alpha");
        assert_eq!(
            screen.import_status,
            Some(("Skipped 1 existing package(s)".to_string(), false))
        );
    }

    // Step 3: Pure failure on `SongSelectPlay` -> error banner, existing songs & selection preserved.
    let err_only = router
        .import_songs_from_zips(std::slice::from_ref(&zip_malicious))
        .expect_err("malicious zip must fail");
    assert!(matches!(err_only, ZipImportError::UnsafeArchivePath { .. }));
    if let Screen::SongSelectPlay(ref screen) = router.current_screen {
        assert_eq!(screen.songs.len(), 1);
        assert_eq!(screen.selected_song().unwrap().package_id, "pkg_alpha");
        let (msg, is_err) = screen.import_status.as_ref().expect("error status set");
        assert!(*is_err);
        assert!(
            msg.starts_with("Import failed:"),
            "Expected pure failure banner, got: {msg}"
        );
    }

    // Step 4: Navigate to `SongSelectEditor` and run a partial-failure multi-ZIP batch:
    // `[zip_bravo (succeeds), zip_malicious (fails), zip_charlie (not reached)]`.
    router.goto_song_select_editor();
    let batch_err = router
        .import_songs_from_zips(&[
            zip_bravo.clone(),
            zip_malicious.clone(),
            zip_charlie.clone(),
        ])
        .expect_err("partial batch with failing second zip must return Err");
    assert!(matches!(batch_err, ZipImportError::UnsafeArchivePath { .. }));

    // `pkg_bravo` from the first ZIP MUST still be refreshed into `router.songs` and `SongSelectEditor`!
    assert_eq!(router.songs.len(), 2);
    assert!(router.get_chart("pkg_bravo/4k_normal").is_some());
    assert!(
        router.get_chart("pkg_charlie/4k_normal").is_none(),
        "ZIPs after the first failing archive in a batch must not be processed"
    );

    match &router.current_screen {
        Screen::SongSelectEditor(screen) => {
            assert_eq!(screen.songs.len(), 2);
            assert_eq!(
                screen.selected_song().unwrap().package_id,
                "pkg_bravo",
                "SongSelectEditor must focus the newly imported package from the partial batch"
            );
            let (msg, is_err) = screen
                .import_status
                .as_ref()
                .expect("partial batch error banner set");
            assert!(*is_err, "Partial batch failure must flag is_error = true");
            assert!(
                msg.contains("Imported 1 package(s)") && msg.contains("error:"),
                "Expected partial import + error summary in banner, got: {msg}"
            );
        }
        _ => panic!("Expected Screen::SongSelectEditor"),
    }

    assert_no_staging_dirs(&songs_root);
}
