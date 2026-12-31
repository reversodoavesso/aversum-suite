//! Strict, bounds-checked, zero-dependency pure-Rust reader for Adobe Photoshop (`.psd`)
//! flattened composite images.
//!
//! Supported subset:
//! - PSD signature `8BPS`, version `1` (classic PSD; rejects PSB v2 cleanly)
//! - 8-bit depth (`bits_per_channel == 8`)
//! - RGB color mode (`color_mode == 3`) with 3 (RGB) or 4+ (RGBA, first 4 channels read) channels
//! - Image data compression: `0` (Raw) and `1` (PackBits RLE)
//!
//! Unsupported modes (CMYK, Lab, Indexed, 16/32-bit, ZIP compression, PSB) return explicit errors
//! without panicking or allocating unbounded buffers.

use anyhow::{Result, bail, ensure};

/// Maximum decoded image dimension accepted per side to prevent OOM on crafted headers.
pub const MAX_PSD_DIM: u32 = 16_384;
/// Maximum total decoded RGBA byte buffer size (256 MiB).
const MAX_RGBA_BYTES: usize = 256 * 1024 * 1024;

/// Decoded flattened composite image from a `.psd` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PsdImage {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8 pixel buffer (`width * height * 4`).
    pub rgba: Vec<u8>,
}

fn read_u16_be(data: &[u8], off: &mut usize) -> Result<u16> {
    let slice = data.get(*off..*off + 2).ok_or_else(|| anyhow::anyhow!("truncated PSD file"))?;
    *off += 2;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(data: &[u8], off: &mut usize) -> Result<u32> {
    let slice = data.get(*off..*off + 4).ok_or_else(|| anyhow::anyhow!("truncated PSD file"))?;
    *off += 4;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn skip_section(data: &[u8], off: &mut usize, name: &str) -> Result<()> {
    let len = read_u32_be(data, off)? as usize;
    let end = off.checked_add(len).ok_or_else(|| anyhow::anyhow!("PSD {name} length overflow"))?;
    ensure!(end <= data.len(), "truncated PSD {name} section");
    *off = end;
    Ok(())
}

/// Decodes one PackBits RLE scanline of exact expected length `expected`.
fn decode_packbits_row(src: &[u8], expected: usize, out: &mut [u8]) -> Result<()> {
    ensure!(out.len() == expected, "PackBits output buffer mismatch");
    let mut si = 0usize;
    let mut di = 0usize;
    while di < expected {
        let header = *src.get(si).ok_or_else(|| anyhow::anyhow!("truncated PackBits row"))? as i8;
        si += 1;
        if header >= 0 {
            let count = (header as usize) + 1;
            let bytes = src.get(si..si + count).ok_or_else(|| anyhow::anyhow!("truncated PackBits literal run"))?;
            ensure!(di + count <= expected, "PackBits literal run overflows row");
            out[di..di + count].copy_from_slice(bytes);
            si += count;
            di += count;
        } else if header != -128 {
            let count = (1 - i32::from(header)) as usize;
            let val = *src.get(si).ok_or_else(|| anyhow::anyhow!("truncated PackBits repeat byte"))?;
            si += 1;
            ensure!(di + count <= expected, "PackBits repeat run overflows row");
            out[di..di + count].fill(val);
            di += count;
        }
        // header == -128 is a PackBits no-op.
    }
    Ok(())
}

/// Decodes the flattened composite RGB/RGBA image from raw PSD bytes.
pub fn decode_psd_composite(data: &[u8]) -> Result<PsdImage> {
    ensure!(data.len() >= 26, "file is too small to be a PSD");
    ensure!(&data[0..4] == b"8BPS", "invalid PSD signature");
    let mut off = 4usize;
    let version = read_u16_be(data, &mut off)?;
    ensure!(version == 1, "unsupported PSD version {version} (only classic PSD v1 is supported)");
    // 6 reserved bytes
    off += 6;
    let channels = read_u16_be(data, &mut off)?;
    let height = read_u32_be(data, &mut off)?;
    let width = read_u32_be(data, &mut off)?;
    let depth = read_u16_be(data, &mut off)?;
    let color_mode = read_u16_be(data, &mut off)?;

    ensure!(width > 0 && height > 0 && width <= MAX_PSD_DIM && height <= MAX_PSD_DIM, "invalid PSD dimensions {width}x{height}");
    ensure!(depth == 8, "unsupported PSD bit depth {depth} (only 8-bit is supported)");
    ensure!(color_mode == 3, "unsupported PSD color mode {color_mode} (only RGB is supported)");
    ensure!(channels >= 3, "PSD RGB image must have at least 3 channels (found {channels})");

    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| anyhow::anyhow!("PSD pixel count overflow"))?;
    let rgba_len = pixels.checked_mul(4).ok_or_else(|| anyhow::anyhow!("PSD buffer size overflow"))?;
    ensure!(rgba_len <= MAX_RGBA_BYTES, "PSD composite image exceeds memory limit");

    // Color Mode Data, Image Resources, Layer and Mask Information
    skip_section(data, &mut off, "color mode data")?;
    skip_section(data, &mut off, "image resources")?;
    skip_section(data, &mut off, "layer and mask info")?;

    let compression = read_u16_be(data, &mut off)?;
    let used_channels = usize::from(channels.min(4));
    let mut planes = vec![vec![0u8; pixels]; used_channels];

    match compression {
        0 => {
            // Raw planar image data: all rows of channel 0, then channel 1, ...
            let total_plane_bytes = pixels
                .checked_mul(usize::from(channels))
                .ok_or_else(|| anyhow::anyhow!("PSD raw data overflow"))?;
            ensure!(off + total_plane_bytes <= data.len(), "truncated PSD raw image data");
            for ch in 0..used_channels {
                let start = off + ch * pixels;
                planes[ch].copy_from_slice(&data[start..start + pixels]);
            }
        }
        1 => {
            // PackBits RLE: table of u16 row byte counts for every (channel, row), then packed rows.
            let total_rows = usize::from(channels)
                .checked_mul(height as usize)
                .ok_or_else(|| anyhow::anyhow!("PSD row count overflow"))?;
            let counts_bytes = total_rows.checked_mul(2).ok_or_else(|| anyhow::anyhow!("PSD row table overflow"))?;
            ensure!(off + counts_bytes <= data.len(), "truncated PSD PackBits row count table");
            let mut row_lens = Vec::with_capacity(total_rows);
            for _ in 0..total_rows {
                row_lens.push(read_u16_be(data, &mut off)? as usize);
            }
            let w = width as usize;
            let h = height as usize;
            for ch in 0..usize::from(channels) {
                for y in 0..h {
                    let rlen = row_lens[ch * h + y];
                    let end = off.checked_add(rlen).ok_or_else(|| anyhow::anyhow!("PSD row length overflow"))?;
                    let src = data.get(off..end).ok_or_else(|| anyhow::anyhow!("truncated PSD PackBits row data"))?;
                    off = end;
                    if ch < used_channels {
                        let dst = &mut planes[ch][y * w..(y + 1) * w];
                        decode_packbits_row(src, w, dst)?;
                    }
                }
            }
        }
        other => bail!("unsupported PSD compression {other} (only Raw and PackBits RLE are supported)"),
    }

    let mut rgba = Vec::with_capacity(rgba_len);
    for i in 0..pixels {
        let r = planes[0][i];
        let g = planes[1][i];
        let b = planes[2][i];
        let a = if used_channels >= 4 { planes[3][i] } else { 255 };
        rgba.extend_from_slice(&[r, g, b, a]);
    }

    Ok(PsdImage { width, height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_psd(version: u16, channels: u16, width: u32, height: u32, depth: u16, color_mode: u16, compression: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"8BPS");
        out.extend_from_slice(&version.to_be_bytes());
        out.extend_from_slice(&[0u8; 6]);
        out.extend_from_slice(&channels.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&depth.to_be_bytes());
        out.extend_from_slice(&color_mode.to_be_bytes());
        // Empty color mode data, image resources, layer/mask info
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&compression.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn decodes_raw_rgb_and_rgba_psd_composites() {
        // 2x2 RGBA raw planes
        let body = [
            255, 0, 0, 255,   // R
            0, 255, 0, 255,   // G
            0, 0, 255, 0,     // B
            255, 200, 128, 64 // A
        ];
        let psd = build_psd(1, 4, 2, 2, 8, 3, 0, &body);
        let img = decode_psd_composite(&psd).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&img.rgba[4..8], &[0, 255, 0, 200]);
        assert_eq!(&img.rgba[8..12], &[0, 0, 255, 128]);
        assert_eq!(&img.rgba[12..16], &[255, 255, 0, 64]);
    }

    #[test]
    fn decodes_packbits_rle_psd_composite() {
        // 4x1 RGB, each row encoded as repeat run: header = -3 (repeat 4x), value
        let r_row = [(-3i8) as u8, 220u8];
        let g_row = [(-3i8) as u8, 110u8];
        let b_row = [(-3i8) as u8, 55u8];
        let mut body = Vec::new();
        for _ in 0..3 {
            body.extend_from_slice(&2u16.to_be_bytes());
        }
        body.extend_from_slice(&r_row);
        body.extend_from_slice(&g_row);
        body.extend_from_slice(&b_row);

        let psd = build_psd(1, 3, 4, 1, 8, 3, 1, &body);
        let img = decode_psd_composite(&psd).unwrap();
        assert_eq!((img.width, img.height), (4, 1));
        for x in 0..4 {
            assert_eq!(&img.rgba[x * 4..x * 4 + 4], &[220, 110, 55, 255]);
        }
    }

    #[test]
    fn rejects_invalid_truncated_and_unsupported_psd_files() {
        assert!(decode_psd_composite(b"not a psd").is_err());
        let psb = build_psd(2, 3, 2, 2, 8, 3, 0, &[0; 12]);
        assert!(decode_psd_composite(&psb).is_err());
        let cmyk = build_psd(1, 4, 2, 2, 8, 4, 0, &[0; 16]);
        assert!(decode_psd_composite(&cmyk).is_err());
        let bits16 = build_psd(1, 3, 2, 2, 16, 3, 0, &[0; 24]);
        assert!(decode_psd_composite(&bits16).is_err());
        let truncated = build_psd(1, 3, 2, 2, 8, 3, 0, &[0; 5]);
        assert!(decode_psd_composite(&truncated).is_err());
    }
}
