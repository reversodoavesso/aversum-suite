//! Real-time background audio playback engine and shared DSP helpers for Ondel Audio.

use creative::{
    audio_math::{db_to_linear, equal_power_pan, peak_db, rms_db},
    bridge::AudioTrack,
};
use rf_player::{AudioSink, NullSink, wasapi_sink};
use std::{
    f32::consts::PI,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const LOW_SHELF_HZ: f32 = 250.0;
const HIGH_SHELF_HZ: f32 = 4_000.0;
const CHUNK_FRAMES: usize = 512;
const SILENCE_DB: f32 = -120.0;

/// Apply a 1st-order low-shelf and high-shelf EQ in place to interleaved stereo PCM.
///
/// Exact bypass when both `low_db` and `high_db` are zero.
pub fn apply_shelf_eq(stereo: &mut [f32], sample_rate: u32, low_db: f32, high_db: f32) {
    if sample_rate == 0 || (low_db.abs() < 1e-4 && high_db.abs() < 1e-4) {
        return;
    }
    let sr = sample_rate as f32;
    let a_low = (-2.0 * PI * LOW_SHELF_HZ / sr).exp().clamp(0.0, 0.9999);
    let a_high = (-2.0 * PI * HIGH_SHELF_HZ / sr).exp().clamp(0.0, 0.9999);
    let g_low = db_to_linear(low_db) - 1.0;
    let g_high = db_to_linear(high_db) - 1.0;

    let mut lp_l = 0.0_f32;
    let mut lp_r = 0.0_f32;
    let mut hp_lp_l = 0.0_f32;
    let mut hp_lp_r = 0.0_f32;

    for frame in stereo.chunks_exact_mut(2) {
        let mut l = frame[0];
        let mut r = frame[1];

        if g_low.abs() >= 1e-5 {
            lp_l = (1.0 - a_low) * l + a_low * lp_l;
            lp_r = (1.0 - a_low) * r + a_low * lp_r;
            l += g_low * lp_l;
            r += g_low * lp_r;
        }
        if g_high.abs() >= 1e-5 {
            hp_lp_l = (1.0 - a_high) * l + a_high * hp_lp_l;
            hp_lp_r = (1.0 - a_high) * r + a_high * hp_lp_r;
            l += g_high * (l - hp_lp_l);
            r += g_high * (r - hp_lp_r);
        }

        frame[0] = l;
        frame[1] = r;
    }
}

/// Mix a decoded stereo track buffer into `mix` honoring `solo`/`muted`,
/// `trim_start_ms`/`trim_end_ms`, 1st-order shelf EQ, `gain_db`, and `equal_power_pan`.
pub fn mix_track_into(
    mix: &mut Vec<f32>,
    track: &AudioTrack,
    any_solo: bool,
    mut data: Vec<f32>,
    sample_rate: u32,
) {
    if track.muted || (any_solo && !track.solo) {
        return;
    }
    let total_frames = data.len() / 2;
    if total_frames == 0 || sample_rate == 0 {
        return;
    }
    let start_frame = ((track.trim_start_ms as u128 * sample_rate as u128) / 1000) as usize;
    let end_frame = match track.trim_end_ms {
        Some(ms) => ((ms as u128 * sample_rate as u128) / 1000) as usize,
        None => total_frames,
    }
    .min(total_frames);
    let start_frame = start_frame.min(total_frames);
    if start_frame >= end_frame {
        return;
    }

    let trimmed = &mut data[start_frame * 2..end_frame * 2];
    apply_shelf_eq(trimmed, sample_rate, track.eq_low_db, track.eq_high_db);

    let (l_pan, r_pan) = equal_power_pan(track.pan);
    let gain = db_to_linear(track.gain_db) * std::f32::consts::SQRT_2;

    if mix.len() < trimmed.len() {
        mix.resize(trimmed.len(), 0.0);
    }
    for (out, src) in mix.chunks_exact_mut(2).zip(trimmed.chunks_exact(2)) {
        out[0] += gain * l_pan * src[0];
        out[1] += gain * r_pan * src[1];
    }
}

enum Cmd {
    Play { mix: Vec<f32>, sample_rate: u32, start_frame: u64 },
    Pause,
    Stop,
    Seek(u64),
    Quit,
}

struct SharedState {
    playing: AtomicBool,
    position_ms: AtomicU64,
    position_frame: AtomicU64,
    duration_ms: AtomicU64,
    sample_rate: AtomicU32,
    peak_db_bits: AtomicU32,
    rms_db_bits: AtomicU32,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            position_frame: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            sample_rate: AtomicU32::new(48_000),
            peak_db_bits: AtomicU32::new(SILENCE_DB.to_bits()),
            rms_db_bits: AtomicU32::new(SILENCE_DB.to_bits()),
        }
    }
}

impl SharedState {
    fn set_meters(&self, peak: f32, rms: f32) {
        self.peak_db_bits.store(peak.to_bits(), Ordering::Relaxed);
        self.rms_db_bits.store(rms.to_bits(), Ordering::Relaxed);
    }

    fn reset_meters(&self) {
        self.set_meters(SILENCE_DB, SILENCE_DB);
    }

    fn set_pos(&self, frame: u64, sample_rate: u32) {
        self.position_frame.store(frame, Ordering::Relaxed);
        let ms = if sample_rate > 0 { frame.saturating_mul(1000) / u64::from(sample_rate) } else { 0 };
        self.position_ms.store(ms, Ordering::Relaxed);
    }
}

/// Lock-free handle to the dedicated audio playback thread.
pub struct AudioEngine {
    tx: Option<Sender<Cmd>>,
    state: Arc<SharedState>,
    thread: Option<JoinHandle<()>>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        let state = Arc::new(SharedState::default());
        let (tx, rx) = mpsc::channel();
        let worker_state = Arc::clone(&state);
        let thread = thread::Builder::new()
            .name("ondel-audio".into())
            .spawn(move || audio_thread(rx, worker_state))
            .ok();
        Self { tx: Some(tx), state, thread }
    }

    pub fn play(&self, mix: Vec<f32>, sample_rate: u32, start_frame: u64) {
        let sr = sample_rate.max(1);
        let total_frames = (mix.len() / 2) as u64;
        self.state.sample_rate.store(sr, Ordering::Relaxed);
        self.state.duration_ms.store(total_frames.saturating_mul(1000) / u64::from(sr), Ordering::Relaxed);
        self.state.set_pos(start_frame.min(total_frames), sr);
        self.state.playing.store(true, Ordering::Relaxed);
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Play { mix, sample_rate: sr, start_frame });
        }
    }

    pub fn pause(&self) {
        self.state.playing.store(false, Ordering::Relaxed);
        self.state.reset_meters();
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Pause);
        }
    }

    pub fn stop(&self) {
        self.state.playing.store(false, Ordering::Relaxed);
        let sr = self.state.sample_rate.load(Ordering::Relaxed);
        self.state.set_pos(0, sr);
        self.state.reset_meters();
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Stop);
        }
    }

    pub fn seek_frame(&self, frame: u64) {
        let sr = self.state.sample_rate.load(Ordering::Relaxed);
        let dur_ms = self.state.duration_ms.load(Ordering::Relaxed);
        let max_frame = dur_ms.saturating_mul(u64::from(sr)) / 1000;
        self.state.set_pos(if max_frame > 0 { frame.min(max_frame) } else { frame }, sr);
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Seek(frame));
        }
    }

    pub fn is_playing(&self) -> bool {
        self.state.playing.load(Ordering::Relaxed)
    }

    pub fn position_ms(&self) -> u64 {
        self.state.position_ms.load(Ordering::Relaxed)
    }

    pub fn position_frame(&self) -> u64 {
        self.state.position_frame.load(Ordering::Relaxed)
    }

    pub fn duration_ms(&self) -> u64 {
        self.state.duration_ms.load(Ordering::Relaxed)
    }

    pub fn peak_db(&self) -> f32 {
        f32::from_bits(self.state.peak_db_bits.load(Ordering::Relaxed))
    }

    pub fn rms_db(&self) -> f32 {
        f32::from_bits(self.state.rms_db_bits.load(Ordering::Relaxed))
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Cmd::Quit);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn open_sink(fallback_rate: u32) -> Box<dyn AudioSink> {
    let rate = fallback_rate.max(8_000);
    std::panic::catch_unwind(wasapi_sink)
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| Box::new(NullSink::new(rate, 2)))
}

fn audio_thread(rx: Receiver<Cmd>, state: Arc<SharedState>) {
    let mut sink: Option<Box<dyn AudioSink>> = None;
    let mut mix: Vec<f32> = Vec::new();
    let mut src_rate: u32 = 48_000;
    let mut cursor_f: f64 = 0.0;
    let mut playing = false;
    let mut sink_buf: Vec<f32> = Vec::new();
    let mut meter_buf: Vec<f32> = Vec::with_capacity(CHUNK_FRAMES * 2);

    loop {
        let cmd = if playing {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                Cmd::Play { mix: new_mix, sample_rate, start_frame } => {
                    mix = new_mix;
                    src_rate = sample_rate.max(1);
                    let total_frames = (mix.len() / 2) as u64;
                    cursor_f = start_frame.min(total_frames) as f64;
                    if sink.is_none() {
                        sink = Some(open_sink(src_rate));
                    }
                    if total_frames == 0 || start_frame >= total_frames {
                        playing = false;
                        state.playing.store(false, Ordering::Relaxed);
                        state.reset_meters();
                        state.set_pos(0, src_rate);
                        if let Some(s) = sink.as_mut() {
                            s.pause(true);
                            s.flush();
                        }
                    } else {
                        playing = true;
                        state.playing.store(true, Ordering::Relaxed);
                        if let Some(s) = sink.as_mut() {
                            s.flush();
                            s.pause(false);
                        }
                    }
                }
                Cmd::Pause => {
                    playing = false;
                    state.playing.store(false, Ordering::Relaxed);
                    state.reset_meters();
                    if let Some(s) = sink.as_mut() {
                        s.pause(true);
                    }
                }
                Cmd::Stop => {
                    playing = false;
                    cursor_f = 0.0;
                    state.playing.store(false, Ordering::Relaxed);
                    state.set_pos(0, src_rate);
                    state.reset_meters();
                    if let Some(s) = sink.as_mut() {
                        s.pause(true);
                        s.flush();
                    }
                }
                Cmd::Seek(frame) => {
                    let total_frames = (mix.len() / 2) as u64;
                    let clamped = frame.min(total_frames);
                    cursor_f = clamped as f64;
                    state.set_pos(clamped, src_rate);
                    if let Some(s) = sink.as_mut() {
                        s.flush();
                    }
                }
                Cmd::Quit => {
                    if let Some(s) = sink.as_mut() {
                        s.pause(true);
                    }
                    return;
                }
            }
            continue;
        }

        if !playing {
            continue;
        }

        let Some(s) = sink.as_mut() else {
            playing = false;
            state.playing.store(false, Ordering::Relaxed);
            continue;
        };

        let total_frames = mix.len() / 2;
        if cursor_f as usize >= total_frames {
            playing = false;
            cursor_f = 0.0;
            state.playing.store(false, Ordering::Relaxed);
            state.set_pos(0, src_rate);
            state.reset_meters();
            s.pause(true);
            continue;
        }

        let sink_rate = s.sample_rate().max(1);
        let sink_ch = usize::from(s.channels().max(1));
        let ratio = src_rate as f64 / sink_rate as f64;

        sink_buf.clear();
        meter_buf.clear();

        let mut pos = cursor_f;
        let mut produced = 0usize;
        while produced < CHUNK_FRAMES && (pos as usize) < total_frames {
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            let idx_next = (idx + 1).min(total_frames.saturating_sub(1));
            let l = mix[idx * 2] + (mix[idx_next * 2] - mix[idx * 2]) * frac;
            let r = mix[idx * 2 + 1] + (mix[idx_next * 2 + 1] - mix[idx * 2 + 1]) * frac;

            meter_buf.push(l);
            meter_buf.push(r);

            match sink_ch {
                1 => sink_buf.push(0.5 * (l + r)),
                2 => {
                    sink_buf.push(l);
                    sink_buf.push(r);
                }
                ch => {
                    sink_buf.push(l);
                    sink_buf.push(r);
                    for _ in 2..ch {
                        sink_buf.push(0.0);
                    }
                }
            }
            pos += ratio;
            produced += 1;
        }

        let written = s.write(&sink_buf);
        if written == 0 {
            thread::sleep(Duration::from_millis(5));
            continue;
        }

        let played_src_frames = written as f64 * ratio;
        cursor_f = (cursor_f + played_src_frames).min(total_frames as f64);
        state.set_pos(cursor_f as u64, src_rate);

        let meter_end = (written * 2).min(meter_buf.len());
        if meter_end > 0 {
            let slice = &meter_buf[..meter_end];
            state.set_meters(peak_db(slice), rms_db(slice));
        }
    }
}
