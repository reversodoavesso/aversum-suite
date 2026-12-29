//! Local/external staging provider and inline review preview loader for Ignera Muse.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, bail, ensure};
use creative::draft::TEMP_PREFIX;
use creative::{CodexDoc, Proposal, ProposalKind, SceneDoc, SceneNode};
use gpui::RenderImage;

/// Ordered list of proposal kinds cycled by the left-rail selector.
pub const ALL_KINDS: [ProposalKind; 6] = [
    ProposalKind::Concept,
    ProposalKind::Texture,
    ProposalKind::Vector,
    ProposalKind::AudioCue,
    ProposalKind::Dialogue,
    ProposalKind::ScenePatch,
];

/// File extension matching each `ProposalKind`.
pub fn extension_for(kind: ProposalKind) -> &'static str {
    match kind {
        ProposalKind::Concept | ProposalKind::Texture => "png",
        ProposalKind::Vector => "svg",
        ProposalKind::AudioCue => "wav",
        ProposalKind::Dialogue => "codex.json",
        ProposalKind::ScenePatch => "scene.json",
    }
}

/// Infer a `ProposalKind` from a target relative path extension.
pub fn kind_from_path(rel_path: &str, preferred: ProposalKind) -> ProposalKind {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".codex.json") {
        ProposalKind::Dialogue
    } else if lower.ends_with(".scene.json") {
        ProposalKind::ScenePatch
    } else if lower.ends_with(".svg") {
        ProposalKind::Vector
    } else if lower.ends_with(".wav") {
        ProposalKind::AudioCue
    } else if lower.ends_with(".png") {
        if matches!(preferred, ProposalKind::Texture) {
            ProposalKind::Texture
        } else {
            ProposalKind::Concept
        }
    } else {
        preferred
    }
}

/// Return the next `ProposalKind` in `ALL_KINDS`.
pub fn next_kind(kind: ProposalKind) -> ProposalKind {
    let idx = ALL_KINDS.iter().position(|k| *k == kind).unwrap_or(0);
    ALL_KINDS[(idx + 1) % ALL_KINDS.len()]
}

/// Human-readable label for a `ProposalKind`.
pub fn kind_label(kind: ProposalKind) -> &'static str {
    match kind {
        ProposalKind::Concept => t!("Conceito"),
        ProposalKind::Texture => t!("Textura"),
        ProposalKind::Vector => t!("Vetor"),
        ProposalKind::AudioCue => t!("Áudio"),
        ProposalKind::Dialogue => t!("Diálogo"),
        ProposalKind::ScenePatch => t!("Cena"),
    }
}

/// Generate a staged artifact for `proposal` inside `root`.
///
/// If `AVERSUM_IGNERA_PROVIDER_CMD` is set to a non-empty executable path, spawns it
/// with the serialized proposal JSON on stdin and verifies it exits 0 and writes a
/// valid non-empty file strictly inside `root` at `proposal.target_rel_path`.
/// Otherwise generates a deterministic local artifact seeded from the prompt hash.
pub fn generate_staged_artifact(root: &Path, proposal: &Proposal) -> anyhow::Result<PathBuf> {
    let dest = creative::library::resolve(root, &proposal.target_rel_path)?;

    if let Ok(cmd) = std::env::var("AVERSUM_IGNERA_PROVIDER_CMD") {
        let cmd = cmd.trim();
        if !cmd.is_empty() {
            return run_external_provider(root, &dest, cmd, proposal);
        }
    }

    let bytes = build_local_artifact(proposal)?;
    ensure!(!bytes.is_empty(), "generated artifact is empty");
    write_atomic(&dest, &bytes)?;
    Ok(dest)
}

fn run_external_provider(
    root: &Path,
    dest: &Path,
    cmd: &str,
    proposal: &Proposal,
) -> anyhow::Result<PathBuf> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec(proposal)?;
    let mut child = Command::new(cmd)
        .env("AVERSUM_PROJECT_ROOT", root)
        .env("AVERSUM_OUTPUT_PATH", dest)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn external provider `{cmd}`"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&payload)?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "external provider `{cmd}` exited with {}: {}",
            output.status,
            stderr.trim()
        );
    }

    let resolved = creative::library::resolve(root, &proposal.target_rel_path)?;
    let canon_root = root.canonicalize()?;
    let canon_dest = resolved
        .canonicalize()
        .context("external provider did not create the target file")?;
    ensure!(
        canon_dest.starts_with(&canon_root) && canon_dest.is_file(),
        "external provider output is missing or outside project root"
    );
    let len = std::fs::metadata(&canon_dest)?.len();
    ensure!(len > 0, "external provider produced an empty file");
    Ok(resolved)
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let parent = dest
        .parent()
        .context("target path has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

fn seed_bytes(prompt: &str) -> [u8; 32] {
    let hex = creative::sha2_bytes(prompt.as_bytes());
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let start = i * 2;
        *slot = u8::from_str_radix(&hex[start..start + 2], 16).unwrap_or(0);
    }
    out
}

fn seed_u32(seed: &[u8; 32], offset: usize) -> u32 {
    let i = offset % 29;
    u32::from_le_bytes([seed[i], seed[i + 1], seed[i + 2], seed[i + 3]])
}

fn build_local_artifact(proposal: &Proposal) -> anyhow::Result<Vec<u8>> {
    let seed = seed_bytes(&proposal.prompt);
    match proposal.kind {
        ProposalKind::Concept => encode_procedural_png(&seed, false),
        ProposalKind::Texture => encode_procedural_png(&seed, true),
        ProposalKind::Vector => Ok(build_svg(&seed, &proposal.prompt).into_bytes()),
        ProposalKind::AudioCue => Ok(build_wav(&seed)),
        ProposalKind::Dialogue => build_dialogue_json(&seed, proposal),
        ProposalKind::ScenePatch => build_scene_json(&seed, proposal),
    }
}

fn encode_procedural_png(seed: &[u8; 32], tileable: bool) -> anyhow::Result<Vec<u8>> {
    const W: u32 = 256;
    const H: u32 = 256;
    let c1 = [seed[0], seed[1], seed[2]];
    let c2 = [seed[3], seed[4], seed[5]];
    let c3 = [
        seed[6].saturating_add(48),
        seed[7].saturating_add(36),
        seed[8].saturating_add(64),
    ];
    let cx = 64.0 + (f32::from(seed[9]) / 255.0) * 128.0;
    let cy = 64.0 + (f32::from(seed[10]) / 255.0) * 128.0;
    let radius = 32.0 + (f32::from(seed[11]) / 255.0) * 56.0;
    let freq = 2.0 + f32::from(seed[12] % 5);

    let img = image::RgbaImage::from_fn(W, H, |x, y| {
        let u = x as f32 / W as f32;
        let v = y as f32 / H as f32;
        let mix_t = if tileable {
            let tau = std::f32::consts::TAU;
            0.5 + 0.25 * (u * freq * tau).sin() + 0.25 * (v * freq * tau).cos()
        } else {
            (u * 0.6 + v * 0.4).clamp(0.0, 1.0)
        };
        let mut r = c1[0] as f32 * (1.0 - mix_t) + c2[0] as f32 * mix_t;
        let mut g = c1[1] as f32 * (1.0 - mix_t) + c2[1] as f32 * mix_t;
        let mut b = c1[2] as f32 * (1.0 - mix_t) + c2[2] as f32 * mix_t;

        if tileable {
            let cell_x = (x + u32::from(seed[13])) % 32;
            let cell_y = (y + u32::from(seed[14])) % 32;
            if cell_x == 0 || cell_y == 0 {
                r = r * 0.55 + c3[0] as f32 * 0.45;
                g = g * 0.55 + c3[1] as f32 * 0.45;
                b = b * 0.55 + c3[2] as f32 * 0.45;
            }
        } else {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < radius {
                let k = (1.0 - dist / radius).powf(0.6);
                r = r * (1.0 - k) + c3[0] as f32 * k;
                g = g * (1.0 - k) + c3[1] as f32 * k;
                b = b * (1.0 - k) + c3[2] as f32 * k;
            }
        }

        image::Rgba([
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
            255,
        ])
    });

    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

fn hex_color(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_svg(seed: &[u8; 32], prompt: &str) -> String {
    let bg = hex_color(seed[0] / 3 + 18, seed[1] / 3 + 18, seed[2] / 3 + 24);
    let p1 = hex_color(seed[3], seed[4], seed[5]);
    let p2 = hex_color(seed[6], seed[7], seed[8]);
    let p3 = hex_color(
        seed[9].saturating_add(40),
        seed[10].saturating_add(40),
        seed[11].saturating_add(40),
    );
    let cx = 64 + u32::from(seed[12]) * 128 / 255;
    let cy = 64 + u32::from(seed[13]) * 128 / 255;
    let r = 36 + u32::from(seed[14]) * 44 / 255;
    let rx = 20 + u32::from(seed[15]) * 96 / 255;
    let ry = 24 + u32::from(seed[16]) * 96 / 255;
    let title = escape_xml(prompt.trim());

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <title>{title}</title>
  <rect width="256" height="256" fill="{bg}"/>
  <circle cx="{cx}" cy="{cy}" r="{r}" fill="{p1}" fill-opacity="0.88"/>
  <rect x="{rx}" y="{ry}" width="112" height="64" rx="14" fill="{p2}" fill-opacity="0.72"/>
  <polygon points="32,216 128,{top} 224,216" fill="{p3}" fill-opacity="0.65"/>
</svg>
"##,
        top = 80 + u32::from(seed[17]) * 72 / 255,
    )
}

fn build_wav(seed: &[u8; 32]) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 48_000;
    const SAMPLES: usize = SAMPLE_RATE as usize; // 1.0 s
    let raw_seed = seed_u32(seed, 0);
    let env = creative::synth_preview_wave(raw_seed, 128);
    let base_hz = 165.0 + (f32::from(seed[4]) / 255.0) * 330.0;
    let fifth_hz = base_hz * 1.498_307_1;
    let mut pcm = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let t = i as f32 / SAMPLE_RATE as f32;
        let bucket = (i * env.len()) / SAMPLES;
        let amp = env.get(bucket).copied().unwrap_or(0.5);
        let fade_in = (t * 25.0).min(1.0);
        let fade_out = ((1.0 - t) * 18.0).clamp(0.0, 1.0);
        let osc = 0.65 * (std::f32::consts::TAU * base_hz * t).sin()
            + 0.35 * (std::f32::consts::TAU * fifth_hz * t).sin();
        pcm.push((osc * amp * fade_in * fade_out * 0.85).clamp(-1.0, 1.0));
    }
    creative::encode_wav_pcm16(SAMPLE_RATE, 1, &pcm)
}

fn build_dialogue_json(seed: &[u8; 32], proposal: &Proposal) -> anyhow::Result<Vec<u8>> {
    let mut doc = CodexDoc::new(format!("Ignera · {}", proposal.id));
    let prompt_text = proposal.prompt.trim();
    let speaker = if seed[0] % 2 == 0 {
        "Narrador"
    } else {
        "Guia"
    };
    doc.add_dialogue(
        "d-1",
        speaker,
        if prompt_text.is_empty() {
            "Diálogo inicial gerado pela Ignera Muse."
        } else {
            prompt_text
        },
        None,
    );
    Ok(serde_json::to_vec_pretty(&doc)?)
}

fn build_scene_json(seed: &[u8; 32], proposal: &Proposal) -> anyhow::Result<Vec<u8>> {
    let mut doc = SceneDoc {
        name: format!("Ignera · {}", proposal.id),
        timecycle: if seed[0] % 3 == 0 {
            "dusk".into()
        } else if seed[0] % 3 == 1 {
            "night".into()
        } else {
            "day".into()
        },
        ..SceneDoc::default()
    };
    let pos_x = (f32::from(seed[1]) / 255.0 - 0.5) * 6.0;
    let pos_z = (f32::from(seed[2]) / 255.0 - 0.5) * 6.0;
    let scale = 0.75 + (f32::from(seed[3]) / 255.0) * 1.25;
    doc.nodes.push(SceneNode {
        id: format!("node-{}", proposal.id),
        name: if proposal.prompt.trim().is_empty() {
            "Staged Prop".into()
        } else {
            proposal.prompt.trim().chars().take(48).collect()
        },
        position: [pos_x, 0.0, pos_z],
        rotation_deg: [0.0, f32::from(seed[4]) * 360.0 / 255.0, 0.0],
        scale: [scale, scale, scale],
        asset_id: None,
    });
    Ok(serde_json::to_vec_pretty(&doc)?)
}

/// Decoded preview data ready to render inline inside the proposal card.
pub enum ReviewPreview {
    Image(Arc<RenderImage>),
    Wave {
        peaks: Arc<[f32]>,
        sample_rate: u32,
        duration_secs: f32,
    },
    Text(String),
    Missing,
    Error(String),
}

const MAX_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TEXT_PREVIEW_CHARS: usize = 1200;

/// Load an inline review preview for `proposal` off the UI thread.
pub fn load_preview(root: &Path, proposal: &Proposal) -> ReviewPreview {
    let rel = proposal
        .preview_path
        .as_deref()
        .unwrap_or(&proposal.target_rel_path);
    let resolved = match creative::library::resolve(root, rel) {
        Ok(p) => p,
        Err(e) => return ReviewPreview::Error(e.to_string()),
    };
    if !resolved.is_file() {
        return ReviewPreview::Missing;
    }
    let meta = match std::fs::metadata(&resolved) {
        Ok(m) => m,
        Err(e) => return ReviewPreview::Error(e.to_string()),
    };
    if meta.len() == 0 {
        return ReviewPreview::Missing;
    }
    if meta.len() > MAX_PREVIEW_BYTES {
        return ReviewPreview::Error(format!("preview too large ({} bytes)", meta.len()));
    }
    let bytes = match std::fs::read(&resolved) {
        Ok(b) => b,
        Err(e) => return ReviewPreview::Error(e.to_string()),
    };

    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".svg") {
        match decode_svg_preview(&bytes) {
            Ok(img) => ReviewPreview::Image(img),
            Err(e) => ReviewPreview::Error(e.to_string()),
        }
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
    {
        match decode_raster_preview(&bytes) {
            Ok(img) => ReviewPreview::Image(img),
            Err(e) => ReviewPreview::Error(e.to_string()),
        }
    } else if lower.ends_with(".wav") {
        match decode_wav_preview(&bytes, 96) {
            Ok((peaks, sample_rate, duration_secs)) => ReviewPreview::Wave {
                peaks: peaks.into(),
                sample_rate,
                duration_secs,
            },
            Err(e) => ReviewPreview::Error(e.to_string()),
        }
    } else {
        let text = if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned())
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let snippet: String = text.chars().take(MAX_TEXT_PREVIEW_CHARS).collect();
        ReviewPreview::Text(snippet)
    }
}

fn rgba_to_render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    // GPUI RenderImage expects BGRA byte order.
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}

fn decode_raster_preview(bytes: &[u8]) -> anyhow::Result<Arc<RenderImage>> {
    let img = image::load_from_memory(bytes)?.into_rgba8();
    Ok(rgba_to_render_image(img))
}

fn decode_svg_preview(bytes: &[u8]) -> anyhow::Result<Arc<RenderImage>> {
    use resvg::{tiny_skia, usvg};
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(bytes, &options)?;
    let size = tree.size().to_int_size();
    let w = size.width().clamp(1, 512);
    let h = size.height().clamp(1, 512);
    let sx = w as f32 / tree.size().width().max(1.0);
    let sy = h as f32 / tree.size().height().max(1.0);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).context("invalid SVG preview size")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    let mut data = pixmap.take();
    // tiny_skia outputs premultiplied RGBA; swap R/B for GPUI BGRA.
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let bgra = image::RgbaImage::from_raw(w, h, data).context("failed to build SVG image buffer")?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(bgra)])))
}

fn decode_wav_preview(bytes: &[u8], buckets: usize) -> anyhow::Result<(Vec<f32>, u32, f32)> {
    ensure!(bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE", "invalid WAV header");
    let mut pos = 12;
    let mut sample_rate = 48_000_u32;
    let mut channels = 1_u16;
    let mut bits_per_sample = 16_u16;
    let mut data: &[u8] = &[];
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - pos >= 16 {
            channels = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]).max(1);
            sample_rate = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]).max(1);
            bits_per_sample = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
        } else if id == b"data" {
            data = &bytes[pos..end];
            break;
        }
        pos = end + (size % 2);
    }
    ensure!(bits_per_sample == 16 && !data.is_empty(), "unsupported WAV format");
    let sample_count = data.len() / 2;
    let frames = sample_count / usize::from(channels);
    let duration_secs = frames as f32 / sample_rate as f32;
    let buckets = buckets.max(1);
    let mut peaks = vec![0.0_f32; buckets];
    for i in 0..sample_count {
        let s = i16::from_le_bytes([data[i * 2], data[i * 2 + 1]]) as f32 / i16::MAX as f32;
        let b = (i * buckets) / sample_count.max(1);
        let p = &mut peaks[b.min(buckets - 1)];
        *p = p.max(s.abs());
    }
    Ok((peaks, sample_rate, duration_secs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use creative::{AppId, ApprovalStatus};

    fn make_proposal(id: &str, kind: ProposalKind, prompt: &str) -> Proposal {
        Proposal {
            id: id.into(),
            source_app: AppId::Ignera,
            agent_name: "local".into(),
            kind,
            target_rel_path: format!(".aversum/staging/{id}.{}", extension_for(kind)),
            preview_path: None,
            prompt: prompt.into(),
            status: ApprovalStatus::Pending,
            reviewer_note: String::new(),
            created_unix: 0,
        }
    }

    #[test]
    fn local_provider_generates_valid_staged_artifacts_for_all_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        for (i, kind) in ALL_KINDS.into_iter().enumerate() {
            let p = make_proposal(&format!("p-{i}"), kind, "harbor lantern fog");
            let path = generate_staged_artifact(root, &p).unwrap();
            assert!(path.starts_with(root));
            let bytes = std::fs::read(&path).unwrap();
            assert!(!bytes.is_empty());

            match kind {
                ProposalKind::Concept | ProposalKind::Texture => {
                    let img = image::load_from_memory(&bytes).unwrap().to_rgba8();
                    assert_eq!(img.dimensions(), (256, 256));
                }
                ProposalKind::Vector => {
                    let text = std::str::from_utf8(&bytes).unwrap();
                    assert!(text.contains("<svg") && text.contains("</svg>"));
                    resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default()).unwrap();
                }
                ProposalKind::AudioCue => {
                    assert_eq!(&bytes[0..4], b"RIFF");
                    assert_eq!(&bytes[8..12], b"WAVE");
                    let (peaks, sr, dur) = decode_wav_preview(&bytes, 64).unwrap();
                    assert_eq!(sr, 48_000);
                    assert!((dur - 1.0).abs() < 0.01);
                    assert!(peaks.iter().any(|v| *v > 0.05));
                }
                ProposalKind::Dialogue => {
                    let doc: CodexDoc = serde_json::from_slice(&bytes).unwrap();
                    assert!(!doc.dialogues.is_empty());
                    assert_eq!(doc.dialogues[0].line, "harbor lantern fog");
                }
                ProposalKind::ScenePatch => {
                    let doc: SceneDoc = serde_json::from_slice(&bytes).unwrap();
                    assert!(!doc.nodes.is_empty());
                }
            }
        }

        // Reject path traversal.
        let mut bad = make_proposal("bad", ProposalKind::Concept, "escape");
        bad.target_rel_path = "../escape.png".into();
        assert!(generate_staged_artifact(root, &bad).is_err());

        // Determinism check for identical prompt.
        let a = make_proposal("det-a", ProposalKind::Texture, "cobblestone wet");
        let b = make_proposal("det-b", ProposalKind::Texture, "cobblestone wet");
        let pa = generate_staged_artifact(root, &a).unwrap();
        let pb = generate_staged_artifact(root, &b).unwrap();
        assert_eq!(std::fs::read(pa).unwrap(), std::fs::read(pb).unwrap());
    }
}
