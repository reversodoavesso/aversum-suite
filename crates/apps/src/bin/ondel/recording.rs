use super::*;
use anyhow::{Result, ensure, Context};
use base64::{Engine, engine::general_purpose::STANDARD};
use creative::{bridge::EmbeddedRecording, waveform_peaks, synth_preview_wave};
use rf_convert::audio::{AudioReader, FlacSink, PcmSink, mix_channels};
use std::io::{Cursor, Write};

fn samples(bytes: &[u8], ext: &str) -> Result<(u32,Vec<f32>)> {
    ensure!(matches!(ext, "wav" | "flac" | "mp3" | "ogg"), "{}", t!("Formato inválido."));
    let mut file = tempfile::Builder::new().suffix(&format!(".{ext}")).tempfile()?;
    file.write_all(bytes)?;
    file.flush()?;
    let mut reader = AudioReader::open(file.path())?;
    let channels = usize::from(reader.channels);
    ensure!((1..=8).contains(&channels), "{}", t!("Formato inválido."));
    let mut output = Vec::new();
    let mut block = Vec::new();
    while let Some(data) = reader.next_block()? {
        mix_channels(data, channels, 2, &mut block);
        ensure!(output.len() + block.len() <= 64 * 1024 * 1024, "{}", t!("Áudio longo demais para esta sessão."));
        output.extend_from_slice(&block);
    }
    ensure!(!output.is_empty(), "{}", t!("Arquivo vazio."));
    Ok((reader.sample_rate, output))
}

pub fn decode(bytes: &[u8], ext: &str) -> Result<AudioDoc> {
    let (rate, pcm) = samples(bytes, ext)?;
    let mut doc = AudioDoc { sample_rate_hz: rate, ..Default::default() };
    let id = creative::sha2_bytes(bytes);
    doc.sources.insert(id.clone(), EmbeddedRecording {
        frames: (pcm.len()/2) as u64, extension: ext.into(), data: STANDARD.encode(bytes).into(), peaks: waveform_peaks(&pcm, 128),
    });
    doc.tracks.push(AudioTrack { id, name: ext.to_uppercase(), gain_db: 0., pan: 0., muted: false, asset_id: None, ..Default::default() });
    Ok(doc)
}

/// Mix all audible tracks of `doc` into clamped interleaved stereo PCM.
///
/// Shares the exact DSP chain (`solo`, `trim_start_ms`/`trim_end_ms`, 1st-order
/// low/high shelf EQ, `gain_db`, `equal_power_pan`) with real-time playback so
/// auditioning and WAV/FLAC export match 1:1.
pub fn mix_doc(doc: &AudioDoc) -> Result<Vec<f32>> {
    let any_solo = doc.tracks.iter().any(|t| t.solo);
    let mut mix = Vec::<f32>::new();
    for track in doc.tracks.iter().filter(|t| !t.muted && (!any_solo || t.solo)) {
        let source = doc.sources.get(&track.id).context(t!("A faixa não possui áudio incorporado."))?;
        let (rate, data) = samples(&STANDARD.decode(source.data.as_bytes())?, &source.extension)?;
        ensure!(rate == doc.sample_rate_hz, "{}", t!("Formato inválido."));
        playback::mix_track_into(&mut mix, track, any_solo, data, doc.sample_rate_hz);
    }
    for v in &mut mix {
        *v = v.clamp(-1.0, 1.0);
    }
    Ok(mix)
}

/// Compute the RMS level (in dBFS) of a single track's embedded audio after trimming and EQ.
pub fn track_rms_db(doc: &AudioDoc, track_id: &str) -> Result<f32> {
    let track = doc.tracks.iter().find(|t| t.id == track_id).context(t!("A faixa não possui áudio incorporado."))?;
    let source = doc.sources.get(&track.id).context(t!("A faixa não possui áudio incorporado."))?;
    let (rate, data) = samples(&STANDARD.decode(source.data.as_bytes())?, &source.extension)?;
    ensure!(rate == doc.sample_rate_hz, "{}", t!("Formato inválido."));
    let mut buf = Vec::new();
    let unit = AudioTrack { gain_db: 0.0, pan: 0.0, muted: false, solo: false, ..track.clone() };
    playback::mix_track_into(&mut buf, &unit, false, data, doc.sample_rate_hz);
    Ok(creative::rms_db(&buf))
}

/// Generate a synthesized stereo SFX cue track encoded as PCM16 WAV.
pub fn synth_cue(freq_hz: f32, duration_ms: u64, sample_rate: u32) -> (AudioTrack, EmbeddedRecording) {
    let sr = sample_rate.max(8_000);
    let freq = freq_hz.clamp(40.0, (sr as f32 * 0.45).max(80.0));
    let frames = ((duration_ms.max(20) * u64::from(sr)) / 1000).max(1) as usize;
    let env_bars = synth_preview_wave(freq.to_bits(), 64);
    let mut stereo = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / sr as f32;
        let bar_idx = (i * env_bars.len() / frames).min(env_bars.len() - 1);
        let env = env_bars[bar_idx];
        let s = (2.0 * std::f32::consts::PI * freq * t).sin() * env * 0.7;
        stereo.push(s);
        stereo.push(s);
    }
    let wav = creative::encode_wav_pcm16(sr, 2, &stereo);
    let id = creative::sha2_bytes(&wav);
    let rec = EmbeddedRecording {
        frames: frames as u64,
        extension: "wav".into(),
        data: STANDARD.encode(&wav).into(),
        peaks: waveform_peaks(&stereo, 128),
    };
    let track = AudioTrack {
        id,
        name: format!("SFX {:.0} Hz", freq),
        gain_db: 0.0,
        pan: 0.0,
        muted: false,
        asset_id: None,
        ..Default::default()
    };
    (track, rec)
}

pub fn encode(doc: &AudioDoc, flac: bool) -> Result<Vec<u8>> {
    let mix = mix_doc(doc)?;
    ensure!(mix.iter().any(|v| v.is_finite() && v.abs() >= 1./32767.), "{}", t!("Nenhuma faixa audível."));
    if !flac { return Ok(creative::encode_wav_pcm16(doc.sample_rate_hz,2,&mix)); }
    let mut dst = Cursor::new(Vec::new());
    let mut sink = Box::new(FlacSink::new(&mut dst, doc.sample_rate_hz, 2, 16)?);
    sink.write(&mix)?;
    sink.finish()?;
    Ok(dst.into_inner())
}

#[test]
fn pcm_and_flac_reopen_with_applied_gain() -> Result<()> {
    let mut input = vec![0.; 2048];
    input[100] = 0.8;
    let wav = creative::encode_wav_pcm16(48000,1,&input);
    let mut doc = decode(&wav,"wav")?;
    doc.tracks[0].gain_db = -6.;
    let mut doc: AudioDoc = serde_json::from_slice(&serde_json::to_vec(&doc)?)?;
    for (flac,ext) in [(true,"flac"),(false,"wav")] {
        let (rate,out) = samples(&encode(&doc,flac)?,ext)?;
        assert_eq!(rate,48000);
        assert_eq!(out.len(),4096);
        assert!((out[200]-0.401).abs() < 0.002);
    }
    doc.tracks[0].muted = true;
    assert!(encode(&doc,false).is_err());
    Ok(())
}

#[test]
fn mix_doc_honors_solo_trim_and_low_shelf_eq() -> Result<()> {
    let sr = 48_000u32;
    let (mut t1, r1) = synth_cue(100.0, 200, sr);
    let (mut t2, r2) = synth_cue(1000.0, 200, sr);
    t1.id = "low-tone".into();
    t2.id = "high-tone".into();

    let mut doc = AudioDoc { sample_rate_hz: sr, ..Default::default() };
    doc.sources.insert(t1.id.clone(), r1);
    doc.sources.insert(t2.id.clone(), r2);
    doc.tracks.push(t1);
    doc.tracks.push(t2);

    // Baseline mix has both tracks.
    let base = mix_doc(&doc)?;
    let base_rms = creative::rms_db(&base);

    // Solo only track 0 (100 Hz) — output differs from full mix and matches single track.
    doc.tracks[0].solo = true;
    let solo_mix = mix_doc(&doc)?;
    assert_eq!(solo_mix.len(), (sr as usize / 5) * 2);
    let solo_rms = creative::rms_db(&solo_mix);
    assert!(solo_rms < base_rms - 0.5, "expected solo rms {solo_rms} < base rms {base_rms}");

    // Trim start by 50 ms — output shortens by 50 ms (2400 stereo frames).
    doc.tracks[0].trim_start_ms = 50;
    let trimmed = mix_doc(&doc)?;
    assert_eq!(trimmed.len(), ((sr as usize * 150) / 1000) * 2);

    // Low-shelf EQ boost (+9 dB) measurably increases RMS of 100 Hz tone.
    let pre_eq_rms = creative::rms_db(&trimmed);
    doc.tracks[0].eq_low_db = 9.0;
    let boosted = mix_doc(&doc)?;
    let post_eq_rms = creative::rms_db(&boosted);
    assert!(post_eq_rms > pre_eq_rms + 3.0, "expected EQ boost {post_eq_rms} > {pre_eq_rms} + 3 dB");

    Ok(())
}
