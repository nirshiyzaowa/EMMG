//! Even More Music Games (EMMG) - Application Binary Entry Point.

use log::{error, info};
use std::path::{Path, PathBuf};

use emmg::audio::buffer::AudioBuffer;
use emmg::audio::hitsounds::{decode_embedded_hitsound, EMBEDDED_HITSOUNDS};
use emmg::core::package::PackageCatalog;
use emmg::ui::app::{run_app, run_app_with_editor};

fn main() {
    // Initialize logging
    if std::env::var("RUST_LOG").is_err() {
        std::env::set_var("RUST_LOG", "info");
    }
    env_logger::init();

    info!(
        "Starting Even More Music Games (EMMG) v{}",
        env!("CARGO_PKG_VERSION")
    );

    let args: Vec<String> = std::env::args().collect();
    let is_headless = args
        .iter()
        .any(|arg| arg == "--headless" || arg == "--verify" || arg == "--test-assets");

    // Locate songs directory (.app bundle uses ~/Documents/EMMG/songs; otherwise cwd/assets/songs)
    let exe_path = std::env::current_exe().ok();
    let home_dir = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let (songs_dir, from_app_bundle) =
        resolve_songs_dir(exe_path.as_deref(), home_dir.as_deref(), &cwd);

    if from_app_bundle {
        if let Err(err) = std::fs::create_dir_all(&songs_dir) {
            log::warn!(
                "Failed to create songs directory {:?}: {}",
                songs_dir,
                err
            );
        }
    }

    info!("Songs directory: {:?}", songs_dir);

    if is_headless {
        info!("Running in headless verification mode...");
        let verify_result = run_headless_verification(&songs_dir);
        if verify_result {
            info!("Headless asset verification PASSED!");
            std::process::exit(0);
        } else {
            error!("Headless asset verification FAILED!");
            std::process::exit(1);
        }
    }

    // Normal application launch
    info!("Scanning song packages in {:?}...", songs_dir);
    let catalog = PackageCatalog::scan_directory(&songs_dir);
    info!(
        "Discovered {} package(s), {} song(s), {} chart(s) in {:?}.",
        catalog.packages().count(),
        catalog.songs().count(),
        catalog.charts().count(),
        songs_dir
    );
    for diag in catalog.diagnostics() {
        log::warn!("Package diagnostic: {:?}", diag);
    }

    info!("Even More Music Games (EMMG) ready.");

    // Optional direct DAW editor launch (`--editor [pkg_id/chart_id | chart_json_path]`)
    let initial_editor_chart = if let Some(pos) = args.iter().position(|arg| arg == "--editor") {
        let explicit_arg = args.get(pos + 1).filter(|next| !next.starts_with('-'));
        let resolved_path = match explicit_arg {
            Some(arg) => {
                if let Some(chart) = catalog.get_chart(arg) {
                    chart.chart_path.clone()
                } else {
                    PathBuf::from(arg)
                }
            }
            None => catalog
                .get_chart("sample_song/4k_normal")
                .map(|c| c.chart_path.clone())
                .unwrap_or_else(|| songs_dir.join("sample_song/chart_4k.json")),
        };
        Some(resolved_path)
    } else {
        None
    };

    // Launch GPUI native application window
    if let Some(chart_path) = initial_editor_chart {
        info!("Launching directly into DAW editor with {:?}", chart_path);
        run_app_with_editor(songs_dir, Some(chart_path));
    } else {
        run_app(songs_dir);
    }
}

/// Returns `true` if `exe_path` resides inside a macOS `.app` bundle
/// (`<AppName>.app/Contents/MacOS/<binary>`).
fn is_launched_from_macos_app_bundle(exe_path: &Path) -> bool {
    let macos_dir = match exe_path.parent() {
        Some(p) if p.file_name().and_then(|n| n.to_str()) == Some("MacOS") => p,
        _ => return false,
    };
    let contents_dir = match macos_dir.parent() {
        Some(p) if p.file_name().and_then(|n| n.to_str()) == Some("Contents") => p,
        _ => return false,
    };
    match contents_dir.parent() {
        Some(bundle_dir) => bundle_dir
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app")),
        None => false,
    }
}

/// Returns the default external songs directory for the macOS `.app` bundle
/// (`~/Documents/EMMG/songs`).
fn macos_app_songs_dir(home_dir: &Path) -> PathBuf {
    home_dir.join("Documents").join("EMMG").join("songs")
}

/// Resolves the songs directory and whether the process was launched from a macOS `.app` bundle.
///
/// When launched from a `.app` bundle, uses `~/Documents/EMMG/songs`.
/// Otherwise, preserves the development behavior of resolving `cwd/assets/songs`
/// (or `../assets/songs`).
fn resolve_songs_dir(
    exe_path: Option<&Path>,
    home_dir: Option<&Path>,
    cwd: &Path,
) -> (PathBuf, bool) {
    if let Some(exe) = exe_path {
        if is_launched_from_macos_app_bundle(exe) {
            if let Some(home) = home_dir {
                return (macos_app_songs_dir(home), true);
            }
        }
    }
    (find_assets_dir(cwd).join("songs"), false)
}

fn find_assets_dir(cwd: &Path) -> PathBuf {
    let candidates = [cwd.join("assets"), cwd.join("../assets")];

    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    // Default fallback
    cwd.join("assets")
}

fn run_headless_verification(songs_dir: &Path) -> bool {
    let mut all_ok = true;

    println!("--- EMMG Headless Asset Verification ---");

    // 1. Check embedded hitsound assets
    for &(_sound_id, hs, bytes) in EMBEDDED_HITSOUNDS {
        match decode_embedded_hitsound(bytes) {
            Ok(buf) => {
                println!(
                    " [OK] Embedded hitsound '{}' loaded ({} samples, {:.1}ms)",
                    hs,
                    buf.total_frames(),
                    buf.duration_ms()
                );
            }
            Err(e) => {
                println!(" [FAIL] Embedded hitsound '{}' error: {}", hs, e);
                all_ok = false;
            }
        }
    }

    // 2. Check song packages via PackageCatalog (`package.toml`)
    let catalog = PackageCatalog::scan_directory(songs_dir);
    if !catalog.diagnostics().is_empty() {
        for diag in catalog.diagnostics() {
            println!(" [FAIL] Package diagnostic: {:?}", diag);
        }
        all_ok = false;
    }

    if catalog.packages().count() == 0 {
        println!(" [FAIL] No valid packages with package.toml found in {:?}", songs_dir);
        all_ok = false;
    } else {
        println!(
            " [OK] Discovered {} package(s), {} song(s), {} chart(s)",
            catalog.packages().count(),
            catalog.songs().count(),
            catalog.charts().count()
        );
    }

    for song in catalog.songs() {
        if song.audio_path.exists() {
            match emmg::audio::decoders::AudioDecoderDispatcher::decode_file(&song.audio_path) {
                Ok(decoded) => match AudioBuffer::from_decoded(decoded) {
                    Ok(buf) => {
                        println!(
                            " [OK] Song '{}' audio decoded ({} samples, {:.2}s, {}Hz stereo)",
                            song.id,
                            buf.total_frames(),
                            buf.duration_ms() / 1000.0,
                            buf.sample_rate()
                        );
                    }
                    Err(e) => {
                        println!(" [FAIL] Song '{}' audio buffer error: {}", song.id, e);
                        all_ok = false;
                    }
                },
                Err(e) => {
                    println!(" [FAIL] Song '{}' audio decode error: {}", song.id, e);
                    all_ok = false;
                }
            }
        } else {
            println!(
                " [FAIL] Song '{}' audio missing at {:?}",
                song.id, song.audio_path
            );
            all_ok = false;
        }

        if let Some(ref jacket_path) = song.jacket_path {
            if jacket_path.exists() {
                match image::open(jacket_path) {
                    Ok(img) => {
                        println!(
                            " [OK] Song '{}' jacket valid ({}x{}, {:?})",
                            song.id,
                            img.width(),
                            img.height(),
                            img.color()
                        );
                    }
                    Err(e) => {
                        println!(" [FAIL] Song '{}' jacket open error: {}", song.id, e);
                        all_ok = false;
                    }
                }
            } else {
                println!(
                    " [FAIL] Song '{}' jacket missing at {:?}",
                    song.id, jacket_path
                );
                all_ok = false;
            }
        }
    }

    for chart in catalog.charts() {
        println!(
            " [OK] Chart '{}' -> song '{}' valid ({}, {} notes, BPM {})",
            chart.id,
            chart.song_id,
            chart.chart.metadata.mode,
            chart.chart.notes.len(),
            chart.chart.metadata.bpm
        );
    }

    all_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_launched_from_macos_app_bundle() {
        assert!(is_launched_from_macos_app_bundle(Path::new(
            "/Applications/EMMG.app/Contents/MacOS/emmg"
        )));
        assert!(is_launched_from_macos_app_bundle(Path::new(
            "/Users/ryo/target/release/bundle/EMMG.app/Contents/MacOS/emmg"
        )));
        assert!(!is_launched_from_macos_app_bundle(Path::new(
            "/Users/ryo/programming/EMMG/target/debug/emmg"
        )));
        assert!(!is_launched_from_macos_app_bundle(Path::new(
            "/Users/ryo/EMMG/Contents/MacOS/emmg"
        )));
        assert!(!is_launched_from_macos_app_bundle(Path::new("emmg")));
    }

    #[test]
    fn test_resolve_songs_dir_app_bundle_uses_documents() {
        let exe = Path::new("/Applications/EMMG.app/Contents/MacOS/emmg");
        let home = Path::new("/Users/tester");
        let cwd = Path::new("/");
        let (songs_dir, from_bundle) = resolve_songs_dir(Some(exe), Some(home), cwd);
        assert!(from_bundle);
        assert_eq!(songs_dir, PathBuf::from("/Users/tester/Documents/EMMG/songs"));
    }

    #[test]
    fn test_resolve_songs_dir_non_bundle_uses_cwd_assets() {
        let exe = Path::new("/Users/tester/repo/target/debug/emmg");
        let home = Path::new("/Users/tester");
        let cwd = Path::new("/Users/tester/repo");
        let (songs_dir, from_bundle) = resolve_songs_dir(Some(exe), Some(home), cwd);
        assert!(!from_bundle);
        assert_eq!(songs_dir, PathBuf::from("/Users/tester/repo/assets/songs"));
    }
}
