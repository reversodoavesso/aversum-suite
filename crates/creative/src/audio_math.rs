//! Pure-Rust audio math, waveform peak extraction and PCM WAV encoding for
//! `Ondel Audio` and `Kadrel Motion`.

use std::f32::consts::FRAC_PI_2;

/// Convert decibels to linear amplitude multiplier.
pub fn db_to_linear(db: f32) -> f32 {
    if db <= -120.0 { 0.0 } else { 10.0_f32.powf(db / 20.0) }
}

/// Convert linear amplitude to decibels (clamped to `-120 dB` floor).
pub fn linear_to_db(lin: f32) -> f32 {
    if lin <= 1e-6 { -120.0 } else { 20.0 * lin.log10() }
}

/// Equal-power stereo panning gains `(left, right)` for `pan` in `-1.0..=1.0`.
pub fn equal_power_pan(pan: f32) -> (f32, f32) {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.5 * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// Peak sample level in dBFS.
pub fn peak_db(samples: &[f32]) -> f32 {
    let peak = samples.iter().fold(0.0_f32, |acc, s| acc.max(s.abs()));
    linear_to_db(peak)
}

/// Root-mean-square level in dBFS.
pub fn rms_db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum_sq: f64 = samples.iter().map(|s| (*s as f64) * (*s as f64)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    linear_to_db(rms)
}

/// Downsample PCM samples into normalized `[0.0, 1.0]` peak bars for `kit::Waveform`.
pub fn waveform_peaks(samples: &[f32], buckets: usize) -> Vec<f32> {
    if buckets == 0 || samples.is_empty() {
        return vec![0.0; buckets];
    }
    (0..buckets)
        .map(|i| {
            let start = i * samples.len() / buckets;
            let end = ((i + 1) * samples.len() / buckets).max(start + 1).min(samples.len());
            samples[start..end]
                .iter()
                .fold(0.0_f32, |acc, s| acc.max(s.abs()))
                .clamp(0.0, 1.0)
        })
        .collect()
}

/// Deterministic synthetic waveform preview bars for empty/unrendered tracks.
pub fn synth_preview_wave(seed: u32, buckets: usize) -> Vec<f32> {
    let mut state = seed.wrapping_add(0x9e37_79b9);
    (0..buckets)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = (state as f32) / (u32::MAX as f32);
            let env = ((i as f32 / buckets.max(1) as f32) * std::f32::consts::PI).sin().max(0.15);
            (0.18 + noise * 0.72) * env
        })
        .collect()
}

/// Encode interleaved floating-point samples (`-1.0..=1.0`) as a 16-bit PCM WAV file.
pub fn encode_wav_pcm16(sample_rate: u32, channels: u16, samples: &[f32]) -> Vec<u8> {
    let channels = channels.max(1);
    let data_bytes = (samples.len() * 2) as u32;
    let byte_rate = sample_rate * u32::from(channels) * 2;
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for s in samples {
        let q = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}
