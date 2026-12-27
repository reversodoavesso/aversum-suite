//! The cameras: what one sees, as pictures, and films of it with what the microphone hears.
//!
//! Listing them turns none on. One is on from `Live::open` until its `Live` goes.

use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::CoTaskMemFree},
    core::{HRESULT, Interface as _, PWSTR},
};

use crate::{
    capture::{Hearing, Source},
    convert_video::{attributes, create_reader, pack, readwrite_proc, select_only, startup, unpack},
    film::{Film, RATE},
};

/// In the place of a device's name, a video file that plays the camera: for tests.
pub const FILE: &str = "file:";
const VIDEO: u32 = 0xFFFF_FFFC;
const ERROR: u32 = 0x1;
const END: u32 = 0x2;
const CHANGED: u32 = 0x20;
/// The most a camera is asked for.
const MOST: u32 = 1920 * 1080;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub name: String,
    pub id: String,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The top row first, solid.
    pub bgra: Vec<u8>,
}

fn devices() -> Result<Vec<(Camera, IMFActivate)>> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type Enum = unsafe extern "system" fn(*mut c_void, *mut *mut Option<IMFActivate>, *mut u32) -> HRESULT;
    startup();
    // SAFETY: mf.dll is not on every Windows, so it is found when it is needed. The list and what it holds are freed or taken here.
    unsafe {
        let lib = LoadLibraryW(windows::core::w!("mf.dll")).context("Media Foundation is not on this PC")?;
        let found: Enum = std::mem::transmute(GetProcAddress(lib, windows::core::s!("MFEnumDeviceSources")).context("mf.dll lists no cameras")?);
        let want = attributes(1)?;
        want.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        found(want.as_raw(), &mut list, &mut count).ok()?;
        let text = |one: &IMFActivate, key| {
            let (mut text, mut length) = (PWSTR::null(), 0);
            one.GetAllocatedString(key, &mut text, &mut length).ok()?;
            let out = text.to_string().ok();
            CoTaskMemFree(Some(text.0 as _));
            out
        };
        let all = (0..count as usize).filter_map(|i| {
            let one = (*list.add(i)).take()?;
            let id = text(&one, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?;
            Some((Camera { name: text(&one, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| "Camera".into()), id }, one))
        }).collect();
        CoTaskMemFree(Some(list as _));
        Ok(all)
    }
}

pub fn list() -> Result<Vec<Camera>> {
    Ok(devices()?.into_iter().map(|d| d.0).collect())
}

/// Gives pictures, with their time in seconds.
struct Eye {
    reader: IMFSourceReader,
    /// Told to stop when it goes, or its light would stay on.
    device: Option<(IMFActivate, IMFMediaSource)>,
    width: u32,
    height: u32,
    bottom_up: bool,
    fps: f64,
}

impl Drop for Eye {
    fn drop(&mut self) {
        if let Some((activate, source)) = &self.device {
            // SAFETY: both are ours.
            unsafe {
                let _ = source.Shutdown();
                let _ = activate.ShutdownObject();
            }
        }
    }
}

/// How good a form of the pictures is: large, but not beyond `MOST`, and fluent before large.
fn worth(width: u32, height: u32, fps: f64) -> (bool, bool, u32) {
    let size = width * height;
    (fps >= 24., size <= MOST, if size <= MOST { size } else { u32::MAX - size })
}

/// No larger than a film can be, in the same shape.
fn fitting((w, h): (u32, u32)) -> (u32, u32) {
    let k = (4096. / f64::from(w.max(1))).min(2304. / f64::from(h.max(1)));
    if k >= 1. { (w, h) } else { ((f64::from(w) * k) as u32 & !1, (f64::from(h) * k) as u32 & !1) }
}

impl Eye {
    fn open(id: &str) -> Result<Self> {
        startup();
        let attrs = attributes(2)?;
        // SAFETY: plain calls; what the reader gives through a pointer is taken once.
        unsafe {
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let (reader, device) = if let Some(path) = id.strip_prefix(FILE) {
                (create_reader(Path::new(path), &attrs)?, None)
            } else {
                type Create = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;
                let activate = devices()?.into_iter().find(|d| d.0.id == id).ok_or_else(|| anyhow!("the camera is not there any more"))?.1;
                let source: IMFMediaSource = activate.ActivateObject()?;
                let create: Create = std::mem::transmute(readwrite_proc(b"MFCreateSourceReaderFromMediaSource\0")?);
                let mut out = std::ptr::null_mut();
                let made = create(source.as_raw(), attrs.as_raw(), &mut out).ok();
                if made.is_err() {
                    let _ = source.Shutdown();
                }
                made?;
                (IMFSourceReader::from_raw(out), Some((activate, source)))
            };
            let mut eye = Self { reader, device, width: 0, height: 0, bottom_up: false, fps: 30. };
            select_only(&eye.reader, &[VIDEO])?;
            if eye.device.is_some() {
                let rate = |t: &IMFMediaType| t.GetUINT64(&MF_MT_FRAME_RATE).map(unpack).map_or(0., |(n, d)| f64::from(n) / f64::from(d.max(1)));
                let best = (0..500).map_while(|i| eye.reader.GetNativeMediaType(VIDEO, i).ok())
                    .max_by_key(|t| t.GetUINT64(&MF_MT_FRAME_SIZE).map(unpack).map_or((false, false, 0), |(w, h)| worth(w, h, rate(t))));
                if let (Some(best), Ok(reader)) = (best, eye.reader.cast::<IMFSourceReaderEx>()) {
                    // Refused, it stays with the first one that it has.
                    let _ = reader.SetNativeMediaType(VIDEO, &best);
                }
            }
            let native = eye.reader.GetCurrentMediaType(VIDEO)?;
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            if let Ok(size) = native.GetUINT64(&MF_MT_FRAME_SIZE) {
                let (w, h) = fitting(unpack(size));
                want.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            }
            if let Ok(rate) = native.GetUINT64(&MF_MT_FRAME_RATE) {
                want.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
                let (n, d) = unpack(rate);
                eye.fps = f64::from(n) / f64::from(d.max(1));
            }
            want.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            eye.reader.SetCurrentMediaType(VIDEO, None, &want).context("the pictures of this camera cannot be read")?;
            eye.shape()?;
            Ok(eye)
        }
    }

    fn shape(&mut self) -> Result<()> {
        // SAFETY: plain calls.
        unsafe {
            let now = self.reader.GetCurrentMediaType(VIDEO)?;
            (self.width, self.height) = unpack(now.GetUINT64(&MF_MT_FRAME_SIZE)?);
            self.bottom_up = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).is_ok_and(|s| (s as i32) < 0);
        }
        ensure!(self.width > 0 && self.height > 0, "the camera says no size");
        Ok(())
    }

    /// Nothing when a file is over.
    fn next(&mut self) -> Result<Option<(Picture, f64)>> {
        loop {
            let (mut flags, mut at, mut sample) = (0, 0, None);
            // SAFETY: the buffer is read between Lock and Unlock, for the length that it says.
            unsafe {
                self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample))?;
                ensure!(flags & ERROR == 0, "the camera stopped");
                if flags & CHANGED != 0 {
                    self.shape()?;
                }
                let Some(sample) = sample else {
                    if flags & END != 0 {
                        return Ok(None);
                    }
                    continue;
                };
                let (w, h) = (self.width as usize, self.height as usize);
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut from, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut from, None, Some(&mut length))?;
                let bgra = (!from.is_null() && length as usize >= w * h * 4).then(|| {
                    let from = std::slice::from_raw_parts(from, w * h * 4);
                    let mut out = Vec::with_capacity(from.len());
                    for y in 0..h {
                        let y = if self.bottom_up { h - 1 - y } else { y };
                        out.extend_from_slice(&from[y * w * 4..][..w * 4]);
                    }
                    // The fourth byte says nothing in this form.
                    out.chunks_exact_mut(4).for_each(|d| d[3] = 255);
                    out
                });
                buffer.Unlock()?;
                let bgra = bgra.context("a picture came back too short")?;
                return Ok(Some((Picture { width: self.width, height: self.height, bgra }, at as f64 / 1e7)));
            }
        }
    }

    /// A file from its start again.
    fn again(&self) -> Result<()> {
        // SAFETY: the position is a plain value.
        unsafe { Ok(self.reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &0i64.into())?) }
    }
}

struct Filming {
    film: Arc<Film>,
    path: PathBuf,
    since: Instant,
    last: f64,
    hearing: Option<Hearing>,
    failed: Option<anyhow::Error>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    seen: Mutex<Option<Arc<Picture>>>,
    filming: Mutex<Option<Filming>>,
    ended: Mutex<Option<anyhow::Error>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A camera that is on.
pub struct Live {
    shared: Arc<Shared>,
    fps: f64,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    /// Turns a camera on. Blocks until it answers. `woken` is called on its thread for each picture, and when it ends by itself.
    pub fn open(id: &str, mut woken: impl FnMut() + Send + 'static) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (ready, answer) = mpsc::channel();
        let (id, state) = (id.to_owned(), shared.clone());
        let thread = std::thread::Builder::new().name("camera".into()).spawn(move || {
            let mut eye = match Eye::open(&id) {
                Ok(eye) => eye,
                Err(e) => return drop(ready.send(Err(e))),
            };
            let _ = ready.send(Ok(eye.fps));
            if let Err(e) = watch(&mut eye, &state, &mut woken) {
                *held(&state.ended) = Some(e);
            }
            // Off before anyone is told.
            drop(eye);
            woken();
        })?;
        let fps = answer.recv().context("the camera did not answer")??;
        Ok(Self { shared, fps, thread: Some(thread) })
    }

    /// What it saw last.
    pub fn picture(&self) -> Option<Arc<Picture>> {
        held(&self.shared.seen).clone()
    }

    /// Why it ended by itself.
    pub fn ended(&self) -> Option<anyhow::Error> {
        held(&self.shared.ended).take()
    }

    /// Seconds of the film that is being made.
    pub fn filming(&self) -> Option<f64> {
        held(&self.shared.filming).as_ref().map(|f| f.since.elapsed().as_secs_f64())
    }

    /// Starts a film into `path`, a new file. With sound, a microphone that does not answer is an error.
    pub fn film(&self, path: PathBuf, sound: bool) -> Result<()> {
        let picture = self.picture().context("the camera shows nothing yet")?;
        ensure!(held(&self.shared.filming).is_none(), "a film is being made");
        let film = Arc::new(Film::new(&path, picture.width, picture.height, self.fps, sound)?);
        let since = Instant::now();
        let hearing = if sound {
            let (film, mut said) = (Arc::downgrade(&film), None);
            Some(Hearing::start(Source::Microphone, move |samples| {
                let long = samples.len() as f64 / f64::from(RATE);
                // The first ones began before they came. The others follow with no hole.
                let at = said.unwrap_or_else(|| (since.elapsed().as_secs_f64() - long).max(0.));
                said = Some(at + long);
                if let Some(film) = film.upgrade() && let Err(e) = film.sound(samples, at) {
                    log::warn!("camera: the sound was not written: {e:#}");
                }
            })?)
        } else {
            None
        };
        *held(&self.shared.filming) = Some(Filming { film, path, since, last: -1., hearing, failed: None });
        Ok(())
    }

    /// Ends the film, and gives its file.
    pub fn cut(&self) -> Result<PathBuf> {
        let Some(mut f) = held(&self.shared.filming).take() else { bail!("no film is being made") };
        // The microphone lets the film go when it ends.
        f.hearing = None;
        let film = Arc::into_inner(f.film).context("the film is still in use")?;
        film.finish()?;
        f.failed.map_or(Ok(f.path), Err)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // A film that nobody ended is still kept whole.
        if held(&self.shared.filming).is_some() && let Err(e) = self.cut() {
            log::warn!("camera: the film was not ended: {e:#}");
        }
    }
}

fn watch(eye: &mut Eye, shared: &Shared, woken: &mut impl FnMut()) -> Result<()> {
    let mut start = Instant::now();
    while !shared.stop.load(Relaxed) {
        let Some((picture, at)) = eye.next()? else {
            eye.again()?;
            start = Instant::now();
            continue;
        };
        if eye.device.is_none() {
            // A file gives them as fast as it can.
            std::thread::sleep(Duration::from_secs_f64(at.min(3600.)).saturating_sub(start.elapsed()));
        }
        if let Some(f) = held(&shared.filming).as_mut().filter(|f| f.failed.is_none()) {
            let now = f.since.elapsed().as_secs_f64();
            if now > f.last {
                f.last = now;
                f.failed = f.film.picture(&picture.bgra, picture.width, now).err();
            }
        }
        *held(&shared.seen) = Some(Arc::new(picture));
        woken();
    }
    Ok(())
}

/// The first picture of a film and how many seconds of sound it has.
#[cfg(test)]
pub(crate) fn looked_at(path: &Path) -> Result<(Picture, f64)> {
    let mut eye = Eye::open(&format!("{FILE}{}", path.display()))?;
    let first = eye.next()?.context("no picture")?.0;
    let levels = crate::capture::levels(path)?;
    Ok((first, levels.iter().filter(|l| **l > 0.2).count() as f64 * crate::capture::LEVEL))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fluent_comes_before_large_and_too_large_comes_last() {
        let mut all = [(640, 480, 30.), (1920, 1080, 30.), (3840, 2160, 30.), (1920, 1080, 5.), (1280, 720, 30.)];
        all.sort_by_key(|&(w, h, f)| worth(w, h, f));
        assert_eq!(all.map(|a| (a.0, a.2 as u32)), [(1920, 5), (3840, 30), (640, 30), (1280, 30), (1920, 30)]);
    }

    #[test]
    fn what_is_too_large_for_a_film_is_made_smaller() {
        assert_eq!((fitting((1921, 1081)), fitting((4500, 3000)), fitting((8192, 1000))), ((1921, 1081), (3456, 2304), (4096, 500)));
    }

    /// With a film in the place of the camera, which stays off.
    #[test]
    fn what_is_seen_can_be_filmed() {
        let dir = std::env::temp_dir().join(format!("camera-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (source, copy) = (dir.join("a.mp4"), dir.join("b.mp4"));
        let film = Film::new(&source, 320, 240, 25., false).unwrap();
        let blue: Vec<u8> = [255, 0, 0, 255].repeat(320 * 240);
        (0..25).for_each(|i| film.picture(&blue, 320, f64::from(i) / 25.).unwrap());
        film.finish().unwrap();

        let (woke, wait) = mpsc::channel();
        let live = Live::open(&format!("{FILE}{}", source.display()), move || drop(woke.send(()))).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(live.cut().is_err());
        live.film(copy.clone(), false).unwrap();
        // Past the end of the source, which begins again.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(live.filming().is_some_and(|t| t > 1.4));
        assert_eq!(live.cut().unwrap(), copy);
        assert!(live.filming().is_none() && live.ended().is_none());
        drop(live);
        let mut eye = Eye::open(&format!("{FILE}{}", copy.display())).unwrap();
        let mut times = Vec::new();
        while let Some((p, at)) = eye.next().unwrap() {
            assert!(p.bgra[0] > 230 && p.bgra[2] < 30);
            times.push(at);
        }
        assert!(times.len() > 25 && (1.2..1.7).contains(times.last().unwrap()), "{} until {:?}", times.len(), times.last());
        drop(eye);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
