//! Comprehensive unit and integration tests for `src/audio/mixer.rs`.

use std::sync::Arc;
use emmg::audio::buffer::AudioBuffer;
use emmg::audio::mixer::{cubic_soft_clip, soft_clip, SfxMixer};

#[test]
fn test_sfx_mixer_polyphony_limit_and_playback() {
    let mut mixer = SfxMixer::new();
    assert_eq!(mixer.active_voice_count(), 0);

    let sound = Arc::new(AudioBuffer::generate_sine(440.0, 100.0, 44100, 0.5));

    // Play 16 voices
    for _ in 0..16 {
        mixer.play_sound(Arc::clone(&sound), 1.0, 0.0, 44100);
    }
    assert_eq!(mixer.active_voice_count(), 16);

    // Play up to 32 voices
    for _ in 16..32 {
        mixer.play_sound(Arc::clone(&sound), 1.0, 0.0, 44100);
    }
    assert_eq!(mixer.active_voice_count(), 32);

    // Play 33rd voice -> voice stealing replaces the oldest voice, total stays <= 32
    mixer.play_sound(Arc::clone(&sound), 1.0, 0.0, 44100);
    assert_eq!(mixer.active_voice_count(), 32);
}

#[test]
fn test_sfx_mixer_panning_gain_isolation() {
    let mut mixer = SfxMixer::new();
    let sound = Arc::new(AudioBuffer::generate_sine(440.0, 100.0, 44100, 1.0));

    // Pan -1.0 (Full Left)
    mixer.play_sound(Arc::clone(&sound), 1.0, -1.0, 44100);
    let mut rendered_l = 0.0f32;
    let mut rendered_r = 0.0f32;
    for _ in 0..100 {
        let (l, r) = mixer.render_frame();
        rendered_l += l.abs();
        rendered_r += r.abs();
    }
    assert!(rendered_l > 0.0);
    assert_eq!(rendered_r, 0.0);

    mixer.clear();
    assert_eq!(mixer.active_voice_count(), 0);

    // Pan +1.0 (Full Right)
    mixer.play_sound(Arc::clone(&sound), 1.0, 1.0, 44100);
    let mut rendered_l2 = 0.0f32;
    let mut rendered_r2 = 0.0f32;
    for _ in 0..100 {
        let (l, r) = mixer.render_frame();
        rendered_l2 += l.abs();
        rendered_r2 += r.abs();
    }
    assert_eq!(rendered_l2, 0.0);
    assert!(rendered_r2 > 0.0);
}

#[test]
fn test_sfx_mixer_render_block_and_volume() {
    let mut mixer = SfxMixer::new();
    mixer.set_volume(0.5);
    assert_eq!(mixer.volume(), 0.5);

    let sound = Arc::new(AudioBuffer::generate_sine(440.0, 50.0, 44100, 1.0));
    mixer.play_sound(sound, 1.0, 0.0, 44100);

    let mut output = vec![0.0f32; 100 * 2];
    mixer.render_block(&mut output);

    assert!(output.iter().any(|&s| s != 0.0));
}

#[test]
fn test_soft_clip_math() {
    // Linear region (near 0) is almost unaltered
    assert!((soft_clip(0.1) - 0.1).abs() < 0.01);
    assert!((soft_clip(-0.1) - (-0.1)).abs() < 0.01);

    // High amplitude saturation smoothly compresses towards [-1.0, 1.0]
    assert!(soft_clip(5.0) < 1.0);
    assert!(soft_clip(5.0) > 0.99);
    assert!(soft_clip(-5.0) > -1.0);
    assert!(soft_clip(-5.0) < -0.99);

    // Cubic soft clip
    assert_eq!(cubic_soft_clip(2.0), 1.0);
    assert_eq!(cubic_soft_clip(-2.0), -1.0);
    assert!((cubic_soft_clip(0.0) - 0.0).abs() < 1e-6);
}
