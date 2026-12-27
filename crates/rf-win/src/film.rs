//! Writes an MP4 from pictures and sound as they come: from the camera, or from the screen.

use std::path::Path;

use anyhow::{Result, ensure};
use windows::Win32::Media::MediaFoundation::*;

use crate::convert_video::{attributes, create_writer, pack, pcm_type, startup, writer_attributes};

pub const RATE: u32 = 48_000;
/// Media Foundation counts time in these.
const SECOND: f64 = 10_000_000.;

pub struct Film {
    writer: IMFSinkWriter,
    video: u32,
    sound: Option<u32>,
    width: u32,
    height: u32,
    each: i64,
}

// SAFETY: the sink writer may be called from any thread.
unsafe impl Send for Film {}
unsafe impl Sync for Film {}

impl Film {
    /// Into `path`, over what is there. `sound` is one channel at `RATE`. An odd side loses its last dot.
    pub fn new(path: &Path, width: u32, height: u32, fps: f64, sound: bool) -> Result<Self> {
        let (width, height) = (width & !1, height & !1);
        ensure!(width > 0 && height > 0, "a film needs a size");
        let fps = if fps.is_finite() { fps.clamp(1., 120.) } else { 30. };
        startup();
        let kind = |sub: &windows::core::GUID| -> Result<IMFMediaType> {
            // SAFETY: plain calls on a type that is made here.
            unsafe {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pack((fps * 1000.).round() as u32, 1000))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(t)
            }
        };
        let open = |hardware: bool| -> Result<Self> {
            let writer = create_writer(path, &writer_attributes(&MFTranscodeContainerType_MPEG4, hardware)?)?;
            // SAFETY: the types live through the calls that read them.
            unsafe {
                let out = kind(&MFVideoFormat_H264)?;
                out.SetUINT32(&MF_MT_AVG_BITRATE, (f64::from(width * height) * fps * 0.12).clamp(1e6, 40e6) as u32)?;
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
                let video = writer.AddStream(&out)?;
                let input = kind(&MFVideoFormat_RGB32)?;
                // Top row first.
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
                writer.SetInputMediaType(video, &input, None)?;
                let sound = if sound {
                    let out = MFCreateMediaType()?;
                    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                    out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                    out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
                    out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)?;
                    let at = writer.AddStream(&out)?;
                    writer.SetInputMediaType(at, &pcm_type(RATE, 1)?, &attributes(1)?)?;
                    Some(at)
                } else {
                    None
                };
                writer.BeginWriting()?;
                Ok(Self { writer, video, sound, width, height, each: (SECOND / fps) as i64 })
            }
        };
        // Not every card's encoder takes every size.
        open(true).or_else(|_| open(false))
    }

    fn sample(&self, stream: u32, at: f64, long: i64, bytes: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        // SAFETY: the buffer is written between Lock and Unlock, for the size it was made with.
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes as u32)?;
            let mut to = std::ptr::null_mut();
            buffer.Lock(&mut to, None, None)?;
            fill(std::slice::from_raw_parts_mut(to, bytes));
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime((at.max(0.) * SECOND) as i64)?;
            sample.SetSampleDuration(long)?;
            self.writer.WriteSample(stream, &sample)?;
        }
        Ok(())
    }

    /// `bgra` has rows of `wide` dots, the top one first. `at` is in seconds from the start, and never goes back.
    pub fn picture(&self, bgra: &[u8], wide: u32, at: f64) -> Result<()> {
        let (row, from) = (self.width as usize * 4, wide as usize * 4);
        ensure!(from >= row && bgra.len() >= from * self.height as usize, "a picture is too small for its film");
        self.sample(self.video, at, self.each, row * self.height as usize, |to| {
            to.chunks_exact_mut(row).zip(bgra.chunks_exact(from)).for_each(|(to, line)| to.copy_from_slice(&line[..row]));
        })
    }

    pub fn sound(&self, samples: &[f32], at: f64) -> Result<()> {
        let Some(stream) = self.sound.filter(|_| !samples.is_empty()) else { return Ok(()) };
        self.sample(stream, at, (samples.len() as f64 / f64::from(RATE) * SECOND) as i64, samples.len() * 2, |to| {
            for (to, s) in to.chunks_exact_mut(2).zip(samples) {
                to.copy_from_slice(&((s * 32767.).clamp(-32768., 32767.) as i16).to_le_bytes());
            }
        })
    }

    /// Without this the file does not open.
    pub fn finish(self) -> Result<()> {
        // SAFETY: the writer is ours and is not used again.
        unsafe { Ok(self.writer.Finalize()?) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_has_its_length_its_size_and_its_sound() {
        let dir = std::env::temp_dir().join(format!("film-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.mp4");
        // Odd sides, and rows with more than the film takes.
        let film = Film::new(&path, 321, 241, 25., true).unwrap();
        let red: Vec<u8> = [0, 0, 255, 255].repeat(321 * 241);
        for i in 0..50 {
            film.picture(&red, 321, f64::from(i) / 25.).unwrap();
            let tone: Vec<f32> = (0..1920).map(|n| ((i * 1920 + n) as f32 * 0.05).sin() * 0.5).collect();
            film.sound(&tone, f64::from(i) / 25.).unwrap();
        }
        assert!(film.picture(&red[..100], 321, 3.).is_err());
        film.finish().unwrap();
        let (seen, sound) = crate::camera::looked_at(&path).unwrap();
        assert_eq!((seen.width, seen.height), (320, 240));
        let mid = &seen.bgra[(120 * 320 + 160) * 4..][..4];
        assert!(mid[2] > 230 && mid[0] < 30 && mid[1] < 30, "{mid:?}");
        assert!((1.9..2.2).contains(&sound), "{sound}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
