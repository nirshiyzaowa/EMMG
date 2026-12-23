//! Comprehensive unit and integration tests for `src/audio/decoders/`.

use emmg::audio::decoders::{
    normalize_to_stereo, AudioDecoder, AudioDecoderDispatcher, AudioDecoderError, AudioFormat,
};
use emmg::audio::decoders::flac::FlacDecoder;
use emmg::audio::decoders::mp3::Mp3Decoder;
use emmg::audio::decoders::ogg::OggDecoder;
use emmg::audio::decoders::wav::WavDecoder;
use std::io::Cursor;

fn create_synthetic_wav_bytes(
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    sample_format: hound::SampleFormat,
    num_frames: usize,
) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels,
        sample_rate,
        bits_per_sample,
        sample_format,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            let val = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();

            for _ in 0..channels {
                match sample_format {
                    hound::SampleFormat::Float => {
                        writer.write_sample(val).unwrap();
                    }
                    hound::SampleFormat::Int => match bits_per_sample {
                        8 => {
                            let u8_val = ((val * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                            writer.write_sample(u8_val as i8).unwrap();
                        }
                        16 => {
                            let i16_val = (val * 32767.0) as i16;
                            writer.write_sample(i16_val).unwrap();
                        }
                        24 => {
                            let i24_val = (val * 8388607.0) as i32;
                            writer.write_sample(i24_val).unwrap();
                        }
                        32 => {
                            let i32_val = (val * 2147483647.0) as i32;
                            writer.write_sample(i32_val).unwrap();
                        }
                        _ => panic!("Unsupported bit depth in test generator"),
                    },
                }
            }
        }
        writer.finalize().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn test_wav_decoder_16bit_stereo() {
    let bytes = create_synthetic_wav_bytes(2, 44100, 16, hound::SampleFormat::Int, 4410);
    let decoder = WavDecoder;
    let decoded = decoder.decode_bytes(&bytes).expect("Failed to decode 16-bit WAV");

    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.sample_rate, 44100);
    assert_eq!(decoded.source_channels, 2);
    assert_eq!(decoded.total_frames(), 4410);
    assert!((decoded.duration_ms() - 100.0).abs() < 1e-3);
    assert!((decoded.duration_secs() - 0.1).abs() < 1e-4);
    assert_eq!(decoded.samples.len(), 8820);
}

#[test]
fn test_wav_decoder_32bit_float_stereo() {
    let bytes = create_synthetic_wav_bytes(2, 48000, 32, hound::SampleFormat::Float, 4800);
    let decoder = WavDecoder;
    let decoded = decoder.decode_bytes(&bytes).expect("Failed to decode 32-bit float WAV");

    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.sample_rate, 48000);
    assert_eq!(decoded.total_frames(), 4800);
    assert!((decoded.duration_ms() - 100.0).abs() < 1e-3);
}

#[test]
fn test_wav_decoder_8bit_mono_expansion() {
    let bytes = create_synthetic_wav_bytes(1, 22050, 8, hound::SampleFormat::Int, 2205);
    let decoder = WavDecoder;
    let decoded = decoder.decode_bytes(&bytes).expect("Failed to decode 8-bit mono WAV");

    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.source_channels, 1);
    assert_eq!(decoded.sample_rate, 22050);
    assert_eq!(decoded.total_frames(), 2205);
    assert_eq!(decoded.samples.len(), 4410);
    // Mono expansion should duplicate Left and Right
    for frame in 0..decoded.total_frames() {
        assert_eq!(decoded.samples[frame * 2], decoded.samples[frame * 2 + 1]);
    }
}

#[test]
fn test_wav_decoder_24bit_stereo() {
    let bytes = create_synthetic_wav_bytes(2, 96000, 24, hound::SampleFormat::Int, 9600);
    let decoder = WavDecoder;
    let decoded = decoder.decode_bytes(&bytes).expect("Failed to decode 24-bit stereo WAV");

    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.sample_rate, 96000);
    assert_eq!(decoded.total_frames(), 9600);
}

#[test]
fn test_wav_decoder_32bit_int_stereo() {
    let bytes = create_synthetic_wav_bytes(2, 44100, 32, hound::SampleFormat::Int, 2205);
    let decoder = WavDecoder;
    let decoded = decoder.decode_bytes(&bytes).expect("Failed to decode 32-bit int WAV");

    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.sample_rate, 44100);
    assert_eq!(decoded.total_frames(), 2205);
}

#[test]
fn test_wav_decoder_empty_bytes_error() {
    let decoder = WavDecoder;
    let err = decoder.decode_bytes(&[]).unwrap_err();
    assert!(matches!(err, AudioDecoderError::EmptyData));
}

#[test]
fn test_wav_decoder_corrupted_header_error() {
    let corrupt = b"RIFF\x00\x00\x00\x00WAVEfmt ";
    let decoder = WavDecoder;
    let err = decoder.decode_bytes(corrupt).unwrap_err();
    assert!(
        matches!(err, AudioDecoderError::CorruptedHeader(_))
            || matches!(err, AudioDecoderError::Io { .. })
    );
}

#[test]
fn test_dispatcher_magic_bytes_detection() {
    // FLAC magic bytes
    let flac_bytes = b"fLaC\x00\x00\x00\x22";
    assert_eq!(
        AudioDecoderDispatcher::detect_format(flac_bytes, None).unwrap(),
        AudioFormat::Flac
    );

    // OGG magic bytes
    let ogg_bytes = b"OggS\x00\x02\x00\x00";
    assert_eq!(
        AudioDecoderDispatcher::detect_format(ogg_bytes, None).unwrap(),
        AudioFormat::Ogg
    );

    // WAV magic bytes
    let wav_bytes = create_synthetic_wav_bytes(2, 44100, 16, hound::SampleFormat::Int, 100);
    assert_eq!(
        AudioDecoderDispatcher::detect_format(&wav_bytes, None).unwrap(),
        AudioFormat::Wav
    );

    // MP3 ID3 tag magic bytes
    let mp3_id3 = b"ID3\x03\x00\x00\x00\x00\x00\x00";
    assert_eq!(
        AudioDecoderDispatcher::detect_format(mp3_id3, None).unwrap(),
        AudioFormat::Mp3
    );

    // MP3 frame sync magic bytes (0xFF 0xFB)
    let mp3_sync = b"\xFF\xFB\x90\x64\x00";
    assert_eq!(
        AudioDecoderDispatcher::detect_format(mp3_sync, None).unwrap(),
        AudioFormat::Mp3
    );
}

#[test]
fn test_dispatcher_extension_fallback() {
    let dummy = b"some non magic bytes but with extension";
    assert_eq!(
        AudioDecoderDispatcher::detect_format(dummy, Some(std::path::Path::new("song.wav"))).unwrap(),
        AudioFormat::Wav
    );
    assert_eq!(
        AudioDecoderDispatcher::detect_format(dummy, Some(std::path::Path::new("song.mp3"))).unwrap(),
        AudioFormat::Mp3
    );
    assert_eq!(
        AudioDecoderDispatcher::detect_format(dummy, Some(std::path::Path::new("song.flac"))).unwrap(),
        AudioFormat::Flac
    );
    assert_eq!(
        AudioDecoderDispatcher::detect_format(dummy, Some(std::path::Path::new("song.ogg"))).unwrap(),
        AudioFormat::Ogg
    );
}

#[test]
fn test_dispatcher_decode_bytes_wav() {
    let bytes = create_synthetic_wav_bytes(2, 44100, 16, hound::SampleFormat::Int, 4410);
    let decoded = AudioDecoderDispatcher::decode_bytes(&bytes).expect("Dispatcher WAV decode failed");
    assert_eq!(decoded.format, AudioFormat::Wav);
    assert_eq!(decoded.total_frames(), 4410);
}

#[test]
fn test_normalize_to_stereo_mono_and_multichannel() {
    // 0 channels
    assert!(normalize_to_stereo(&[], 0).is_empty());

    // 1 channel (mono)
    let mono = vec![0.5, -0.5, 0.25];
    let stereo = normalize_to_stereo(&mono, 1);
    assert_eq!(stereo, vec![0.5, 0.5, -0.5, -0.5, 0.25, 0.25]);

    // 2 channels (stereo) with NaN and out of bound clamp
    let dirty_stereo = vec![1.5, f32::NAN, -2.0, f32::INFINITY];
    let clean_stereo = normalize_to_stereo(&dirty_stereo, 2);
    assert_eq!(clean_stereo, vec![1.0, 0.0, -1.0, 0.0]);

    // 3 channels (2.1 LCR)
    let lcr = vec![0.5, 0.5, 1.0]; // L=0.5, R=0.5, C=1.0 -> L = 0.5 + 0.7071, R = 0.5 + 0.7071
    let stereo_lcr = normalize_to_stereo(&lcr, 3);
    assert_eq!(stereo_lcr.len(), 2);
    assert!((stereo_lcr[0] - 1.0).abs() < 1e-4); // clamped to 1.0
    assert!((stereo_lcr[1] - 1.0).abs() < 1e-4);

    // 4 channels (quadraphonic)
    let quad = vec![0.4, 0.2, 0.6, 0.8];
    let stereo_quad = normalize_to_stereo(&quad, 4);
    assert_eq!(stereo_quad.len(), 2);
    // Even (0, 2) -> (0.4 + 0.6) / 2 = 0.5. Odd (1, 3) -> (0.2 + 0.8) / 2 = 0.5.
    assert!((stereo_quad[0] - 0.5).abs() < 1e-4);
    assert!((stereo_quad[1] - 0.5).abs() < 1e-4);
}

#[test]
fn test_mp3_flac_ogg_decoder_empty_and_corrupt_rejection() {
    let empty: &[u8] = &[];
    assert!(matches!(Mp3Decoder.decode_bytes(empty).unwrap_err(), AudioDecoderError::EmptyData));
    assert!(matches!(FlacDecoder.decode_bytes(empty).unwrap_err(), AudioDecoderError::EmptyData));
    assert!(matches!(OggDecoder.decode_bytes(empty).unwrap_err(), AudioDecoderError::EmptyData));

    let garbage = b"totally invalid garbage header and stream content 12345678";
    assert!(Mp3Decoder.decode_bytes(garbage).is_err());
    assert!(FlacDecoder.decode_bytes(garbage).is_err());
    assert!(OggDecoder.decode_bytes(garbage).is_err());
}
