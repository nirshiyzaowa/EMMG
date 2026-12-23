//! Even More Music Games (EMMG) - Application Binary Entry Point.

use log::{error, info};
use std::path::{Path, PathBuf};

use emmg::audio::buffer::AudioBuffer;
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

    // Locate assets directory
    let assets_dir = find_assets_dir();
    let songs_dir = assets_dir.join("songs");

    info!("Assets directory: {:?}", assets_dir);
    info!("Songs directory: {:?}", songs_dir);

    if is_headless {
        info!("Running in headless verification mode...");
        let verify_result = run_headless_verification(&assets_dir, &songs_dir);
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

fn find_assets_dir() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let candidates = [cwd.join("assets"), cwd.join("../assets")];

    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    // Default fallback
    cwd.join("assets")
}

fn run_headless_verification(assets_dir: &Path, songs_dir: &Path) -> bool {
    let mut all_ok = true;

    println!("--- EMMG Headless Asset Verification ---");

    // 1. Check hitsound assets
    let hitsounds = ["tap.wav", "hold_tick.wav", "clap.wav"];
    for hs in &hitsounds {
        let path = assets_dir.join("sounds").join(hs);
        if path.exists() {
            match emmg::audio::decoders::AudioDecoderDispatcher::decode_file(&path) {
                Ok(decoded) => match AudioBuffer::from_decoded(decoded) {
                    Ok(buf) => {
                        println!(
                            " [OK] Hitsound '{}' loaded ({} samples, {:.1}ms)",
                            hs,
                            buf.total_frames(),
                            buf.duration_ms()
                        );
                    }
                    Err(e) => {
                        println!(" [FAIL] Hitsound '{}' buffer creation error: {}", hs, e);
                        all_ok = false;
                    }
                },
                Err(e) => {
                    println!(" [FAIL] Hitsound '{}' decode error: {}", hs, e);
                    all_ok = false;
                }
            }
        } else {
            println!(" [FAIL] Hitsound not found at {:?}", path);
            all_ok = false;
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
