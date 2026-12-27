//! Changes to a picture: a recipe that can be tried on a small copy and is carried out on the real one when it is saved.

use std::{
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, RgbaImage, metadata::Orientation};
use kit::{CropPart, WHOLE};

/// The longest side of the copy that changes are tried on.
const TRIAL: u32 = 1600;
const JPEG_QUALITY: u8 = 95;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Quarters to the right, then mirrored, then cut.
    pub turns: u8,
    pub mirrored: bool,
    pub part: CropPart,
    /// From -1 to 1.
    pub light: f32,
    pub contrast: f32,
    pub colour: f32,
}

impl Default for Recipe {
    fn default() -> Self {
        Self { turns: 0, mirrored: false, part: WHOLE, light: 0., contrast: 0., colour: 0. }
    }
}

impl Recipe {
    pub fn turn(&mut self, right: bool) {
        // Seen in a mirror, right is left.
        self.turns = (self.turns + if right != self.mirrored { 1 } else { 3 }) % 4;
        let [l, t, r, b] = self.part;
        self.part = if right { [1. - b, l, 1. - t, r] } else { [t, 1. - r, b, 1. - l] };
    }

    pub fn mirror(&mut self) {
        self.mirrored = !self.mirrored;
        let [l, t, r, b] = self.part;
        self.part = [1. - r, t, 1. - l, b];
    }

    /// The size of a picture after its turns.
    pub fn size(&self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// Marks the largest part of this shape, width over height, in the middle.
    pub fn shape(&mut self, size: (u32, u32), shape: Option<f32>) {
        let (w, h) = self.size(size);
        let now = w as f32 / h.max(1) as f32;
        let k = shape.unwrap_or(now) / now;
        let (w, h) = (k.min(1.) / 2., (1. / k).min(1.) / 2.);
        self.part = [0.5 - w, 0.5 - h, 0.5 + w, 0.5 + h];
    }

    /// Everything but the cut.
    pub fn whole(&self, picture: &RgbaImage) -> RgbaImage {
        let mut out = match self.turns {
            0 => picture.clone(),
            1 => image::imageops::rotate90(picture),
            2 => image::imageops::rotate180(picture),
            _ => image::imageops::rotate270(picture),
        };
        if self.mirrored {
            image::imageops::flip_horizontal_in_place(&mut out);
        }
        self.colours(&mut out);
        out
    }

    pub fn apply(&self, picture: &RgbaImage) -> RgbaImage {
        let whole = self.whole(picture);
        if self.part == WHOLE {
            return whole;
        }
        let (w, h) = whole.dimensions();
        let dot = |share: f32, all: u32| ((share * all as f32).round() as u32).min(all);
        let [l, t, r, b] = self.part;
        let (x, y) = (dot(l, w).min(w - 1), dot(t, h).min(h - 1));
        image::imageops::crop_imm(&whole, x, y, (dot(r, w) - x).max(1), (dot(b, h) - y).max(1)).to_image()
    }

    fn colours(&self, picture: &mut RgbaImage) {
        if (self.light, self.contrast, self.colour) == (0., 0., 0.) {
            return;
        }
        // Light bends the middle and keeps black and white where they are.
        let (bend, slope) = (2f32.powf(-self.light), 2f32.powf(self.contrast));
        let table: Vec<f32> = (0..=255u32).map(|v| (((v as f32 / 255.).powf(bend) - 0.5) * slope + 0.5).clamp(0., 1.) * 255.).collect();
        let strength = 1. + self.colour;
        for dot in picture.pixels_mut() {
            let [r, g, b, _] = dot.0.map(|v| table[v as usize]);
            let grey = 0.299 * r + 0.587 * g + 0.114 * b;
            for (to, from) in dot.0.iter_mut().zip([r, g, b]) {
                *to = (grey + (from - grey) * strength).round().clamp(0., 255.) as u8;
            }
        }
    }
}

/// A picture read whole, the right way up, with what its file says besides.
pub struct Original {
    pub picture: RgbaImage,
    opaque: bool,
    exif: Option<Vec<u8>>,
    profile: Option<Vec<u8>>,
}

impl Original {
    /// One that comes from no file.
    pub fn new(picture: RgbaImage) -> Self {
        Self { opaque: picture.pixels().all(|d| d.0[3] == 255), picture, exif: None, profile: None }
    }

    /// Another picture with what the file of this one says.
    pub fn with(&self, picture: RgbaImage) -> Self {
        Self { opaque: self.opaque, picture, exif: self.exif.clone(), profile: self.profile.clone() }
    }
}

pub fn read(path: &Path) -> Result<Original> {
    let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let mut exif = decoder.exif_metadata().ok().flatten();
    let profile = decoder.icc_profile().ok().flatten();
    let up = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(up);
    if let Some(exif) = &mut exif {
        // It is the right way up now.
        let _ = Orientation::remove_from_exif_chunk(exif);
    }
    Ok(Original { opaque: !picture.color().has_alpha(), picture: picture.into_rgba8(), exif, profile })
}

pub fn trial(picture: &RgbaImage) -> RgbaImage {
    let (w, h) = picture.dimensions();
    let k = TRIAL as f32 / w.max(h) as f32;
    if k >= 1. {
        return picture.clone();
    }
    image::imageops::thumbnail(picture, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1))
}

/// For the screen, whose renderer reads BGRA.
pub fn to_screen(mut picture: RgbaImage) -> Arc<gpui::RenderImage> {
    picture.pixels_mut().for_each(|dot| dot.0.swap(0, 2));
    Arc::new(gpui::RenderImage::new(vec![image::Frame::new(picture)]))
}

/// Puts a picture in the clipboard. Blocks: off the interface thread.
#[cfg(windows)]
pub fn to_clipboard(mut picture: RgbaImage) -> std::result::Result<(), String> {
    use rf_win::snip::{clip, encode::Formats, frame::Frame};
    picture.pixels_mut().for_each(|dot| dot.0.swap(0, 2));
    let (width, height) = picture.dimensions();
    clip::write(&mut clip::SystemClipboard::new()?, &Formats::of(&Frame { width, height, bgra: picture.into_raw() })).map(drop)
}

#[cfg(target_os = "linux")]
pub fn to_clipboard(picture: RgbaImage) -> std::result::Result<(), String> {
    let (w, h) = picture.dimensions();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(picture.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    system::picture_to_clipboard(&png).map_err(|e| e.to_string())
}

/// Whether we can write this kind of file and lose nothing by it: a GIF would stop moving.
pub fn writes(path: &Path) -> bool {
    matches!(ImageFormat::from_path(path), Ok(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Tiff))
}

/// "mar 2.jpg" beside "mar.jpg", or the next number that is free. A kind that we do not write becomes PNG.
pub fn copy_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().filter(|_| writes(path)).map_or("png".into(), |e| e.to_string_lossy());
    (2..).map(|n| path.with_file_name(format!("{stem} {n}.{end}"))).find(|p| !p.exists()).expect("some number is free")
}

/// A new file, which only its owner reads while it is to take the place of `old`.
#[cfg(unix)]
fn start(part: &Path, old: Option<&std::fs::Metadata>) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(true);
    if old.is_none() {
        return options.open(part);
    }
    let file = options.mode(0o600).open(part)?;
    // One that a crash left behind has a mode of its own. A disk without modes, such as a FAT one, refuses this.
    let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    Ok(file)
}

/// Gives it the group and the mode of the file whose place it takes. Where that is refused it stays as it was made, with its owner only.
#[cfg(unix)]
fn take_after(file: &std::fs::File, old: &std::fs::Metadata) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    let same_group = file.metadata().is_ok_and(|m| m.gid() == old.gid()) || fchown(file, None, Some(old.gid())).is_ok();
    // What one group may do is not for another.
    let mode = old.mode() & if same_group { 0o777 } else { 0o707 };
    let _ = file.set_permissions(std::fs::Permissions::from_mode(mode));
}

/// Written beside it first: the file is whole at every moment. On Unix the mode stays, and behind a symbolic link its target is replaced.
pub fn write(original: &Original, recipe: &Recipe, to: &Path) -> Result<()> {
    let format = ImageFormat::from_path(to)?;
    #[cfg(unix)]
    let real = std::fs::canonicalize(to).unwrap_or_else(|_| to.to_owned());
    #[cfg(unix)]
    let (to, old) = (real.as_path(), std::fs::metadata(&real).ok());
    let done = recipe.apply(&original.picture);
    let (w, h) = done.dimensions();
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let save = || -> Result<()> {
        #[cfg(unix)]
        let file = start(&part, old.as_ref())?;
        #[cfg(not(unix))]
        let file = std::fs::File::create(&part)?;
        let mut out = BufWriter::new(file);
        let flat = original.opaque || matches!(format, ImageFormat::Jpeg);
        let (bytes, kind) = if flat {
            (DynamicImage::ImageRgba8(done).into_rgb8().into_raw(), image::ExtendedColorType::Rgb8)
        } else {
            (done.into_raw(), image::ExtendedColorType::Rgba8)
        };
        // What a format has no place for is left out.
        fn dressed<E: ImageEncoder>(mut encoder: E, original: &Original) -> E {
            if let Some(exif) = original.exif.clone() {
                let _ = encoder.set_exif_metadata(exif);
            }
            if let Some(profile) = original.profile.clone() {
                let _ = encoder.set_icc_profile(profile);
            }
            encoder
        }
        match format {
            ImageFormat::Jpeg => dressed(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY), original).write_image(&bytes, w, h, kind)?,
            ImageFormat::Png => dressed(image::codecs::png::PngEncoder::new(&mut out), original).write_image(&bytes, w, h, kind)?,
            ImageFormat::WebP => dressed(image::codecs::webp::WebPEncoder::new_lossless(&mut out), original).write_image(&bytes, w, h, kind)?,
            ImageFormat::Bmp => image::codecs::bmp::BmpEncoder::new(&mut out).write_image(&bytes, w, h, kind)?,
            ImageFormat::Tiff => {
                let mut whole = std::io::Cursor::new(Vec::new());
                dressed(image::codecs::tiff::TiffEncoder::new(&mut whole), original).write_image(&bytes, w, h, kind)?;
                out.write_all(&whole.into_inner())?;
            }
            _ => bail!("not a kind of file that is written"),
        }
        let file = out.into_inner().map_err(|e| e.into_error())?;
        #[cfg(unix)]
        if let Some(old) = &old {
            take_after(&file, old);
        }
        file.sync_all()?;
        // Windows moves no file that is open.
        drop(file);
        std::fs::rename(&part, to).with_context(|| to.display().to_string())
    };
    save().inspect_err(|_| drop(std::fs::remove_file(&part)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// Two by three dots, told apart by their red.
    fn dots() -> RgbaImage {
        RgbaImage::from_fn(2, 3, |x, y| Rgba([(y * 2 + x) as u8 * 10, 0, 0, 255]))
    }

    fn reds(picture: &RgbaImage) -> (u32, u32, Vec<u8>) {
        (picture.width(), picture.height(), picture.pixels().map(|p| p.0[0] / 10).collect())
    }

    #[test]
    fn turns_and_mirrors_do_what_is_seen() {
        let mut r = Recipe::default();
        r.turn(true);
        assert_eq!(reds(&r.apply(&dots())), (3, 2, vec![4, 2, 0, 5, 3, 1]));
        r.mirror();
        assert_eq!(reds(&r.apply(&dots())), (3, 2, vec![0, 2, 4, 1, 3, 5]));
        // Turned after the mirror, it still goes to the right on screen.
        r.turn(true);
        assert_eq!(reds(&r.apply(&dots())), (2, 3, vec![1, 0, 3, 2, 5, 4]));
        assert_eq!(r.size((2, 3)), (2, 3));
    }

    #[test]
    fn the_part_goes_along_with_the_picture() {
        let mut r = Recipe { part: [0., 0., 0.5, 1. / 3.], ..Default::default() };
        assert_eq!(reds(&r.apply(&dots())), (1, 1, vec![0]));
        r.turn(true);
        assert_eq!(reds(&r.apply(&dots())), (1, 1, vec![0]));
        r.mirror();
        assert_eq!(reds(&r.apply(&dots())), (1, 1, vec![0]));
        r.turn(false);
        assert_eq!(reds(&r.apply(&dots())), (1, 1, vec![0]));
        r.shape((200, 100), Some(1.));
        assert_eq!(Recipe { turns: 0, ..r }.part[1], 0.);
    }

    #[test]
    fn colours_change_as_told() {
        let grey = RgbaImage::from_pixel(1, 1, Rgba([100, 100, 100, 7]));
        let one = |r: Recipe, p: &RgbaImage| r.apply(p).get_pixel(0, 0).0;
        assert_eq!(one(Recipe::default(), &grey), [100, 100, 100, 7]);
        assert!(one(Recipe { light: 0.5, ..Default::default() }, &grey)[0] > 120);
        assert!(one(Recipe { contrast: 0.5, ..Default::default() }, &grey)[0] < 95);
        let red = RgbaImage::from_pixel(1, 1, Rgba([200, 0, 0, 255]));
        let [r, g, b, _] = one(Recipe { colour: -1., ..Default::default() }, &red);
        assert!(r == g && g == b);
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_mode_and_its_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("viewer-mode-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let (real, link) = (dir.join("real/mar.png"), dir.join("mar.png"));
        dots().save(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut r = Recipe::default();
        r.turn(true);
        write(&read(&link).unwrap(), &r, &link).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(read(&real).unwrap().picture.dimensions(), (3, 2));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o7777, 0o600);
        assert_eq!(std::fs::read_dir(dir.join("real")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_is_saved_and_named() {
        let dir = std::env::temp_dir().join(format!("viewer-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("mar.png");
        dots().save(&from).unwrap();
        let mut r = Recipe::default();
        r.turn(true);
        let original = read(&from).unwrap();
        for end in ["png", "jpg", "webp", "bmp", "tif"] {
            let to = dir.join(format!("out.{end}"));
            write(&original, &r, &to).unwrap();
            assert_eq!(read(&to).unwrap().picture.dimensions(), (3, 2), "{end}");
        }
        assert_eq!(reds(&read(&dir.join("out.webp")).unwrap().picture).2, [4, 2, 0, 5, 3, 1]);
        assert!(write(&original, &r, &dir.join("out.gif")).is_err());
        assert_eq!(copy_name(&from), dir.join("mar 2.png"));
        std::fs::write(dir.join("mar 2.png"), "").unwrap();
        assert_eq!(copy_name(&from), dir.join("mar 3.png"));
        assert_eq!(copy_name(&dir.join("a.gif")), dir.join("a 2.png"));
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.path().extension().is_some_and(|x| x == "part")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
