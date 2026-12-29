use anyhow::{Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use creative::{BrushStroke, Rgb, SurfaceDoc, apply_grade};
use image::{Rgba, RgbaImage};
use std::f32::consts::PI;

const MIN_DIM: u32 = 16;
const MAX_DIM: u32 = 4096;
const PREVIEW_MAX_W: u32 = 768;
const PREVIEW_MAX_H: u32 = 480;

/// Returns `true` when the document has either a base raster image or at least one layer stroke.
pub fn has_content(doc: &SurfaceDoc) -> bool {
    doc.raster.is_some() || doc.layers.iter().any(|layer| !layer.strokes.is_empty())
}

/// Returns the document canvas dimensions clamped to `16..=4096`.
pub fn canvas_dims(doc: &SurfaceDoc) -> (u32, u32) {
    (
        doc.canvas_size[0].clamp(MIN_DIM, MAX_DIM),
        doc.canvas_size[1].clamp(MIN_DIM, MAX_DIM),
    )
}

/// Composites the base raster (or transparent canvas), visible paint layers, and color grade.
pub fn composite(doc: &SurfaceDoc, preview: bool) -> Result<RgbaImage> {
    if !has_content(doc) {
        bail!("{}", t!("Importe uma imagem primeiro."));
    }

    let (mut rgba, orig_w, orig_h) = if let Some(b64) = doc.raster.as_deref() {
        let bytes = STANDARD.decode(b64)?;
        let mut source = super::raster::read(&bytes)?;
        let orig_w = source.width().clamp(1, MAX_DIM);
        let orig_h = source.height().clamp(1, MAX_DIM);
        if preview {
            source = source.thumbnail(PREVIEW_MAX_W, PREVIEW_MAX_H);
        }
        (source.into_rgba8(), orig_w, orig_h)
    } else {
        let (orig_w, orig_h) = canvas_dims(doc);
        let (w, h) = if preview && (orig_w > PREVIEW_MAX_W || orig_h > PREVIEW_MAX_H) {
            let scale = (PREVIEW_MAX_W as f32 / orig_w as f32)
                .min(PREVIEW_MAX_H as f32 / orig_h as f32);
            (
                ((orig_w as f32 * scale).round() as u32).max(1),
                ((orig_h as f32 * scale).round() as u32).max(1),
            )
        } else {
            (orig_w, orig_h)
        };
        (RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0])), orig_w, orig_h)
    };

    let scale_x = rgba.width() as f32 / orig_w.max(1) as f32;
    let scale_y = rgba.height() as f32 / orig_h.max(1) as f32;
    let radius_scale = scale_x.min(scale_y);

    for layer in &doc.layers {
        if !layer.visible || layer.opacity <= 0.0 || layer.strokes.is_empty() {
            continue;
        }
        let layer_op = layer.opacity.clamp(0.0, 1.0);
        for stroke in &layer.strokes {
            draw_stroke(&mut rgba, stroke, scale_x, scale_y, radius_scale, layer_op);
        }
    }

    for pixel in rgba.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        if a == 0 {
            continue;
        }
        let rgb = apply_grade(
            Rgb::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0),
            &doc.grade,
        );
        let byte = |x: f32| (x * 255.0).round().clamp(0.0, 255.0) as u8;
        pixel.0 = [byte(rgb.r), byte(rgb.g), byte(rgb.b), a];
    }

    Ok(rgba)
}

fn draw_stroke(
    dst: &mut RgbaImage,
    stroke: &BrushStroke,
    scale_x: f32,
    scale_y: f32,
    radius_scale: f32,
    layer_opacity: f32,
) {
    if stroke.points.is_empty() {
        return;
    }
    let radius = (stroke.radius.max(0.5) * radius_scale).max(0.5);
    let opacity = (stroke.opacity.clamp(0.0, 1.0) * layer_opacity).clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    let color = Rgb::from_hex(&stroke.color).unwrap_or(Rgb::new(1.0, 1.0, 1.0));
    let step = (radius * 0.25).max(0.5);

    if stroke.points.len() == 1 {
        let p = &stroke.points[0];
        stamp_circle(dst, p.x * scale_x, p.y * scale_y, radius, color, opacity, stroke.eraser);
        return;
    }

    for seg in stroke.points.windows(2) {
        let ax = seg[0].x * scale_x;
        let ay = seg[0].y * scale_y;
        let bx = seg[1].x * scale_x;
        let by = seg[1].y * scale_y;
        let dx = bx - ax;
        let dy = by - ay;
        let dist = (dx * dx + dy * dy).sqrt();
        let steps = (dist / step).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            stamp_circle(dst, ax + dx * t, ay + dy * t, radius, color, opacity, stroke.eraser);
        }
    }
}

fn stamp_circle(
    dst: &mut RgbaImage,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgb,
    opacity: f32,
    eraser: bool,
) {
    let w = dst.width() as i32;
    let h = dst.height() as i32;
    let min_x = (cx - radius - 1.0).floor().max(0.0) as i32;
    let max_x = (cx + radius + 1.0).ceil().min((w - 1) as f32) as i32;
    let min_y = (cy - radius - 1.0).floor().max(0.0) as i32;
    let max_y = (cy + radius + 1.0).ceil().min((h - 1) as f32) as i32;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = (px as f32 + 0.5) - cx;
            let dy = (py as f32 + 0.5) - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let pixel = dst.get_pixel_mut(px as u32, py as u32);
            let alpha_factor = (cov * opacity).clamp(0.0, 1.0);
            if eraser {
                let new_a = (pixel.0[3] as f32 * (1.0 - alpha_factor))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                pixel.0[3] = new_a;
                if new_a == 0 {
                    pixel.0[0] = 0;
                    pixel.0[1] = 0;
                    pixel.0[2] = 0;
                }
            } else {
                let src_a = alpha_factor;
                let dst_a = pixel.0[3] as f32 / 255.0;
                let out_a = src_a + dst_a * (1.0 - src_a);
                if out_a <= 0.0 {
                    continue;
                }
                let blend = |s: f32, d_u8: u8| -> u8 {
                    let d = d_u8 as f32 / 255.0;
                    let o = (s * src_a + d * dst_a * (1.0 - src_a)) / out_a;
                    (o * 255.0).round().clamp(0.0, 255.0) as u8
                };
                pixel.0 = [
                    blend(color.r, pixel.0[0]),
                    blend(color.g, pixel.0[1]),
                    blend(color.b, pixel.0[2]),
                    (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                ];
            }
        }
    }
}

fn average_albedo(doc: &SurfaceDoc) -> Rgb {
    if let Ok(img) = composite(doc, true) {
        let mut sum_r = 0.0_f64;
        let mut sum_g = 0.0_f64;
        let mut sum_b = 0.0_f64;
        let mut sum_w = 0.0_f64;
        for pixel in img.pixels() {
            let [r, g, b, a] = pixel.0;
            if a == 0 {
                continue;
            }
            let w = a as f64 / 255.0;
            sum_r += (r as f64 / 255.0) * w;
            sum_g += (g as f64 / 255.0) * w;
            sum_b += (b as f64 / 255.0) * w;
            sum_w += w;
        }
        if sum_w > 0.0 {
            return Rgb::new(
                (sum_r / sum_w) as f32,
                (sum_g / sum_w) as f32,
                (sum_b / sum_w) as f32,
            )
            .clamp01();
        }
    }
    apply_grade(Rgb::new(0.5, 0.5, 0.5), &doc.grade)
}

fn normalize3(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
    let len = (x * x + y * y + z * z).sqrt().max(1e-6);
    (x / len, y / len, z / len)
}

fn dot3(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

/// Renders a procedural ray-sphere PBR preview using graded albedo, roughness/metallic channels,
/// Blinn-Phong/GGX-style specular highlight, and hemisphere ambient lighting.
pub fn render_pbr_sphere(doc: &SurfaceDoc, size: u32) -> RgbaImage {
    let size = size.clamp(16, 512);
    let mut out = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));

    let albedo = average_albedo(doc).srgb_to_linear();
    let roughness = if doc.channels.roughness.is_some() { 0.32_f32 } else { 0.55_f32 };
    let metallic = if doc.channels.metallic.is_some() { 0.85_f32 } else { 0.08_f32 };
    let ao_strength = if doc.channels.ao.is_some() { 0.35_f32 } else { 0.15_f32 };

    let key_l = normalize3(0.55, 0.65, 0.52);
    let fill_l = normalize3(-0.60, -0.20, 0.70);
    let view = (0.0_f32, 0.0_f32, 1.0_f32);
    let half = normalize3(key_l.0 + view.0, key_l.1 + view.1, key_l.2 + view.2);

    let sky = (0.55_f32, 0.62_f32, 0.72_f32);
    let ground = (0.14_f32, 0.13_f32, 0.12_f32);
    let shininess = (2.0 / (roughness * roughness).max(0.01) - 2.0).clamp(4.0, 256.0);
    let spec_norm = (shininess + 8.0) / (8.0 * PI);
    let f0_r = 0.04 * (1.0 - metallic) + albedo.r * metallic;
    let f0_g = 0.04 * (1.0 - metallic) + albedo.g * metallic;
    let f0_b = 0.04 * (1.0 - metallic) + albedo.b * metallic;
    let h_dot_v = dot3(half, view).max(0.0);
    let fresnel_t = (1.0 - h_dot_v).powi(5);
    let f_r = f0_r + (1.0 - f0_r) * fresnel_t;
    let f_g = f0_g + (1.0 - f0_g) * fresnel_t;
    let f_b = f0_b + (1.0 - f0_b) * fresnel_t;

    let sphere_r = 0.86_f32;
    let edge = 2.0 / size as f32;

    for y in 0..size {
        let ny = 1.0 - (y as f32 + 0.5) / size as f32 * 2.0;
        for x in 0..size {
            let nx = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let dist = (nx * nx + ny * ny).sqrt();
            let alpha = ((sphere_r + edge * 0.5 - dist) / edge).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let sx = (nx / sphere_r).clamp(-1.0, 1.0);
            let sy = (ny / sphere_r).clamp(-1.0, 1.0);
            let sz = (1.0 - sx * sx - sy * sy).max(0.0).sqrt();
            let n = normalize3(sx, sy, sz);

            let n_dot_l = dot3(n, key_l).max(0.0);
            let n_dot_l2 = dot3(n, fill_l).max(0.0);
            let n_dot_h = dot3(n, half).max(0.0);

            let hemi_t = (0.5 * n.1 + 0.5).clamp(0.0, 1.0);
            let ao = (1.0 - ao_strength * (1.0 - n.2)).clamp(0.2, 1.0);
            let hemi_r = (ground.0 + (sky.0 - ground.0) * hemi_t) * ao;
            let hemi_g = (ground.1 + (sky.1 - ground.1) * hemi_t) * ao;
            let hemi_b = (ground.2 + (sky.2 - ground.2) * hemi_t) * ao;

            let spec_scalar = n_dot_h.powf(shininess) * spec_norm * 0.18 * n_dot_l;
            let rim = (1.0 - n.2).powi(3) * 0.18;

            let diff_factor = 1.0 - metallic;
            let r_lin = albedo.r * diff_factor * (hemi_r * 0.45 + n_dot_l * 0.95 + n_dot_l2 * 0.25)
                + albedo.r * metallic * hemi_r * 0.60
                + spec_scalar * f_r
                + rim * sky.0;
            let g_lin = albedo.g * diff_factor * (hemi_g * 0.45 + n_dot_l * 0.95 + n_dot_l2 * 0.25)
                + albedo.g * metallic * hemi_g * 0.60
                + spec_scalar * f_g
                + rim * sky.1;
            let b_lin = albedo.b * diff_factor * (hemi_b * 0.45 + n_dot_l * 0.95 + n_dot_l2 * 0.25)
                + albedo.b * metallic * hemi_b * 0.60
                + spec_scalar * f_b
                + rim * sky.2;

            let srgb = Rgb::new(r_lin, g_lin, b_lin).linear_to_srgb().clamp01();
            let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
            out.put_pixel(
                x,
                y,
                Rgba([byte(srgb.r), byte(srgb.g), byte(srgb.b), byte(alpha)]),
            );
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use creative::{Point2, SurfaceLayer};

    #[test]
    fn layer_paint_and_eraser_composite_and_grade() -> Result<()> {
        let mut doc = SurfaceDoc {
            canvas_size: [64, 64],
            layers: vec![
                SurfaceLayer {
                    id: "layer-1".into(),
                    name: "Camada 1".into(),
                    visible: true,
                    opacity: 1.0,
                    strokes: vec![
                        BrushStroke {
                            color: "#ff0000".into(),
                            radius: 8.0,
                            opacity: 1.0,
                            eraser: false,
                            points: vec![Point2 { x: 20.0, y: 20.0 }, Point2 { x: 40.0, y: 20.0 }],
                        },
                        BrushStroke {
                            color: "#000000".into(),
                            radius: 6.0,
                            opacity: 0.5,
                            eraser: true,
                            points: vec![Point2 { x: 40.0, y: 20.0 }],
                        },
                    ],
                },
                SurfaceLayer {
                    id: "layer-2".into(),
                    name: "Camada 2".into(),
                    visible: false,
                    opacity: 1.0,
                    strokes: vec![BrushStroke {
                        color: "#00ff00".into(),
                        radius: 10.0,
                        opacity: 1.0,
                        eraser: false,
                        points: vec![Point2 { x: 20.0, y: 20.0 }],
                    }],
                },
            ],
            ..Default::default()
        };

        assert!(has_content(&doc));
        let img = composite(&doc, false)?;
        let painted = img.get_pixel(20, 20).0;
        let erased = img.get_pixel(40, 20).0;
        let untouched = img.get_pixel(4, 4).0;

        // Brush stroke painted opaque red; hidden green layer ignored.
        assert!(painted[0] > 240 && painted[1] < 10 && painted[3] == 255);
        // Eraser reduced alpha around (40, 20).
        assert!(erased[3] > 0 && erased[3] < 200);
        // Background remains transparent.
        assert_eq!(untouched[3], 0);

        // Positive exposure grade brightens pixels.
        doc.grade.exposure = 1.0;
        doc.layers[0].strokes[0].color = "#404040".into();
        let graded = composite(&doc, false)?;
        assert!(graded.get_pixel(20, 20).0[0] > 0x40);

        // PBR sphere renders non-empty preview.
        let sphere = render_pbr_sphere(&doc, 64);
        assert_eq!(sphere.dimensions(), (64, 64));
        assert!(sphere.get_pixel(32, 32).0[3] > 240);
        assert_eq!(sphere.get_pixel(0, 0).0[3], 0);
        Ok(())
    }
}
