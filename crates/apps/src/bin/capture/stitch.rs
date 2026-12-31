//! Pure vertical scrolling screenshot stitcher with sticky header/footer detection.
//!
//! Compares two consecutive captured [`Frame`]s of equal width:
//! 1. Measures identical top rows (sticky header) and identical bottom rows (sticky footer).
//! 2. Searches the scrollable middle band for the best vertical overlap using downsampled row SAD,
//!    verified against a tight per-channel tolerance.
//! 3. Produces a single stitched [`Frame`] keeping the sticky header once at the top, appending
//!    only newly revealed scrolled rows, and keeping the sticky footer once at the bottom.

use rf_win::snip::frame::Frame;

/// Maximum fraction of a frame height treated as a sticky header or footer.
const MAX_STICKY_FRAC: usize = 3;
/// Average per-channel RGB error tolerance for a row match.
const MATCH_TOL: u64 = 6;
/// Minimum overlap height in rows required to stitch instead of appending.
const MIN_OVERLAP_ROWS: usize = 8;
/// Horizontal sampling stride for fast overlap matching.
const X_STEP: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StitchResult {
    /// Successfully stitched `next` onto the bottom of `base`.
    Stitched(Frame),
    /// The scrollable middle band did not move (`next` matches the end of the scroll).
    IdenticalEnd,
    /// No reliable overlap was found; the new scrollable band was appended directly.
    NoOverlapAppended(Frame),
    /// The two frames have different widths or invalid buffers.
    WidthMismatch,
}

fn row_slice(frame: &Frame, y: usize) -> &[u8] {
    let stride = frame.width as usize * 4;
    let start = y * stride;
    &frame.bgra[start..start + stride]
}

fn row_diff(a: &[u8], b: &[u8], width: usize, step: usize) -> u64 {
    let mut sum = 0u64;
    let mut count = 0u64;
    let mut x = 0usize;
    while x < width {
        let o = x * 4;
        sum += (a[o] as i32 - b[o] as i32).unsigned_abs() as u64
            + (a[o + 1] as i32 - b[o + 1] as i32).unsigned_abs() as u64
            + (a[o + 2] as i32 - b[o + 2] as i32).unsigned_abs() as u64;
        count += 3;
        x += step;
    }
    if count == 0 { 0 } else { sum / count }
}

fn rows_match(a: &Frame, ya: usize, b: &Frame, yb: usize, tol: u64) -> bool {
    row_diff(row_slice(a, ya), row_slice(b, yb), a.width as usize, X_STEP) <= tol
}

fn detect_sticky_header(base: &Frame, next: &Frame) -> usize {
    let h = base.height.min(next.height) as usize;
    let limit = (h / MAX_STICKY_FRAC).min(h);
    let mut header = 0;
    while header < limit && rows_match(base, header, next, header, 1) {
        header += 1;
    }
    // Only treat a band as a genuine sticky header if it is not identical all the way down.
    if header >= h / 2 { 0 } else { header }
}

fn detect_sticky_footer(base: &Frame, next: &Frame, header: usize) -> usize {
    let bh = base.height as usize;
    let nh = next.height as usize;
    let min_h = bh.min(nh);
    let limit = (min_h / MAX_STICKY_FRAC).min(min_h.saturating_sub(header + 1));
    let mut footer = 0;
    while footer < limit && rows_match(base, bh - 1 - footer, next, nh - 1 - footer, 1) {
        footer += 1;
    }
    footer
}

/// Checks if the entire scrollable region of `next` is identical to the bottom of `base`.
fn is_identical_scroll(base: &Frame, next: &Frame, header: usize, footer: usize) -> bool {
    let bh = base.height as usize;
    let nh = next.height as usize;
    let scroll_h = nh.saturating_sub(header + footer);
    if scroll_h == 0 || bh < scroll_h + header + footer {
        return false;
    }
    let base_start = bh - footer - scroll_h;
    let step = (scroll_h / 32).max(1);
    let mut y = 0;
    while y < scroll_h {
        if !rows_match(base, base_start + y, next, header + y, 1) {
            return false;
        }
        y += step;
    }
    true
}

fn build_frame(base: &Frame, next: &Frame, header: usize, footer: usize, overlap: usize) -> Frame {
    let w = base.width as usize;
    let stride = w * 4;
    let bh = base.height as usize;
    let nh = next.height as usize;
    let base_body_end = bh.saturating_sub(footer);
    let next_body_start = (header + overlap).min(nh.saturating_sub(footer));
    let next_body_end = nh.saturating_sub(footer);
    let total_h = base_body_end + next_body_end.saturating_sub(next_body_start) + footer;
    let mut bgra = Vec::with_capacity(total_h * stride);
    bgra.extend_from_slice(&base.bgra[..base_body_end * stride]);
    if next_body_end > next_body_start {
        bgra.extend_from_slice(&next.bgra[next_body_start * stride..next_body_end * stride]);
    }
    if footer > 0 {
        bgra.extend_from_slice(&next.bgra[(nh - footer) * stride..nh * stride]);
    }
    Frame { width: base.width, height: total_h as u32, bgra }
}

/// Stitches `next` below `base`, detecting repeated sticky headers/footers and vertical overlap.
pub fn stitch_frames(base: &Frame, next: &Frame) -> StitchResult {
    if !base.is_consistent() || !next.is_consistent() || base.width != next.width || base.width == 0 {
        return StitchResult::WidthMismatch;
    }
    let bh = base.height as usize;
    let nh = next.height as usize;
    if bh < 4 || nh < 4 {
        return StitchResult::WidthMismatch;
    }

    let header = detect_sticky_header(base, next);
    let footer = detect_sticky_footer(base, next, header);

    if is_identical_scroll(base, next, header, footer) {
        return StitchResult::IdenticalEnd;
    }

    let base_body_end = bh.saturating_sub(footer);
    let next_body_len = nh.saturating_sub(header + footer);
    if next_body_len == 0 {
        return StitchResult::IdenticalEnd;
    }

    let max_overlap = next_body_len.min(base_body_end.saturating_sub(header));
    if max_overlap < MIN_OVERLAP_ROWS {
        return StitchResult::NoOverlapAppended(build_frame(base, next, header, footer, 0));
    }

    // Try candidate overlaps from largest to smallest so the tightest real scroll wins.
    let mut best: Option<(usize, u64)> = None;
    for overlap in (MIN_OVERLAP_ROWS..=max_overlap).rev() {
        let base_start = base_body_end - overlap;
        let sample_count = overlap.min(24);
        let step = (overlap / sample_count).max(1);
        let mut total_diff = 0u64;
        let mut samples = 0u64;
        let mut y = 0;
        let mut abort = false;
        while y < overlap {
            let d = row_diff(
                row_slice(base, base_start + y),
                row_slice(next, header + y),
                base.width as usize,
                X_STEP,
            );
            total_diff += d;
            samples += 1;
            if d > MATCH_TOL * 3 {
                abort = true;
                break;
            }
            y += step;
        }
        if abort || samples == 0 {
            continue;
        }
        let mean = total_diff / samples;
        if mean <= MATCH_TOL {
            // Confirm on dense full-width pass before accepting.
            let mut full_bad = false;
            let check_step = (overlap / 48).max(1);
            let mut cy = 0;
            while cy < overlap {
                let d = row_diff(
                    row_slice(base, base_start + cy),
                    row_slice(next, header + cy),
                    base.width as usize,
                    1,
                );
                if d > MATCH_TOL {
                    full_bad = true;
                    break;
                }
                cy += check_step;
            }
            if !full_bad {
                if mean == 0 {
                    // Check if the remaining scrolled portion adds anything new.
                    if header + overlap >= nh.saturating_sub(footer) {
                        return StitchResult::IdenticalEnd;
                    }
                    return StitchResult::Stitched(build_frame(base, next, header, footer, overlap));
                }
                if best.is_none_or(|(_, b)| mean < b) {
                    best = Some((overlap, mean));
                }
            }
        }
    }

    if let Some((overlap, _)) = best {
        if header + overlap >= nh.saturating_sub(footer) {
            return StitchResult::IdenticalEnd;
        }
        StitchResult::Stitched(build_frame(base, next, header, footer, overlap))
    } else {
        StitchResult::NoOverlapAppended(build_frame(base, next, header, footer, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_color(y: usize) -> [u8; 4] {
        // Distinct pseudo-random per-row colour so overlaps are unambiguous.
        let v = (y as u32).wrapping_mul(2654435761);
        [
            (v & 0xFF) as u8,
            ((v >> 8) & 0xFF) as u8,
            ((v >> 16) & 0xFF) as u8,
            255,
        ]
    }

    fn make_frame(width: u32, rows: &[[u8; 4]]) -> Frame {
        let mut bgra = Vec::with_capacity(width as usize * rows.len() * 4);
        for &c in rows {
            for _ in 0..width {
                bgra.extend_from_slice(&c);
            }
        }
        Frame { width, height: rows.len() as u32, bgra }
    }

    #[test]
    fn stitches_exact_overlap_without_duplicating_rows() {
        let content: Vec<[u8; 4]> = (0..120).map(row_color).collect();
        let a = make_frame(32, &content[0..80]);
        let b = make_frame(32, &content[40..120]);
        let StitchResult::Stitched(out) = stitch_frames(&a, &b) else {
            panic!("expected stitched result");
        };
        assert_eq!(out.width, 32);
        assert_eq!(out.height, 120);
        for y in 0..120 {
            assert_eq!(out.pixel(0, y as u32), content[y], "mismatch at row {y}");
        }
    }

    #[test]
    fn preserves_sticky_header_and_footer_once() {
        let header: Vec<[u8; 4]> = (0..10).map(|i| [20, 20, 200 + i as u8, 255]).collect();
        let footer: Vec<[u8; 4]> = (0..8).map(|i| [200 + i as u8, 20, 20, 255]).collect();
        let body: Vec<[u8; 4]> = (0..100).map(|i| row_color(i + 500)).collect();

        let mut rows_a = header.clone();
        rows_a.extend_from_slice(&body[0..60]);
        rows_a.extend_from_slice(&footer);

        let mut rows_b = header.clone();
        rows_b.extend_from_slice(&body[30..90]);
        rows_b.extend_from_slice(&footer);

        let a = make_frame(32, &rows_a);
        let b = make_frame(32, &rows_b);
        let StitchResult::Stitched(out) = stitch_frames(&a, &b) else {
            panic!("expected stitched result with sticky header/footer");
        };
        assert_eq!(out.height, (header.len() + 90 + footer.len()) as u32);
        assert_eq!(out.pixel(0, 0), header[0]);
        assert_eq!(out.pixel(0, 10), body[0]);
        assert_eq!(out.pixel(0, 10 + 89), body[89]);
        assert_eq!(out.pixel(0, 10 + 90), footer[0]);
    }

    #[test]
    fn identical_frame_returns_end_and_width_mismatch_rejected() {
        let rows: Vec<[u8; 4]> = (0..60).map(row_color).collect();
        let a = make_frame(32, &rows);
        assert_eq!(stitch_frames(&a, &a), StitchResult::IdenticalEnd);

        let narrow = make_frame(16, &rows);
        assert_eq!(stitch_frames(&a, &narrow), StitchResult::WidthMismatch);
    }

    #[test]
    fn disjoint_frames_append_cleanly() {
        let content: Vec<[u8; 4]> = (0..120).map(row_color).collect();
        let a = make_frame(32, &content[0..60]);
        let b = make_frame(32, &content[60..120]);
        let StitchResult::NoOverlapAppended(out) = stitch_frames(&a, &b) else {
            panic!("expected NoOverlapAppended");
        };
        assert_eq!(out.height, 120);
    }
}
