//! Recording what a microphone hears or what the PC plays, and cutting what was recorded.
//!
//! The sound goes to a WAV file as it comes, with a header that is put right every other second: a power cut loses two seconds, not
//! the recording. `keep` turns it into an M4A when it is over.

use std::{
    fs::File,
    io::{BufWriter, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context as _, ensure};
use rf_convert::audio::{AudioFormat, AudioOptions, AudioReader, create_new_in, mix_channels};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eCapture,
        eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
};

const RATE: u32 = 48_000;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
/// How long one level lasts.
pub const LEVEL: f64 = 0.05;
/// A WAV holds 4 GB: eleven hours of a microphone.
const MOST: u64 = 4_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Microphone,
    /// What comes out of the default speakers.
    Pc,
}

impl Source {
    fn channels(self) -> u16 {
        if self == Self::Pc { 2 } else { 1 }
    }
}

/// A 16-bit WAV that can be played at any moment.
struct Wav {
    out: BufWriter<File>,
    bytes: u64,
    said: u64,
    each: u64,
}

impl Wav {
    fn new(file: File, rate: u32, channels: u16) -> std::io::Result<Self> {
        let mut out = BufWriter::new(file);
        let block = channels * 2;
        out.write_all(b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0")?;
        out.write_all(&channels.to_le_bytes())?;
        out.write_all(&rate.to_le_bytes())?;
        out.write_all(&(rate * u32::from(block)).to_le_bytes())?;
        out.write_all(&block.to_le_bytes())?;
        out.write_all(b"\x10\0data\0\0\0\0")?;
        Ok(Self { out, bytes: 0, said: 0, each: u64::from(rate * u32::from(block)) * 2 })
    }

    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        for s in samples {
            self.out.write_all(&((s * 32768.).round().clamp(-32768., 32767.) as i16).to_le_bytes())?;
        }
        self.bytes += samples.len() as u64 * 2;
        if self.bytes - self.said >= self.each { self.say() } else { Ok(()) }
    }

    /// Puts the length in the header.
    fn say(&mut self) -> std::io::Result<()> {
        let bytes = self.bytes as u32;
        for (at, value) in [(4, 36 + bytes), (40, bytes)] {
            self.out.seek(SeekFrom::Start(at))?;
            self.out.write_all(&value.to_le_bytes())?;
        }
        self.out.seek(SeekFrom::End(0))?;
        self.said = self.bytes;
        self.out.flush()
    }
}

/// The loudest sample of each stretch of `LEVEL`, 0 to 1.
struct Levels {
    each: usize,
    count: usize,
    top: f32,
}

impl Levels {
    fn new(rate: u32, channels: u16) -> Self {
        Self { each: (f64::from(rate) * LEVEL) as usize * usize::from(channels), count: 0, top: 0. }
    }

    fn take(&mut self, samples: &[f32], mut done: impl FnMut(f32)) {
        for s in samples {
            self.top = self.top.max(s.abs());
            self.count += 1;
            if self.count == self.each {
                done(self.top.min(1.));
                (self.count, self.top) = (0, 0.);
            }
        }
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    levels: Mutex<Vec<f32>>,
}

pub struct Recording {
    shared: Arc<Shared>,
    path: PathBuf,
    thread: Option<JoinHandle<anyhow::Result<()>>>,
}

impl Recording {
    /// Starts to record into a new file, `name` with ".wav". Blocks until the sound comes.
    pub fn start(source: Source, dir: &Path, name: &str) -> anyhow::Result<Self> {
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), paused: AtomicBool::new(false), levels: Mutex::default() });
        let (ready, answer) = mpsc::channel();
        let (dir, name, state) = (dir.to_owned(), format!("{name}.wav"), shared.clone());
        let thread = std::thread::Builder::new().name("capture".into()).spawn(move || {
            // The file is made only when the device answered.
            let opened = open(source).and_then(|client| {
                std::fs::create_dir_all(&dir)?;
                let (file, path) = create_new_in(&dir, &name)?;
                Ok((client, Wav::new(file, RATE, source.channels())?, path))
            });
            match opened {
                Ok((client, mut wav, path)) => {
                    let _ = ready.send(Ok(path));
                    let end = run(&client, source, &state, |s| wav.write(s));
                    wav.say()?;
                    end
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                    Ok(())
                }
            }
        })?;
        let path = answer.recv().context("the recording did not start")??;
        Ok(Self { shared, path, thread: Some(thread) })
    }

    pub fn pause(&self, on: bool) {
        self.shared.paused.store(on, Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Relaxed)
    }

    /// Seconds recorded so far.
    pub fn length(&self) -> f64 {
        self.levels(|l| l.len()) as f64 * LEVEL
    }

    pub fn levels<T>(&self, read: impl FnOnce(&[f32]) -> T) -> T {
        read(&self.shared.levels.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// It stopped by itself: the device went away, or the disk is full.
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Stops, and gives the file with why it stopped by itself, when it did. What was recorded until then is there.
    pub fn finish(mut self) -> (PathBuf, anyhow::Result<()>) {
        let end = self.stop();
        (self.path.clone(), end)
    }

    fn stop(&mut self) -> anyhow::Result<()> {
        self.shared.stop.store(true, Relaxed);
        match self.thread.take().map(|t| t.join()) {
            Some(Ok(end)) => end,
            Some(Err(_)) => anyhow::bail!("the recording failed"),
            None => Ok(()),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn open(source: Source) -> anyhow::Result<IAudioClient> {
    // SAFETY: plain COM calls; the format lives through the one that reads it.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(if source == Source::Pc { eRender } else { eCapture }, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let channels = source.channels();
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: channels,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * u32::from(channels) * 4,
            nBlockAlign: channels * 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if source == Source::Pc {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        // Half a second of room, for a disk that keeps us waiting.
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &format, None)?;
        Ok(client)
    }
}

fn run(client: &IAudioClient, source: Source, shared: &Shared, mut write: impl FnMut(&[f32]) -> std::io::Result<()>) -> anyhow::Result<()> {
    let channels = usize::from(source.channels());
    let mut levels = Levels::new(RATE, source.channels());
    let mut frames = 0u64;
    // How long it recorded before the last pause, and since when it does now.
    let (mut before, mut since) = (Duration::ZERO, Some(Instant::now()));
    let mut take = |samples: &[f32], frames: &mut u64| -> std::io::Result<()> {
        *frames += (samples.len() / channels) as u64;
        levels.take(samples, |top| shared.levels.lock().unwrap_or_else(|e| e.into_inner()).push(top));
        write(samples)
    };
    let mut go = || -> anyhow::Result<()> {
        // SAFETY: each buffer is read between its GetBuffer and its ReleaseBuffer, for the size it was given with.
        unsafe {
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            while !shared.stop.load(Relaxed) && frames * channels as u64 * 2 < MOST {
                std::thread::sleep(Duration::from_millis(15));
                let paused = shared.paused.load(Relaxed);
                match (paused, since) {
                    (true, Some(at)) => (before, since) = (before + at.elapsed(), None),
                    (false, None) => since = Some(Instant::now()),
                    _ => {}
                }
                while capture.GetNextPacketSize()? > 0 {
                    let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                    capture.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                    let length = count as usize * channels;
                    let written = if paused {
                        Ok(())
                    } else if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                        take(&vec![0.; length], &mut frames)
                    } else {
                        take(std::slice::from_raw_parts(data as *const f32, length), &mut frames)
                    };
                    capture.ReleaseBuffer(count)?;
                    written?;
                }
                // While nothing plays, a PC sends nothing at all: the silence is ours to write.
                if source == Source::Pc && !paused {
                    let due = ((before + since.map_or(Duration::ZERO, |s| s.elapsed())).as_secs_f64() * f64::from(RATE)) as u64;
                    let late = due.saturating_sub(frames);
                    if late > u64::from(RATE) * 3 / 10 {
                        take(&vec![0.; (late as usize - RATE as usize / 10) * channels], &mut frames)?;
                    }
                }
            }
            let _ = client.Stop();
        }
        Ok(())
    };
    go()
}

/// Sound as it comes, at 48,000 samples a second, for as long as this lives.
pub struct Hearing {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Hearing {
    /// Blocks until the sound comes. `take` is called on a thread of its own.
    pub fn start(source: Source, take: impl FnMut(&[f32]) + Send + 'static) -> anyhow::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (ready, answer) = mpsc::channel();
        let (state, mut take) = (shared.clone(), take);
        let thread = std::thread::Builder::new().name("hearing".into()).spawn(move || {
            let client = match open(source) {
                Ok(client) => client,
                Err(e) => return drop(ready.send(Err(e))),
            };
            let _ = ready.send(Ok(()));
            let end = run(&client, source, &state, |s| {
                take(s);
                Ok(())
            });
            if let Err(e) = end {
                log::warn!("hearing: {e:#}");
            }
        })?;
        answer.recv().context("the sound did not start")??;
        Ok(Self { shared, thread: Some(thread) })
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Turns a finished WAV into an M4A beside it. Where Windows has no encoder for it, the WAV stays.
pub fn keep(wav: PathBuf) -> anyhow::Result<PathBuf> {
    let options = AudioOptions { bitrate_kbps: 128, ..Default::default() };
    match crate::convert_audio::convert_file(&wav, AudioFormat::M4a, &options, &|_| {}, &mut |_| {}, &|| false) {
        Ok(Some(made)) => {
            std::fs::remove_file(&wav)?;
            Ok(made)
        }
        Ok(None) => Ok(wav),
        Err(e) => {
            log::warn!("capture: {}: {e:#}", wav.display());
            Ok(wav)
        }
    }
}

/// The levels of a sound file, one for each `LEVEL`.
pub fn levels(path: &Path) -> anyhow::Result<Vec<f32>> {
    let mut reader = AudioReader::open(path)?;
    let (mut levels, mut all) = (Levels::new(reader.sample_rate, reader.channels), Vec::new());
    while let Some(block) = reader.next_block()? {
        levels.take(block, |top| all.push(top));
    }
    Ok(all)
}

/// Copies the seconds between `from` and `to` into a new file, `name` beside `source`.
pub fn cut(source: &Path, name: &str, from: f64, to: f64) -> anyhow::Result<PathBuf> {
    let mut reader = AudioReader::open(source)?;
    let (rate, from_channels) = (reader.sample_rate, usize::from(reader.channels));
    let channels = from_channels.min(2);
    let at = |t: f64| (t.max(0.) * f64::from(rate)) as usize * channels;
    let (from, to) = (at(from), at(to));
    ensure!(from < to, "nothing is marked");
    let (file, path) = create_new_in(source.parent().context("no folder")?, &format!("{name}.wav"))?;
    let copy = || -> anyhow::Result<()> {
        let mut wav = Wav::new(file, rate, channels as u16)?;
        let (mut seen, mut mixed) = (0, Vec::new());
        while seen < to && let Some(block) = reader.next_block()? {
            mixed.clear();
            mix_channels(block, from_channels, channels, &mut mixed);
            let range = from.saturating_sub(seen).min(mixed.len())..(to - seen).min(mixed.len());
            wav.write(&mixed[range])?;
            seen += mixed.len();
        }
        ensure!(wav.bytes > 0, "nothing is marked");
        Ok(wav.say()?)
    };
    if let Err(e) = copy() {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    keep(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_whole_at_any_moment_and_can_be_cut() {
        let dir = std::env::temp_dir().join(format!("capture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let mut wav = Wav::new(File::create(&path).unwrap(), RATE, 1).unwrap();
        // A second of silence, one at half strength, one of silence.
        let second = |top: f32| (0..RATE).map(|i| (i as f32 * 0.06).sin() * top).collect::<Vec<_>>();
        wav.write(&second(0.)).unwrap();
        wav.write(&second(0.5)).unwrap();
        // Nothing was finished, and it can be read.
        let read = levels(&path).unwrap();
        assert_eq!(read.len(), 40);
        assert!(read[5] < 0.01 && (read[30] - 0.5).abs() < 0.02, "{read:?}");
        wav.write(&second(0.)).unwrap();
        wav.say().unwrap();
        drop(wav);
        let part = cut(&path, "a (parte)", 0.5, 2.).unwrap();
        let read = levels(&part).unwrap();
        assert!((28..=32).contains(&read.len()), "{}: {}", part.display(), read.len());
        assert!(read[2] < 0.02 && read[20] > 0.4, "{read:?}");
        assert!(cut(&path, "b", 2., 2.).is_err() && cut(&path, "b", 8., 9.).is_err());
        // Only the source and its part are there.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
