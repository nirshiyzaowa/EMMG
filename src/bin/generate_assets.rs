//! Asset generator for sample song and hitsounds.

use std::f32::consts::PI;
use std::fs::create_dir_all;
use std::path::Path;
use hound::{WavSpec, WavWriter};
use image::{Rgba, RgbaImage};

fn main() {
    println!("Generating sample song and hitsound assets...");

    let songs_dir = Path::new("assets/songs/sample_song");
    let sounds_dir = Path::new("assets/sounds");

    create_dir_all(songs_dir).expect("Failed to create sample_song dir");
    create_dir_all(sounds_dir).expect("Failed to create sounds dir");

    // 1. Generate audio.wav (130 BPM synthwave rhythm track, 12 seconds)
    generate_sample_audio(&songs_dir.join("audio.wav"), 12.0, 130.0);

    // 2. Generate jacket.png (512x512 cyberpunk album art)
    generate_sample_jacket(&songs_dir.join("jacket.png"));

    // 2b. Generate package.toml manifest if missing
    let manifest_path = songs_dir.join("package.toml");
    if !manifest_path.exists() {
        let default_manifest = r#"[package]
id = "sample_song"
name = "EMMG Sample Pack"
version = "1.0.0"
author = "EMMG Sound Team"

[[songs]]
id = "cyber_groove"
title = "Cyber Groove"
artist = "EMMG Sound Team"
source = "Even More Music Games Original"
bpm = 130.0
audio = "audio.wav"
jacket = "jacket.png"
preview_start_ms = 1846.15
preview_duration_ms = 7384.61

[[charts]]
id = "4k_normal"
song = "cyber_groove"
file = "chart_4k.json"
charter = "EMMG Master"
difficulty_name = "Normal"
difficulty_level = 6
mode = "4K"

[[charts]]
id = "7k_expert"
song = "cyber_groove"
file = "chart_7k.json"
charter = "EMMG Master"
difficulty_name = "Expert"
difficulty_level = 14
mode = "7K"
"#;
        std::fs::write(&manifest_path, default_manifest)
            .expect("Failed to write sample_song/package.toml");
        println!(" [OK] Generated package.toml");
    }

    // 3. Generate hitsounds
    generate_tap_hitsound(&sounds_dir.join("tap.wav"));
    generate_hold_tick_hitsound(&sounds_dir.join("hold_tick.wav"));
    generate_clap_hitsound(&sounds_dir.join("clap.wav"));

    println!("All assets generated successfully!");
}

fn generate_sample_audio(path: &Path, duration_sec: f32, bpm: f32) {
    let spec = WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = WavWriter::create(path, spec).expect("Failed to create audio.wav");
    let total_frames = (duration_sec * 44100.0) as usize;
    let beat_duration_frames = (60.0 / bpm * 44100.0) as usize;

    let mut left_samples = vec![0.0f32; total_frames];
    let mut right_samples = vec![0.0f32; total_frames];

    // Synthesize multi-track rhythm: Kick, Snare, Hi-hat, Bass, Melody
    for frame in 0..total_frames {
        let t = frame as f32 / 44100.0;
        let beat_num = frame / beat_duration_frames;
        let beat_frac = (frame % beat_duration_frames) as f32 / beat_duration_frames as f32;
        let beat_time = beat_frac * (60.0 / bpm);

        let mut sample_l = 0.0f32;
        let mut sample_r = 0.0f32;

        // 1. Kick Drum on every beat (0, 1, 2, 3)
        let kick_env = (-beat_time * 25.0).exp();
        let kick_pitch = 50.0 + 100.0 * (-beat_time * 30.0).exp();
        let kick = (2.0 * PI * kick_pitch * beat_time).sin() * kick_env * 0.7;
        sample_l += kick;
        sample_r += kick;

        // 2. Snare Drum on beats 1 and 3
        if beat_num % 2 == 1 {
            let snare_env = (-beat_time * 18.0).exp();
            let noise = ((frame * 1103515245 + 12345) & 0x7FFF) as f32 / 16384.0 - 1.0;
            let tone = (2.0 * PI * 180.0 * beat_time).sin();
            let snare = (noise * 0.7 + tone * 0.3) * snare_env * 0.5;
            sample_l += snare;
            sample_r += snare;
        }

        // 3. Hi-hat on every 8th note
        let eighth_dur = beat_duration_frames / 2;
        let eighth_frac = (frame % eighth_dur) as f32 / eighth_dur as f32;
        let eighth_time = eighth_frac * (30.0 / bpm);
        let hat_env = (-eighth_time * 60.0).exp();
        let hat_noise = ((frame * 214013 + 2531011) & 0x7FFF) as f32 / 16384.0 - 1.0;
        let hat = hat_noise * hat_env * 0.25;
        sample_l += hat * 0.9;
        sample_r += hat * 1.1;

        // 4. Bassline (Synth Bass arpeggio)
        let bass_notes = [55.0, 55.0, 65.4, 73.4, 82.4, 73.4, 65.4, 55.0];
        let note_idx = (frame / (beat_duration_frames / 2)) % bass_notes.len();
        let bass_freq = bass_notes[note_idx];
        let bass_phase = (2.0 * PI * bass_freq * t).sin();
        let bass_sub = (2.0 * PI * (bass_freq * 0.5) * t).sin();
        let bass = (bass_phase * 0.6 + bass_sub * 0.4) * 0.35;
        sample_l += bass;
        sample_r += bass;

        // 5. Synth Melody (Lead Arp in Stereo)
        let lead_notes = [220.0, 261.6, 329.6, 392.0, 440.0, 523.2, 659.2, 523.2];
        let lead_idx = (frame / (beat_duration_frames / 4)) % lead_notes.len();
        let lead_freq = lead_notes[lead_idx];
        let lead_env = (-((eighth_frac * 2.0).fract()) * 10.0).exp();
        let lead = (2.0 * PI * lead_freq * t).sin() * lead_env * 0.25;
        
        // Panning sweep
        let pan = (2.0 * PI * 0.25 * t).sin() * 0.4;
        sample_l += lead * (0.5 - pan);
        sample_r += lead * (0.5 + pan);

        // Soft clipper
        left_samples[frame] = (sample_l * 0.8).tanh();
        right_samples[frame] = (sample_r * 0.8).tanh();
    }

    // Write samples as 16-bit PCM
    for frame in 0..total_frames {
        let val_l = (left_samples[frame].clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        let val_r = (right_samples[frame].clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(val_l).unwrap();
        writer.write_sample(val_r).unwrap();
    }

    writer.finalize().expect("Failed to finalize audio.wav");
    println!(" [OK] Generated audio.wav ({:.2}s, 44.1kHz stereo)", duration_sec);
}

fn generate_sample_jacket(path: &Path) {
    let width = 512;
    let height = 512;
    let mut img = RgbaImage::new(width, height);

    for y in 0..height {
        for x in 0..width {
            let nx = x as f32 / width as f32;
            let ny = y as f32 / height as f32;

            // Background vertical gradient (Deep Navy to Violet)
            let r_bg = (15.0 + 35.0 * ny) as u8;
            let g_bg = (10.0 + 15.0 * ny) as u8;
            let b_bg = (30.0 + 60.0 * (1.0 - ny)) as u8;

            let mut pixel = Rgba([r_bg, g_bg, b_bg, 255]);

            // Central Glowing Sun (Circle)
            let dx = nx - 0.5;
            let dy = ny - 0.42;
            let dist = (dx * dx + dy * dy).sqrt();

            if dist < 0.25 {
                let sun_ratio = (1.0 - dist / 0.25).powf(0.8);
                let sun_r = (255.0 * sun_ratio + r_bg as f32 * (1.0 - sun_ratio)) as u8;
                let sun_g = (80.0 * (1.0 - ny) * sun_ratio + g_bg as f32 * (1.0 - sun_ratio)) as u8;
                let sun_b = (180.0 * sun_ratio + b_bg as f32 * (1.0 - sun_ratio)) as u8;
                pixel = Rgba([sun_r, sun_g, sun_b, 255]);
            }

            // Grid perspective lines on bottom half
            if ny > 0.55 {
                let grid_y = ((ny - 0.55) / 0.45).powf(0.5);
                let is_horiz_line = ((grid_y * 12.0).fract() < 0.08) || (y % 32 == 0);
                let persp_x = (nx - 0.5) / (ny - 0.52);
                let is_vert_line = (persp_x * 8.0).fract().abs() < 0.06;

                if is_horiz_line || is_vert_line {
                    let glow = (ny - 0.55) / 0.45;
                    let grid_r = (pixel[0] as f32 * (1.0 - glow) + 0.0 * glow) as u8;
                    let grid_g = (pixel[1] as f32 * (1.0 - glow) + 240.0 * glow) as u8;
                    let grid_b = (pixel[2] as f32 * (1.0 - glow) + 255.0 * glow) as u8;
                    pixel = Rgba([grid_r, grid_g, grid_b, 255]);
                }
            }

            // Neon Border Frame
            if x < 12 || x >= width - 12 || y < 12 || y >= height - 12 {
                pixel = Rgba([0, 240, 255, 255]); // Cyan border
            } else if x < 16 || x >= width - 16 || y < 16 || y >= height - 16 {
                pixel = Rgba([255, 0, 128, 255]); // Magenta accent
            }

            img.put_pixel(x, y, pixel);
        }
    }

    img.save(path).expect("Failed to save jacket.png");
    println!(" [OK] Generated jacket.png (512x512 PNG)");
}

fn generate_tap_hitsound(path: &Path) {
    let spec = WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = WavWriter::create(path, spec).expect("Failed to create tap.wav");
    let frames = (0.04 * 44100.0) as usize; // 40ms

    for frame in 0..frames {
        let t = frame as f32 / 44100.0;
        let env = (-t * 120.0).exp();
        let tone = (2.0 * PI * 1600.0 * t).sin() * 0.7;
        let noise = ((frame * 16807) & 0x7FFF) as f32 / 16384.0 - 1.0;
        let sample = (tone + noise * 0.3) * env * 0.9;
        let val = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(val).unwrap();
        writer.write_sample(val).unwrap();
    }

    writer.finalize().expect("Failed to finalize tap.wav");
    println!(" [OK] Generated tap.wav");
}

fn generate_hold_tick_hitsound(path: &Path) {
    let spec = WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = WavWriter::create(path, spec).expect("Failed to create hold_tick.wav");
    let frames = (0.02 * 44100.0) as usize; // 20ms

    for frame in 0..frames {
        let t = frame as f32 / 44100.0;
        let env = (-t * 200.0).exp();
        let tone = (2.0 * PI * 2400.0 * t).sin();
        let sample = tone * env * 0.7;
        let val = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(val).unwrap();
        writer.write_sample(val).unwrap();
    }

    writer.finalize().expect("Failed to finalize hold_tick.wav");
    println!(" [OK] Generated hold_tick.wav");
}

fn generate_clap_hitsound(path: &Path) {
    let spec = WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = WavWriter::create(path, spec).expect("Failed to create clap.wav");
    let frames = (0.06 * 44100.0) as usize; // 60ms

    for frame in 0..frames {
        let t = frame as f32 / 44100.0;
        let env = (-t * 60.0).exp();
        let noise = ((frame * 48271) & 0x7FFF) as f32 / 16384.0 - 1.0;
        let tone = (2.0 * PI * 1100.0 * t).sin() * 0.4;
        let sample = (noise * 0.8 + tone) * env * 0.85;
        let val = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(val).unwrap();
        writer.write_sample(val).unwrap();
    }

    writer.finalize().expect("Failed to finalize clap.wav");
    println!(" [OK] Generated clap.wav");
}
