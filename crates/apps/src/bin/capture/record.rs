//! Records a screen rectangle to MP4 (H.264 + optional AAC audio from system loopback and/or microphone).

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use rf_core::desktop::geom::Rect;
use rf_win::{
    capture::{Hearing, Source},
    film::{Film, RATE},
    snip::capture::capture_rect,
};

/// Averages interleaved stereo samples into mono.
pub fn stereo_to_mono(samples: &[f32]) -> Vec<f32> {
    samples.chunks_exact(2).map(|pair| (pair[0] + pair[1]) * 0.5).collect()
}

/// Mixes two mono buffers sample-by-sample, clamped to `[-1.0, 1.0]`.
pub fn mix_mono(a: &[f32], b: &[f32]) -> Vec<f32> {
    let len = a.len().max(b.len());
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let sum = a.get(i).copied().unwrap_or(0.0) + b.get(i).copied().unwrap_or(0.0);
        out.push(sum.clamp(-1.0, 1.0));
    }
    out
}

pub struct ScreenRecorder {
    path: PathBuf,
    since: Instant,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    film: Option<Arc<Film>>,
    video: Option<JoinHandle<()>>,
    mixer: Option<JoinHandle<()>>,
    hearings: Vec<Hearing>,
    failed: Arc<Mutex<Option<String>>>,
}

impl ScreenRecorder {
    pub fn start(path: PathBuf, rect: Rect, fps: f64, system_audio: bool, mic_audio: bool) -> Result<Self> {
        let (w, h) = (rect.width(), rect.height());
        ensure!(w > 1 && h > 1, "capture area is too small");
        let fps = fps.clamp(1.0, 60.0);
        let has_audio = system_audio || mic_audio;
        let film = Arc::new(Film::new(&path, w as u32, h as u32, fps, has_audio)?);
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let failed: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let since = Instant::now();

        let mut hearings = Vec::new();
        let mut mixer = None;

        if system_audio && mic_audio {
            let queues = Arc::new(Mutex::new((VecDeque::<f32>::new(), VecDeque::<f32>::new())));
            {
                let q = queues.clone();
                hearings.push(Hearing::start(Source::Pc, move |samples| {
                    let mono = stereo_to_mono(samples);
                    if let Ok(mut guard) = q.lock() {
                        guard.0.extend(mono);
                    }
                })?);
            }
            {
                let q = queues.clone();
                hearings.push(Hearing::start(Source::Microphone, move |samples| {
                    if let Ok(mut guard) = q.lock() {
                        guard.1.extend(samples.iter().copied());
                    }
                })?);
            }
            let (film_m, stop_m, q_m) = (film.clone(), stop.clone(), queues);
            let mut said: Option<f64> = None;
            mixer = Some(std::thread::Builder::new().name("capture-mix".into()).spawn(move || {
                let mut a_buf = Vec::new();
                let mut b_buf = Vec::new();
                while !stop_m.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                    a_buf.clear();
                    b_buf.clear();
                    if let Ok(mut guard) = q_m.lock() {
                        let take = guard.0.len().max(guard.1.len());
                        if take == 0 {
                            continue;
                        }
                        let take_a = guard.0.len().min(take);
                        let take_b = guard.1.len().min(take);
                        a_buf.extend(guard.0.drain(..take_a));
                        b_buf.extend(guard.1.drain(..take_b));
                    }
                    let mixed = mix_mono(&a_buf, &b_buf);
                    let long = mixed.len() as f64 / f64::from(RATE);
                    let at = said.unwrap_or_else(|| (since.elapsed().as_secs_f64() - long).max(0.0));
                    said = Some(at + long);
                    let _ = film_m.sound(&mixed, at);
                }
            })?);
        } else if system_audio {
            let film_a = Arc::downgrade(&film);
            let mut said: Option<f64> = None;
            hearings.push(Hearing::start(Source::Pc, move |samples| {
                let mono = stereo_to_mono(samples);
                let long = mono.len() as f64 / f64::from(RATE);
                let at = said.unwrap_or_else(|| (since.elapsed().as_secs_f64() - long).max(0.0));
                said = Some(at + long);
                if let Some(film) = film_a.upgrade() {
                    let _ = film.sound(&mono, at);
                }
            })?);
        } else if mic_audio {
            let film_a = Arc::downgrade(&film);
            let mut said: Option<f64> = None;
            hearings.push(Hearing::start(Source::Microphone, move |samples| {
                let long = samples.len() as f64 / f64::from(RATE);
                let at = said.unwrap_or_else(|| (since.elapsed().as_secs_f64() - long).max(0.0));
                said = Some(at + long);
                if let Some(film) = film_a.upgrade() {
                    let _ = film.sound(samples, at);
                }
            })?);
        }

        let (film_v, stop_v, frames_v, fail_v) = (film.clone(), stop.clone(), frames.clone(), failed.clone());
        let step = Duration::from_secs_f64(1.0 / fps);
        let video = Some(std::thread::Builder::new().name("capture-video".into()).spawn(move || {
            let mut last_at = -1.0f64;
            let mut errs = 0u32;
            while !stop_v.load(Relaxed) {
                let tick = Instant::now();
                let at = since.elapsed().as_secs_f64().max(last_at + 0.001);
                match capture_rect(rect) {
                    Ok(frame) => {
                        errs = 0;
                        if let Err(e) = film_v.picture(&frame.bgra, frame.width, at) {
                            if let Ok(mut guard) = fail_v.lock() {
                                *guard = Some(e.to_string());
                            }
                            stop_v.store(true, Relaxed);
                            break;
                        }
                        last_at = at;
                        frames_v.fetch_add(1, Relaxed);
                    }
                    Err(e) => {
                        errs += 1;
                        if errs >= 15 {
                            if let Ok(mut guard) = fail_v.lock() {
                                *guard = Some(e);
                            }
                            stop_v.store(true, Relaxed);
                            break;
                        }
                    }
                }
                let spent = tick.elapsed();
                if spent < step {
                    std::thread::sleep(step - spent);
                }
            }
        })?);

        Ok(Self {
            path,
            since,
            stop,
            frames,
            film: Some(film),
            video,
            mixer,
            hearings,
            failed,
        })
    }

    pub fn elapsed(&self) -> f64 {
        self.since.elapsed().as_secs_f64()
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Relaxed)
    }

    pub fn ended(&self) -> bool {
        self.video.as_ref().is_none_or(|t| t.is_finished())
    }

    fn shutdown(&mut self) -> Result<()> {
        self.stop.store(true, Relaxed);
        self.hearings.clear();
        if let Some(t) = self.mixer.take() {
            let _ = t.join();
        }
        if let Some(t) = self.video.take() {
            let _ = t.join();
        }
        if let Some(film) = self.film.take() {
            let film = Arc::into_inner(film).ok_or_else(|| anyhow::anyhow!("film encoder still busy"))?;
            film.finish()?;
        }
        if let Some(err) = self.failed.lock().ok().and_then(|mut g| g.take()) {
            anyhow::bail!("{err}");
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<PathBuf> {
        self.shutdown()?;
        Ok(self.path.clone())
    }
}

impl Drop for ScreenRecorder {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_to_mono_averages_channels() {
        assert_eq!(stereo_to_mono(&[1.0, -1.0, 0.2, 0.6, 0.5]), vec![0.0, 0.4]);
        assert!(stereo_to_mono(&[]).is_empty());
    }

    #[test]
    fn mix_mono_sums_and_clamps() {
        assert_eq!(mix_mono(&[0.5, 0.8, -0.7], &[0.25, 0.6]), vec![0.75, 1.0, -0.7]);
        assert_eq!(mix_mono(&[], &[-1.5]), vec![-1.0]);
    }
}
