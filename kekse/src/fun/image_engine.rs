use std::f32::consts::TAU;
use std::io::Cursor;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use image::codecs::gif::GifDecoder;
use image::imageops::{self, FilterType};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};

use crate::fun::fonts;

const MAX_INPUT_DIM: u32 = 4096;
const MAX_INPUT_ALLOC: u64 = 64 * 1024 * 1024;
const MAX_PROCESS_DIM: u32 = 1024;
const MAX_ANIMATED_FILTER_DIM: u32 = 512;
const MAX_GIF_FRAMES: usize = 60;
const MAX_GIF_READ_FRAMES: usize = MAX_GIF_FRAMES * 4;
const MAX_TOTAL_DECODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_OUTPUT_GIF_BYTES: usize = 8 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 600;

/// Returns `true` when `bytes` begin with a GIF87a or GIF89a header.
pub fn is_gif_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}

struct DecodedFrame {
    img: RgbaImage,
    delay_cs: u16,
}

// Color palette helpers
const fn rgb(hex: u32) -> [u8; 3] {
    [
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    ]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        lerp(a[0] as f32, b[0] as f32, t).round() as u8,
        lerp(a[1] as f32, b[1] as f32, t).round() as u8,
        lerp(a[2] as f32, b[2] as f32, t).round() as u8,
    ]
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash_u32(mut x: u32, mut y: u32) -> f32 {
    x = x.wrapping_mul(0x27d4_eb2d);
    y = y.wrapping_mul(0x1656_67b1);
    let mut h = x ^ y ^ (x.rotate_left(13));
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn decode_image_bounded(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.is_empty() {
        return Err("image data is empty".to_string());
    }

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to detect image format: {e}"))?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INPUT_DIM);
    limits.max_image_height = Some(MAX_INPUT_DIM);
    limits.max_alloc = Some(MAX_INPUT_ALLOC);
    reader.limits(limits);

    let img = reader
        .decode()
        .map_err(|e| format!("failed to decode image: {e}"))?;

    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("image has zero dimension".to_string());
    }

    let rgba = if w > MAX_PROCESS_DIM || h > MAX_PROCESS_DIM {
        let scale = (MAX_PROCESS_DIM as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, FilterType::Triangle).to_rgba8()
    } else {
        img.to_rgba8()
    };

    Ok(rgba)
}

fn resize_bounded(img: RgbaImage, max_dim: u32) -> RgbaImage {
    let (w, h) = (img.width(), img.height());
    if w > max_dim || h > max_dim {
        let scale = (max_dim as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        imageops::resize(&img, nw, nh, FilterType::Triangle)
    } else {
        img
    }
}

fn delay_ms_to_cs(delay: image::Delay) -> u16 {
    let (num, den) = delay.numer_denom_ms();
    if den == 0 || num == 0 {
        return 10;
    }
    let ms = num as f64 / den as f64;
    let cs = (ms / 10.0).round();
    if cs < 2.0 {
        2
    } else if cs > u16::MAX as f64 {
        u16::MAX
    } else {
        cs as u16
    }
}

fn decode_frames_bounded(
    bytes: &[u8],
    max_anim_dim: Option<u32>,
) -> Result<Vec<DecodedFrame>, String> {
    if bytes.is_empty() {
        return Err("image data is empty".to_string());
    }

    if !is_gif_bytes(bytes) {
        let img = decode_image_bounded(bytes)?;
        return Ok(vec![DecodedFrame { img, delay_cs: 10 }]);
    }

    let mut decoder =
        GifDecoder::new(Cursor::new(bytes)).map_err(|e| format!("failed to decode GIF: {e}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INPUT_DIM);
    limits.max_image_height = Some(MAX_INPUT_DIM);
    limits.max_alloc = Some(MAX_INPUT_ALLOC);
    decoder
        .set_limits(limits)
        .map_err(|e| format!("GIF exceeds limits: {e}"))?;

    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err("image has zero dimension".to_string());
    }
    if w > MAX_INPUT_DIM || h > MAX_INPUT_DIM {
        return Err(format!("GIF dimensions {w}x{h} exceed max {MAX_INPUT_DIM}"));
    }

    // Resize every frame immediately on decode to prevent holding up to MAX_GIF_READ_FRAMES
    // full-resolution RGBA8 buffers in memory (image's GifFrameIterator clones Limits per frame).
    let target_max = max_anim_dim.unwrap_or(MAX_PROCESS_DIM).min(MAX_PROCESS_DIM);
    let mut raw: Vec<DecodedFrame> = Vec::new();
    let mut total_bytes: usize = 0;
    for frame_res in decoder.into_frames().take(MAX_GIF_READ_FRAMES) {
        let frame = frame_res.map_err(|e| format!("failed to decode GIF frame: {e}"))?;
        let delay_cs = delay_ms_to_cs(frame.delay());
        let img = resize_bounded(frame.into_buffer(), target_max);
        let frame_bytes = img.as_raw().len();
        total_bytes = total_bytes.saturating_add(frame_bytes);
        if total_bytes > MAX_TOTAL_DECODED_BYTES {
            return Err("animated GIF exceeds total decoded memory limit".to_string());
        }
        raw.push(DecodedFrame { img, delay_cs });
    }

    if raw.is_empty() {
        return Err("GIF contains no frames".to_string());
    }

    if raw.len() <= MAX_GIF_FRAMES {
        return Ok(raw);
    }

    // Evenly subsample while scaling frame delays proportionally to keep total duration.
    let total_cs = total_duration_cs(&raw);
    let step_cs = (total_cs / MAX_GIF_FRAMES as u64).clamp(2, u16::MAX as u64) as u16;
    let total_raw = raw.len();
    let mut raw_slots: Vec<Option<RgbaImage>> = raw.into_iter().map(|f| Some(f.img)).collect();
    let mut sampled = Vec::with_capacity(MAX_GIF_FRAMES);
    for i in 0..MAX_GIF_FRAMES {
        let idx = (i * total_raw) / MAX_GIF_FRAMES;
        if let Some(img) = raw_slots[idx].take() {
            sampled.push(DecodedFrame {
                img,
                delay_cs: step_cs,
            });
        }
    }
    Ok(sampled)
}

fn total_duration_cs(frames: &[DecodedFrame]) -> u64 {
    frames
        .iter()
        .map(|f| f.delay_cs.max(2) as u64)
        .sum::<u64>()
        .max(2)
}

fn frame_at_time(frames: &[DecodedFrame], t_cs: u64) -> &RgbaImage {
    if frames.len() == 1 {
        return &frames[0].img;
    }
    let total = total_duration_cs(frames);
    let target = t_cs % total;
    let mut acc = 0u64;
    for f in frames {
        acc += f.delay_cs.max(2) as u64;
        if target < acc {
            return &f.img;
        }
    }
    &frames[frames.len() - 1].img
}

fn render_single_or_gif<F>(
    bytes: &[u8],
    max_anim_dim: Option<u32>,
    dispose: DisposalMethod,
    mut render_frame: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&RgbaImage) -> RgbaImage,
{
    let frames = decode_frames_bounded(bytes, max_anim_dim)?;
    if frames.len() == 1 {
        return encode_png(&render_frame(&frames[0].img));
    }

    let mut out_frames = Vec::with_capacity(frames.len());
    let mut out_w = 0u16;
    let mut out_h = 0u16;
    for f in &frames {
        let rendered = render_frame(&f.img);
        if out_w == 0 {
            out_w = rendered.width().min(u16::MAX as u32) as u16;
            out_h = rendered.height().min(u16::MAX as u32) as u16;
        }
        out_frames.push((rendered.into_raw(), f.delay_cs.max(2)));
    }
    encode_gif(out_w, out_h, out_frames, dispose)
}

fn render_pair_or_gif<F>(
    bytes_a: &[u8],
    bytes_b: &[u8],
    mut render_frame: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&RgbaImage, &RgbaImage) -> RgbaImage,
{
    let a = decode_frames_bounded(bytes_a, Some(512))?;
    let b = decode_frames_bounded(bytes_b, Some(512))?;

    if a.len() == 1 && b.len() == 1 {
        return encode_png(&render_frame(&a[0].img, &b[0].img));
    }

    let mut out_frames = Vec::new();
    let mut out_w = 0u16;
    let mut out_h = 0u16;

    let mut push = |img_a: &RgbaImage, img_b: &RgbaImage, delay: u16| {
        let rendered = render_frame(img_a, img_b);
        if out_w == 0 {
            out_w = rendered.width().min(u16::MAX as u32) as u16;
            out_h = rendered.height().min(u16::MAX as u32) as u16;
        }
        out_frames.push((rendered.into_raw(), delay.max(2)));
    };

    if a.len() > 1 && b.len() == 1 {
        for fa in &a {
            push(&fa.img, &b[0].img, fa.delay_cs);
        }
    } else if a.len() == 1 && b.len() > 1 {
        for fb in &b {
            push(&a[0].img, &fb.img, fb.delay_cs);
        }
    } else {
        let dur_a = total_duration_cs(&a);
        let dur_b = total_duration_cs(&b);
        let avg_a = (dur_a / a.len() as u64).max(2);
        let avg_b = (dur_b / b.len() as u64).max(2);
        let step_cs = avg_a.min(avg_b).max(2);
        let total_cs = dur_a.max(dur_b);
        let count = total_cs.div_ceil(step_cs).clamp(2, MAX_GIF_FRAMES as u64) as usize;
        let frame_delay = (total_cs / count as u64).clamp(2, u16::MAX as u64) as u16;
        for i in 0..count {
            let t = i as u64 * frame_delay as u64;
            push(frame_at_time(&a, t), frame_at_time(&b, t), frame_delay);
        }
    }

    encode_gif(out_w, out_h, out_frames, DisposalMethod::Keep)
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| format!("failed to encode PNG: {e}"))?;
    Ok(out)
}

fn encode_gif(
    width: u16,
    height: u16,
    frames: Vec<(Vec<u8>, u16)>,
    dispose: DisposalMethod,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, width, height, &[])
            .map_err(|e| format!("failed to initialize GIF encoder: {e}"))?;
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| format!("failed to set GIF repeat: {e}"))?;

        for (mut rgba, delay) in frames {
            let mut frame = Frame::from_rgba_speed(width, height, &mut rgba, 10);
            frame.delay = delay;
            frame.dispose = dispose;
            encoder
                .write_frame(&frame)
                .map_err(|e| format!("failed to write GIF frame: {e}"))?;
            if encoder.get_ref().len() > MAX_OUTPUT_GIF_BYTES {
                return Err(format!(
                    "encoded GIF exceeds maximum output size ({} bytes)",
                    MAX_OUTPUT_GIF_BYTES
                ));
            }
        }
    }
    Ok(out)
}

fn cover_crop(src: &RgbaImage, tw: u32, th: u32) -> RgbaImage {
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let tw = tw.max(1);
    let th = th.max(1);

    let src_aspect = sw as f64 / sh as f64;
    let dst_aspect = tw as f64 / th as f64;

    let (crop_w, crop_h) = if src_aspect > dst_aspect {
        let cw = ((sh as f64 * dst_aspect).round() as u32).clamp(1, sw);
        (cw, sh)
    } else {
        let ch = ((sw as f64 / dst_aspect).round() as u32).clamp(1, sh);
        (sw, ch)
    };

    let ox = (sw - crop_w) / 2;
    let oy = (sh - crop_h) / 2;
    let cropped = imageops::crop_imm(src, ox, oy, crop_w, crop_h);

    let scale = (tw as f32 / crop_w as f32).max(th as f32 / crop_h as f32);
    let filter = if scale > 4.0 || scale < 0.25 {
        FilterType::Triangle
    } else {
        FilterType::Lanczos3
    };
    imageops::resize(&*cropped, tw, th, filter)
}

fn sample_bilinear(img: &RgbaImage, u: f32, v: f32) -> Rgba<u8> {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w == 0 || h == 0 {
        return Rgba([0, 0, 0, 0]);
    }
    let x = u.clamp(0.0, (w - 1) as f32);
    let y = v.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let p00 = img.get_pixel(x0 as u32, y0 as u32).0;
    let p10 = img.get_pixel(x1 as u32, y0 as u32).0;
    let p01 = img.get_pixel(x0 as u32, y1 as u32).0;
    let p11 = img.get_pixel(x1 as u32, y1 as u32).0;

    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = lerp(p00[c] as f32, p10[c] as f32, fx);
        let bot = lerp(p01[c] as f32, p11[c] as f32, fx);
        out[c] = lerp(top, bot, fy).round().clamp(0.0, 255.0) as u8;
    }
    Rgba(out)
}

#[inline]
fn blend_over_rgb(canvas: &mut RgbaImage, x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if alpha <= 0.0 || x < 0 || y < 0 || x >= canvas.width() as i32 || y >= canvas.height() as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let dst = canvas.get_pixel_mut(x as u32, y as u32);
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 1e-5 {
        return;
    }
    for c in 0..3 {
        let val = (color[c] as f32 * a + dst[c] as f32 * da * (1.0 - a)) / out_a;
        dst[c] = val.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[inline]
fn blend_over_rgba(canvas: &mut RgbaImage, x: i32, y: i32, src: Rgba<u8>, opacity: f32) {
    let a = (src[3] as f32 / 255.0) * opacity.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    blend_over_rgb(canvas, x, y, [src[0], src[1], src[2]], a);
}

fn fill_rect(
    canvas: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 3],
    alpha: f32,
) {
    let sx = x0.max(0);
    let sy = y0.max(0);
    let ex = x1.min(canvas.width() as i32);
    let ey = y1.min(canvas.height() as i32);
    for y in sy..ey {
        for x in sx..ex {
            blend_over_rgb(canvas, x, y, color, alpha);
        }
    }
}

fn sd_rounded_box(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - hx + r;
    let qy = py.abs() - hy + r;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    canvas: &mut RgbaImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hx = w * 0.5;
    let hy = h * 0.5;
    let r = radius.min(hx).min(hy);
    let sx = (x.floor() as i32 - 2).max(0);
    let sy = (y.floor() as i32 - 2).max(0);
    let ex = ((x + w).ceil() as i32 + 2).min(canvas.width() as i32);
    let ey = ((y + h).ceil() as i32 + 2).min(canvas.height() as i32);

    for py in sy..ey {
        for px in sx..ex {
            let d = sd_rounded_box(px as f32 + 0.5 - cx, py as f32 + 0.5 - cy, hx, hy, r);
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    canvas: &mut RgbaImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    thickness: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hx = w * 0.5;
    let hy = h * 0.5;
    let r = radius.min(hx).min(hy);
    let half_t = thickness * 0.5;
    let pad = thickness.ceil() as i32 + 2;
    let sx = (x.floor() as i32 - pad).max(0);
    let sy = (y.floor() as i32 - pad).max(0);
    let ex = ((x + w).ceil() as i32 + pad).min(canvas.width() as i32);
    let ey = ((y + h).ceil() as i32 + pad).min(canvas.height() as i32);

    for py in sy..ey {
        for px in sx..ex {
            let d = sd_rounded_box(px as f32 + 0.5 - cx, py as f32 + 0.5 - cy, hx, hy, r).abs()
                - half_t;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn fill_circle(canvas: &mut RgbaImage, cx: f32, cy: f32, r: f32, color: [u8; 3], alpha: f32) {
    let sx = ((cx - r).floor() as i32 - 2).max(0);
    let sy = ((cy - r).floor() as i32 - 2).max(0);
    let ex = ((cx + r).ceil() as i32 + 2).min(canvas.width() as i32);
    let ey = ((cy + r).ceil() as i32 + 2).min(canvas.height() as i32);
    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt() - r;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn stroke_circle(
    canvas: &mut RgbaImage,
    cx: f32,
    cy: f32,
    r: f32,
    thickness: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let half_t = thickness * 0.5;
    let bound = r + half_t + 2.0;
    let sx = (cx - bound).floor().max(0.0) as i32;
    let sy = (cy - bound).floor().max(0.0) as i32;
    let ex = (cx + bound).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + bound).ceil().min(canvas.height() as f32) as i32;
    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = ((dx * dx + dy * dy).sqrt() - r).abs() - half_t;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn fill_soft_glow(
    canvas: &mut RgbaImage,
    cx: f32,
    cy: f32,
    r: f32,
    color: [u8; 3],
    peak_alpha: f32,
) {
    let sx = (cx - r).floor().max(0.0) as i32;
    let sy = (cy - r).floor().max(0.0) as i32;
    let ex = (cx + r).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + r).ceil().min(canvas.height() as f32) as i32;
    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let t = ((dx * dx + dy * dy).sqrt() / r).clamp(0.0, 1.0);
            let falloff = (1.0 - t).powi(2);
            if falloff > 0.001 {
                blend_over_rgb(canvas, px, py, color, peak_alpha * falloff);
            }
        }
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32) {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    ((dx * dx + dy * dy).sqrt(), h)
}

#[allow(clippy::too_many_arguments)]
fn fill_capsule(
    canvas: &mut RgbaImage,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    ra: f32,
    rb: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let pad = ra.max(rb) + 2.0;
    let sx = (ax.min(bx) - pad).floor().max(0.0) as i32;
    let sy = (ay.min(by) - pad).floor().max(0.0) as i32;
    let ex = (ax.max(bx) + pad).ceil().min(canvas.width() as f32) as i32;
    let ey = (ay.max(by) + pad).ceil().min(canvas.height() as f32) as i32;
    for py in sy..ey {
        for px in sx..ex {
            let (dist, h) = dist_to_segment(px as f32 + 0.5, py as f32 + 0.5, ax, ay, bx, by);
            let r = lerp(ra, rb, h);
            let cov = (0.5 - (dist - r)).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn blit_circle_avatar(canvas: &mut RgbaImage, avatar: &RgbaImage, cx: f32, cy: f32, diameter: u32) {
    let cropped = cover_crop(avatar, diameter, diameter);
    let r = diameter as f32 * 0.5;
    let ox = cx - r;
    let oy = cy - r;
    let sx = (ox.floor() as i32 - 1).max(0);
    let sy = (oy.floor() as i32 - 1).max(0);
    let ex = ((ox + diameter as f32).ceil() as i32 + 1).min(canvas.width() as i32);
    let ey = ((oy + diameter as f32).ceil() as i32 + 1).min(canvas.height() as i32);

    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let cov = (0.5 - ((dx * dx + dy * dy).sqrt() - r)).clamp(0.0, 1.0);
            if cov > 0.0 {
                let u = (px as f32 - ox).clamp(0.0, (diameter - 1) as f32);
                let v = (py as f32 - oy).clamp(0.0, (diameter - 1) as f32);
                let sample = sample_bilinear(&cropped, u, v);
                blend_over_rgba(canvas, px, py, sample, cov);
            }
        }
    }
}

fn blit_ellipse_avatar(
    canvas: &mut RgbaImage,
    avatar: &RgbaImage,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
) {
    let rx = rx.max(1.0);
    let ry = ry.max(1.0);
    let base_dim = ((rx.max(ry) * 2.0).round() as u32).max(2);
    let cropped = cover_crop(avatar, base_dim, base_dim);

    let sx = (cx - rx - 2.0).floor().max(0.0) as i32;
    let sy = (cy - ry - 2.0).floor().max(0.0) as i32;
    let ex = (cx + rx + 2.0).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + ry + 2.0).ceil().min(canvas.height() as f32) as i32;

    let k = rx.min(ry);
    for py in sy..ey {
        for px in sx..ex {
            let nx = (px as f32 + 0.5 - cx) / rx;
            let ny = (py as f32 + 0.5 - cy) / ry;
            let d = (nx * nx + ny * ny).sqrt() - 1.0;
            let cov = (0.5 - d * k).clamp(0.0, 1.0);
            if cov > 0.0 {
                let u = (nx * 0.5 + 0.5) * (cropped.width() - 1) as f32;
                let v = (ny * 0.5 + 0.5) * (cropped.height() - 1) as f32;
                let sample = sample_bilinear(&cropped, u, v);
                blend_over_rgba(canvas, px, py, sample, cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_ellipse(
    canvas: &mut RgbaImage,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    thickness: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let pad = thickness + 2.0;
    let sx = (cx - rx - pad).floor().max(0.0) as i32;
    let sy = (cy - ry - pad).floor().max(0.0) as i32;
    let ex = (cx + rx + pad).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + ry + pad).ceil().min(canvas.height() as f32) as i32;
    let half_t = thickness * 0.5;

    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let nx = dx / rx.max(1.0);
            let ny = dy / ry.max(1.0);
            let norm = (nx * nx + ny * ny).sqrt().max(1e-5);
            // Gradient magnitude approximation for uniform-width ellipse stroke
            let gx = nx / rx.max(1.0);
            let gy = ny / ry.max(1.0);
            let g_len = (gx * gx + gy * gy).sqrt().max(1e-5);
            let dist = ((norm - 1.0) / g_len).abs() - half_t;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn fill_ellipse(
    canvas: &mut RgbaImage,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    color: [u8; 3],
    alpha: f32,
) {
    let sx = (cx - rx - 2.0).floor().max(0.0) as i32;
    let sy = (cy - ry - 2.0).floor().max(0.0) as i32;
    let ex = (cx + rx + 2.0).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + ry + 2.0).ceil().min(canvas.height() as f32) as i32;
    let k = rx.min(ry).max(1.0);
    for py in sy..ey {
        for px in sx..ex {
            let nx = (px as f32 + 0.5 - cx) / rx.max(1.0);
            let ny = (py as f32 + 0.5 - cy) / ry.max(1.0);
            let cov = (0.5 - ((nx * nx + ny * ny).sqrt() - 1.0) * k).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            }
        }
    }
}

fn blit_rotated(
    canvas: &mut RgbaImage,
    src: &RgbaImage,
    cx: f32,
    cy: f32,
    angle_rad: f32,
    opacity: f32,
) {
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let cos_a = angle_rad.cos();
    let sin_a = angle_rad.sin();
    let half_diag = (sw * sw + sh * sh).sqrt() * 0.5 + 2.0;

    let sx = (cx - half_diag).floor().max(0.0) as i32;
    let sy = (cy - half_diag).floor().max(0.0) as i32;
    let ex = (cx + half_diag).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + half_diag).ceil().min(canvas.height() as f32) as i32;

    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let lx = dx * cos_a + dy * sin_a + sw * 0.5;
            let ly = -dx * sin_a + dy * cos_a + sh * 0.5;
            if lx >= -0.5 && ly >= -0.5 && lx < sw - 0.5 && ly < sh - 0.5 {
                let sample = sample_bilinear(src, lx, ly);
                blend_over_rgba(canvas, px, py, sample, opacity);
            }
        }
    }
}

// ---------- Typography Helpers (ab_glyph) ----------

fn measure_text(font: &FontRef<'static>, size: f32, text: &str) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut prev = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if gid.0 == 0 {
            continue;
        }
        if let Some(p) = prev {
            width += scaled.kern(p, gid);
        }
        width += scaled.h_advance(gid);
        prev = Some(gid);
    }
    width
}

fn measure_text_tracked(font: &FontRef<'static>, size: f32, text: &str, tracking: f32) -> f32 {
    let base = measure_text(font, size, text);
    let count = text.chars().filter(|&c| font.glyph_id(c).0 != 0).count();
    if count > 1 {
        base + tracking * (count - 1) as f32
    } else {
        base
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_tracked(
    canvas: &mut RgbaImage,
    font: &FontRef<'static>,
    size: f32,
    x: f32,
    baseline_y: f32,
    color: [u8; 3],
    alpha: f32,
    tracking: f32,
    text: &str,
) {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut cursor_x = x;
    let mut prev = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if gid.0 == 0 {
            continue;
        }
        if let Some(p) = prev {
            cursor_x += scaled.kern(p, gid) + tracking;
        }
        let glyph =
            gid.with_scale_and_position(PxScale::from(size), ab_glyph::point(cursor_x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                blend_over_rgb(canvas, px, py, color, alpha * cov);
            });
        }
        cursor_x += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    canvas: &mut RgbaImage,
    font: &FontRef<'static>,
    size: f32,
    x: f32,
    baseline_y: f32,
    color: [u8; 3],
    alpha: f32,
    text: &str,
) {
    draw_text_tracked(canvas, font, size, x, baseline_y, color, alpha, 0.0, text);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_centered(
    canvas: &mut RgbaImage,
    font: &FontRef<'static>,
    size: f32,
    cx: f32,
    baseline_y: f32,
    color: [u8; 3],
    alpha: f32,
    text: &str,
) {
    let w = measure_text(font, size, text);
    draw_text(
        canvas,
        font,
        size,
        cx - w * 0.5,
        baseline_y,
        color,
        alpha,
        text,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_text_outlined_centered(
    canvas: &mut RgbaImage,
    font: &FontRef<'static>,
    size: f32,
    cx: f32,
    baseline_y: f32,
    fill_color: [u8; 3],
    stroke_color: [u8; 3],
    stroke_px: i32,
    text: &str,
) {
    let w = measure_text(font, size, text);
    let x = cx - w * 0.5;
    for oy in -stroke_px..=stroke_px {
        for ox in -stroke_px..=stroke_px {
            if ox * ox + oy * oy <= stroke_px * stroke_px {
                draw_text(
                    canvas,
                    font,
                    size,
                    x + ox as f32,
                    baseline_y + oy as f32,
                    stroke_color,
                    1.0,
                    text,
                );
            }
        }
    }
    draw_text(canvas, font, size, x, baseline_y, fill_color, 1.0, text);
}

fn cap_chars(text: &str, max_chars: usize) -> (&str, bool) {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => (&text[..idx], true),
        None => (text, false),
    }
}

fn truncate_with_ellipsis(
    font: &FontRef<'static>,
    size: f32,
    text: &str,
    max_width: f32,
) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (capped, was_capped) = cap_chars(trimmed, MAX_TEXT_CHARS);
    if !was_capped && measure_text(font, size, capped) <= max_width {
        return capped.to_string();
    }
    let ellipsis = "...";
    let ellipsis_w = measure_text(font, size, ellipsis);
    if ellipsis_w >= max_width {
        return String::new();
    }
    let scaled = font.as_scaled(PxScale::from(size));
    let mut out = String::new();
    let mut width = 0.0f32;
    let mut prev = None;
    for ch in capped.chars() {
        let gid = font.glyph_id(ch);
        let adv = if gid.0 == 0 {
            0.0
        } else {
            let k = prev.map(|p| scaled.kern(p, gid)).unwrap_or(0.0);
            k + scaled.h_advance(gid)
        };
        if width + adv + ellipsis_w > max_width {
            break;
        }
        width += adv;
        if gid.0 != 0 {
            prev = Some(gid);
        }
        out.push(ch);
    }
    let out = out.trim_end().to_string();
    if out.is_empty() {
        ellipsis.to_string()
    } else {
        format!("{out}{ellipsis}")
    }
}

fn wrap_text(
    font: &FontRef<'static>,
    size: f32,
    text: &str,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let (capped, mut overflow) = cap_chars(text, MAX_TEXT_CHARS);
    let scaled = font.as_scaled(PxScale::from(size));
    let mut lines: Vec<String> = Vec::new();

    for para in capped.lines() {
        if lines.len() >= max_lines {
            overflow = true;
            break;
        }
        let words: Vec<&str> = para.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut current = String::new();
        for word in words {
            if lines.len() >= max_lines {
                overflow = true;
                break;
            }
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if measure_text(font, size, &candidate) <= max_width {
                current = candidate;
                continue;
            }
            if !current.is_empty() {
                lines.push(current);
                current = String::new();
                if lines.len() >= max_lines {
                    overflow = true;
                    break;
                }
            }
            // Word itself may exceed max_width; split char-by-char in O(n).
            if measure_text(font, size, word) <= max_width {
                current = word.to_string();
            } else {
                let mut cur_w = 0.0f32;
                let mut prev = None;
                for ch in word.chars() {
                    let gid = font.glyph_id(ch);
                    let adv = if gid.0 == 0 {
                        0.0
                    } else {
                        let k = prev.map(|p| scaled.kern(p, gid)).unwrap_or(0.0);
                        k + scaled.h_advance(gid)
                    };
                    if !current.is_empty() && cur_w + adv > max_width {
                        lines.push(current);
                        current = String::new();
                        cur_w = 0.0;
                        prev = None;
                        if lines.len() >= max_lines {
                            overflow = true;
                            break;
                        }
                    }
                    let adv_fresh = if gid.0 == 0 {
                        0.0
                    } else {
                        let k = prev.map(|p| scaled.kern(p, gid)).unwrap_or(0.0);
                        k + scaled.h_advance(gid)
                    };
                    cur_w += adv_fresh;
                    if gid.0 != 0 {
                        prev = Some(gid);
                    }
                    current.push(ch);
                }
            }
        }
        if !current.is_empty() && lines.len() < max_lines {
            lines.push(current);
        }
    }

    if overflow {
        if let Some(last) = lines.last_mut() {
            let with_ell = format!("{last}...");
            *last = truncate_with_ellipsis(font, size, &with_ell, max_width);
        }
    }
    lines
}

fn fit_single_line_size(
    font: &FontRef<'static>,
    text: &str,
    max_size: f32,
    min_size: f32,
    max_width: f32,
) -> f32 {
    let mut s = max_size;
    while s > min_size && measure_text(font, s, text) > max_width {
        s -= 2.0;
    }
    s.max(min_size)
}

// =========================================================================
// 1. Quote Card (900x450 PNG)
// =========================================================================

pub fn render_quote_card(
    avatar: &[u8],
    quote_text: &str,
    author_display: &str,
    author_handle: &str,
    date_str: &str,
) -> Result<Vec<u8>, String> {
    render_single_or_gif(avatar, None, DisposalMethod::Keep, |src| {
        render_quote_card_frame(src, quote_text, author_display, author_handle, date_str)
    })
}

fn render_quote_card_frame(
    src: &RgbaImage,
    quote_text: &str,
    author_display: &str,
    author_handle: &str,
    date_str: &str,
) -> RgbaImage {
    let (w, h) = (900u32, 450u32);
    let bg_inner = rgb(0x141720);
    let bg_outer = rgb(0x0B0D14);
    let gold = rgb(0xE8C468);
    let ink = rgb(0xF1F4F9);
    let muted = rgb(0x8C95A8);

    let mut canvas = RgbaImage::new(w, h);
    for y in 0..h {
        let ny = (y as f32 / h as f32 - 0.5) * 2.0;
        for x in 0..w {
            let nx = (x as f32 / w as f32 - 0.58) * 2.0;
            let vig = (nx * nx * 0.65 + ny * ny * 0.85).sqrt().clamp(0.0, 1.0);
            let c = lerp_rgb(bg_inner, bg_outer, vig * vig);
            canvas.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
        }
    }

    // Soft ambient warm-gold glow behind quote area
    fill_soft_glow(&mut canvas, 610.0, 190.0, 320.0, rgb(0x282334), 0.35);

    // Left-bleed square avatar (450x450) faded across its right 45%
    let av = cover_crop(src, 450, 450);
    let fade_start = 450.0 * 0.55;
    let fade_end = 450.0;
    for y in 0..450 {
        for x in 0..450 {
            let p = av.get_pixel(x, y).0;
            let xf = x as f32;
            let fade = if xf <= fade_start {
                1.0
            } else {
                let t = ((xf - fade_start) / (fade_end - fade_start)).clamp(0.0, 1.0);
                (1.0 - smoothstep(0.0, 1.0, t)).powf(1.35)
            };
            // Subtle bottom/left vignette polish for editorial contrast
            let vy = ((y as f32 / 450.0) - 0.5).abs() * 2.0;
            let dim = 1.0 - 0.14 * (vy * vy);
            let lum = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
            let r = lerp(lum, p[0] as f32, 0.86) * dim;
            let g = lerp(lum, p[1] as f32, 0.86) * dim;
            let b = lerp(lum, p[2] as f32, 0.86) * dim;
            blend_over_rgb(
                &mut canvas,
                x as i32,
                y as i32,
                [
                    r.clamp(0.0, 255.0) as u8,
                    g.clamp(0.0, 255.0) as u8,
                    b.clamp(0.0, 255.0) as u8,
                ],
                fade * (p[3] as f32 / 255.0),
            );
        }
    }

    // Subtle hairline border around card
    stroke_rounded_rect(
        &mut canvas,
        12.0,
        12.0,
        (w - 24) as f32,
        (h - 24) as f32,
        14.0,
        1.5,
        rgb(0xFFFFFF),
        0.06,
    );

    // Champagne gold opening quote mark
    let serif = fonts::serif();
    let quote_mark = if fonts::has_glyph(serif, '\u{201C}') {
        "\u{201C}"
    } else {
        "\""
    };
    draw_text(
        &mut canvas,
        serif,
        128.0,
        422.0,
        146.0,
        gold,
        0.94,
        quote_mark,
    );

    // Quote text auto-scaling
    let cleaned_quote = quote_text.trim();
    let display_quote = if cleaned_quote.is_empty() {
        "..."
    } else {
        cleaned_quote
    };
    let serif_it = fonts::serif_italic();
    let text_x = 434.0;
    let max_text_w = 414.0;
    let box_top = 122.0;
    let box_bottom = 304.0;
    let box_h = box_bottom - box_top;

    let sizes = [34.0f32, 30.0, 27.0, 24.0, 21.0, 18.5];
    let mut chosen_size = *sizes.last().unwrap();
    let mut chosen_lines = Vec::new();
    for &sz in &sizes {
        let line_h = sz * 1.32;
        let max_lines = (box_h / line_h).floor().max(1.0) as usize;
        let lines = wrap_text(serif_it, sz, display_quote, max_text_w, max_lines + 1);
        if lines.len() <= max_lines {
            chosen_size = sz;
            chosen_lines = lines;
            break;
        }
    }
    if chosen_lines.is_empty() {
        let line_h = chosen_size * 1.32;
        let max_lines = (box_h / line_h).floor().max(1.0) as usize;
        chosen_lines = wrap_text(serif_it, chosen_size, display_quote, max_text_w, max_lines);
    }

    let line_h = chosen_size * 1.32;
    let total_h = chosen_lines.len() as f32 * line_h;
    let scaled_q = serif_it.as_scaled(PxScale::from(chosen_size));
    let start_y = box_top + (box_h - total_h) * 0.5 + scaled_q.ascent();

    for (i, line) in chosen_lines.iter().enumerate() {
        draw_text(
            &mut canvas,
            serif_it,
            chosen_size,
            text_x,
            start_y + i as f32 * line_h,
            ink,
            0.98,
            line,
        );
    }

    // Thin champagne gold accent rule below quote
    let rule_y = 324.0;
    fill_rounded_rect(&mut canvas, text_x, rule_y, 64.0, 3.0, 1.5, gold, 0.95);
    fill_rounded_rect(
        &mut canvas,
        text_x + 74.0,
        rule_y + 1.0,
        160.0,
        1.0,
        0.5,
        muted,
        0.28,
    );

    // Author block
    let author = if author_display.trim().is_empty() {
        "Anonymous"
    } else {
        author_display.trim()
    };
    let sans_b = fonts::sans_bold();
    let sans_r = fonts::sans();
    let author_line = truncate_with_ellipsis(sans_b, 24.0, author, max_text_w);
    draw_text(
        &mut canvas,
        sans_b,
        24.0,
        text_x,
        364.0,
        ink,
        0.98,
        &author_line,
    );

    let handle_trim = author_handle.trim().trim_start_matches('@');
    let date_trim = date_str.trim();
    let meta = match (handle_trim.is_empty(), date_trim.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("@{handle_trim}"),
        (true, false) => date_trim.to_string(),
        (false, false) => {
            let sep = if fonts::has_glyph(sans_r, '\u{2022}') {
                "\u{2022}"
            } else {
                "-"
            };
            format!("@{handle_trim}  {sep}  {date_trim}")
        }
    };
    if !meta.is_empty() {
        let meta_line = truncate_with_ellipsis(sans_r, 16.0, &meta, max_text_w);
        draw_text(
            &mut canvas,
            sans_r,
            16.0,
            text_x,
            390.0,
            muted,
            0.95,
            &meta_line,
        );
    }

    canvas
}

// =========================================================================
// 2. Ship Card (800x320 PNG / GIF)
// =========================================================================

fn heart_sdf(px: f32, py: f32, size: f32) -> f32 {
    // Classic smooth heart SDF (Inigo Quilez), centered vertically around 0
    let mut x = (px / size).abs();
    let mut y = -py / size + 0.52;
    if y + x > 1.0 {
        let dx = x - 0.25;
        let dy = y - 0.75;
        ((dx * dx + dy * dy).sqrt() - (2.0f32).sqrt() / 4.0) * size
    } else {
        let dx1 = x;
        let dy1 = y - 1.0;
        let d1 = dx1 * dx1 + dy1 * dy1;
        let t = 0.5 * (x + y).max(0.0);
        x -= t;
        y -= t;
        let d2 = x * x + y * y;
        let s = (d1.min(d2)).sqrt();
        let sign = if px.abs() / size - (-py / size + 0.52) < 0.0 {
            -1.0
        } else {
            1.0
        };
        s * sign * size
    }
}

pub fn render_ship_card(
    avatar1: &[u8],
    name1: &str,
    avatar2: &[u8],
    name2: &str,
    percent: u8,
) -> Result<Vec<u8>, String> {
    render_pair_or_gif(avatar1, avatar2, |av1, av2| {
        render_ship_card_frame(av1, name1, av2, name2, percent)
    })
}

fn render_ship_card_frame(
    av1: &RgbaImage,
    name1: &str,
    av2: &RgbaImage,
    name2: &str,
    percent: u8,
) -> RgbaImage {
    let pct = percent.min(100);

    let (w, h) = (800u32, 320u32);
    let left_bg = rgb(0x1A1328);
    let right_bg = rgb(0x2B1B3D);
    let heart_color = rgb(0xFF5C8A);
    let tier_color = if pct >= 80 {
        rgb(0xFFB86C)
    } else if pct >= 40 {
        rgb(0xFF5C8A)
    } else {
        rgb(0x7C8CFF)
    };
    let tier_hi = lerp_rgb(tier_color, rgb(0xFFFFFF), 0.32);

    let mut canvas = RgbaImage::new(w, h);
    for y in 0..h {
        let ny = (y as f32 / h as f32 - 0.5) * 2.0;
        for x in 0..w {
            let t = x as f32 / (w - 1) as f32;
            let mut c = lerp_rgb(left_bg, right_bg, t);
            let vig = (ny * ny * 0.22).clamp(0.0, 0.25);
            c = lerp_rgb(c, rgb(0x0E0917), vig);
            canvas.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
        }
    }

    // Soft ambient glows
    fill_soft_glow(&mut canvas, 400.0, 128.0, 220.0, tier_color, 0.26);
    fill_soft_glow(&mut canvas, 152.0, 134.0, 130.0, tier_color, 0.16);
    fill_soft_glow(&mut canvas, 648.0, 134.0, 130.0, tier_color, 0.16);

    // Subtle bokeh dust speckles
    for i in 0..28u32 {
        let sx = hash_u32(i, 11) * w as f32;
        let sy = hash_u32(i, 29) * h as f32;
        let sr = 1.5 + hash_u32(i, 47) * 3.0;
        let sa = 0.05 + hash_u32(i, 71) * 0.09;
        fill_circle(&mut canvas, sx, sy, sr, tier_hi, sa);
    }

    // Dotted connector line between avatars
    let mut dx = 240.0f32;
    while dx < 560.0 {
        if (dx - 400.0).abs() > 62.0 {
            fill_circle(&mut canvas, dx, 134.0, 2.2, tier_hi, 0.28);
        }
        dx += 16.0;
    }

    // Circular avatars with luminous double rings
    let ring_cx = [152.0f32, 648.0f32];
    let ring_cy = 134.0f32;
    let avatars = [&av1, &av2];
    for i in 0..2 {
        fill_soft_glow(&mut canvas, ring_cx[i], ring_cy, 88.0, tier_color, 0.22);
        stroke_circle(
            &mut canvas,
            ring_cx[i],
            ring_cy,
            79.0,
            3.0,
            tier_color,
            0.42,
        );
        fill_circle(&mut canvas, ring_cx[i], ring_cy, 75.0, rgb(0x160F24), 0.95);
        blit_circle_avatar(&mut canvas, avatars[i], ring_cx[i], ring_cy, 140);
        stroke_circle(&mut canvas, ring_cx[i], ring_cy, 71.5, 2.5, tier_hi, 0.92);
    }

    // Smooth procedural heart emblem centered
    let hcx = 400.0f32;
    let hcy = 104.0f32;
    let hsize = 62.0f32;
    fill_soft_glow(&mut canvas, hcx, hcy, 62.0, heart_color, 0.32);
    for py in (hcy as i32 - 58)..=(hcy as i32 + 58) {
        for px in (hcx as i32 - 58)..=(hcx as i32 + 58) {
            let lx = px as f32 + 0.5 - hcx;
            let ly = py as f32 + 0.5 - hcy;
            let d = heart_sdf(lx, ly, hsize);
            let cov = (0.6 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                // Glossy vertical shade across heart
                let shade = ((ly + 35.0) / 70.0).clamp(0.0, 1.0);
                let col = lerp_rgb(rgb(0xFF8FB1), heart_color, shade * 0.85);
                blend_over_rgb(&mut canvas, px, py, col, cov);
            }
        }
    }
    // Crisp specular highlight on left heart lobe
    fill_ellipse(
        &mut canvas,
        hcx - 14.0,
        hcy - 14.0,
        7.5,
        4.5,
        rgb(0xFFE6EE),
        0.45,
    );

    // Percentage readout
    let sans_b = fonts::sans_bold();
    let pct_label = format!("{pct}%");
    draw_text_centered(
        &mut canvas,
        sans_b,
        48.0,
        400.0,
        198.0,
        rgb(0x0D0816),
        0.55,
        &pct_label,
    );
    draw_text_centered(
        &mut canvas,
        sans_b,
        48.0,
        400.0,
        196.0,
        rgb(0xF7F8FC),
        1.0,
        &pct_label,
    );

    // Rounded pill progress bar
    let bar_x = 248.0;
    let bar_y = 216.0;
    let bar_w = 304.0;
    let bar_h = 22.0;
    let bar_r = bar_h * 0.5;
    fill_rounded_rect(
        &mut canvas,
        bar_x,
        bar_y,
        bar_w,
        bar_h,
        bar_r,
        rgb(0x110B1C),
        0.92,
    );
    stroke_rounded_rect(
        &mut canvas,
        bar_x,
        bar_y,
        bar_w,
        bar_h,
        bar_r,
        1.5,
        rgb(0xFFFFFF),
        0.12,
    );

    if pct > 0 {
        let fill_w = (bar_w * (pct as f32 / 100.0)).max(bar_h);
        let fill_w = fill_w.min(bar_w);
        let sx = bar_x.floor() as i32;
        let ex = (bar_x + fill_w).ceil() as i32;
        let sy = bar_y.floor() as i32;
        let ey = (bar_y + bar_h).ceil() as i32;
        let cx = bar_x + fill_w * 0.5;
        let cy = bar_y + bar_r;
        for py in sy..ey {
            for px in sx..ex {
                let d = sd_rounded_box(
                    px as f32 + 0.5 - cx,
                    py as f32 + 0.5 - cy,
                    fill_w * 0.5,
                    bar_r,
                    bar_r,
                );
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let gx = ((px as f32 - bar_x) / bar_w).clamp(0.0, 1.0);
                    let gy = ((py as f32 - bar_y) / bar_h).clamp(0.0, 1.0);
                    let mut col = lerp_rgb(tier_color, tier_hi, gx * 0.55);
                    if gy < 0.35 {
                        col = lerp_rgb(col, rgb(0xFFFFFF), (0.35 - gy) * 0.65);
                    }
                    blend_over_rgb(&mut canvas, px, py, col, cov);
                }
            }
        }
    }

    // Names centered below each avatar
    let n1 = if name1.trim().is_empty() {
        "User 1"
    } else {
        name1.trim()
    };
    let n2 = if name2.trim().is_empty() {
        "User 2"
    } else {
        name2.trim()
    };
    let n1_t = truncate_with_ellipsis(sans_b, 22.0, n1, 220.0);
    let n2_t = truncate_with_ellipsis(sans_b, 22.0, n2, 220.0);
    draw_text_centered(
        &mut canvas,
        sans_b,
        22.0,
        152.0,
        246.0,
        rgb(0xF1F4F9),
        0.96,
        &n1_t,
    );
    draw_text_centered(
        &mut canvas,
        sans_b,
        22.0,
        648.0,
        246.0,
        rgb(0xF1F4F9),
        0.96,
        &n2_t,
    );

    // Subtle outer frame
    stroke_rounded_rect(
        &mut canvas,
        10.0,
        10.0,
        (w - 20) as f32,
        (h - 20) as f32,
        16.0,
        1.5,
        rgb(0xFFFFFF),
        0.08,
    );

    canvas
}

// =========================================================================
// 3. Wanted Poster (600x820 PNG)
// =========================================================================

pub fn render_wanted_poster(
    avatar: &[u8],
    display_name: &str,
    bounty: &str,
    crime: &str,
) -> Result<Vec<u8>, String> {
    render_single_or_gif(avatar, None, DisposalMethod::Keep, |src| {
        render_wanted_poster_frame(src, display_name, bounty, crime)
    })
}

fn render_wanted_poster_frame(
    src: &RgbaImage,
    display_name: &str,
    bounty: &str,
    crime: &str,
) -> RgbaImage {
    let (w, h) = (600u32, 820u32);
    let parchment = rgb(0xE6D3A8);
    let vignette = rgb(0xB89A67);
    let ink = rgb(0x2C1D12);
    let sub_ink = rgb(0x46301F);

    let mut canvas = RgbaImage::new(w, h);
    for y in 0..h {
        let ny = (y as f32 / h as f32 - 0.5) * 2.0;
        let streak = (hash_u32(y / 2, 17) - 0.5) * 0.04;
        for x in 0..w {
            let nx = (x as f32 / w as f32 - 0.5) * 2.0;
            let dist = (nx * nx * 0.85 + ny * ny * 0.95).sqrt().clamp(0.0, 1.35);
            let vig = smoothstep(0.35, 1.28, dist);
            let grain = (hash_u32(x, y) - 0.5) * 0.09 + streak;
            let mut c = lerp_rgb(parchment, vignette, vig);
            for ch in &mut c {
                *ch = (*ch as f32 + grain * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            // Occasional subtle aged flecks
            if hash_u32(x.wrapping_mul(3), y.wrapping_mul(7)) > 0.996 {
                c = lerp_rgb(c, ink, 0.25);
            }
            canvas.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
        }
    }

    // Double espresso border + corner ticks
    stroke_rounded_rect(
        &mut canvas,
        22.0,
        22.0,
        (w - 44) as f32,
        (h - 44) as f32,
        4.0,
        5.0,
        ink,
        0.92,
    );
    stroke_rounded_rect(
        &mut canvas,
        34.0,
        34.0,
        (w - 68) as f32,
        (h - 68) as f32,
        2.0,
        2.0,
        ink,
        0.85,
    );
    for &(cx, cy) in &[
        (34.0f32, 34.0f32),
        (566.0, 34.0),
        (34.0, 786.0),
        (566.0, 786.0),
    ] {
        fill_rounded_rect(&mut canvas, cx - 5.0, cy - 5.0, 10.0, 10.0, 1.0, ink, 0.92);
    }

    // WANTED header
    let disp = fonts::display();
    let serif = fonts::serif();
    let sans_r = fonts::sans();
    let wanted_w = measure_text_tracked(disp, 108.0, "WANTED", 6.0);
    draw_text_tracked(
        &mut canvas,
        disp,
        108.0,
        (w as f32 - wanted_w) * 0.5,
        134.0,
        ink,
        0.96,
        6.0,
        "WANTED",
    );

    // Decorative rules around DEAD OR ALIVE
    fill_rect(&mut canvas, 72, 148, 528, 151, ink, 0.88);
    let doa = "DEAD OR ALIVE";
    let doa_w = measure_text_tracked(serif, 34.0, doa, 4.0);
    draw_text_tracked(
        &mut canvas,
        serif,
        34.0,
        (w as f32 - doa_w) * 0.5,
        186.0,
        sub_ink,
        0.95,
        4.0,
        doa,
    );
    fill_rect(&mut canvas, 72, 198, 286, 200, ink, 0.82);
    fill_rect(&mut canvas, 314, 198, 528, 200, ink, 0.82);
    // Tiny center diamond
    for dy in -5i32..=5 {
        let span = 5 - dy.abs();
        fill_rect(
            &mut canvas,
            300 - span,
            199 + dy,
            301 + span,
            200 + dy,
            ink,
            0.88,
        );
    }

    // Sepia framed portrait (380x380)
    let px0 = 110u32;
    let py0 = 216u32;
    let psize = 380u32;
    fill_rect(
        &mut canvas,
        px0 as i32 - 8,
        py0 as i32 - 8,
        (px0 + psize) as i32 + 8,
        (py0 + psize) as i32 + 8,
        rgb(0xD8C190),
        0.9,
    );
    stroke_rounded_rect(
        &mut canvas,
        px0 as f32 - 6.0,
        py0 as f32 - 6.0,
        psize as f32 + 12.0,
        psize as f32 + 12.0,
        2.0,
        3.0,
        ink,
        0.92,
    );

    let portrait = cover_crop(src, psize, psize);
    let sepia_dark = rgb(0x2B1C11);
    let sepia_mid = rgb(0x8D6D47);
    let sepia_hi = rgb(0xE8D6B0);
    for y in 0..psize {
        let ny = (y as f32 / psize as f32 - 0.5) * 2.0;
        for x in 0..psize {
            let nx = (x as f32 / psize as f32 - 0.5) * 2.0;
            let p = portrait.get_pixel(x, y).0;
            let mut lum = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0;
            // Vintage contrast curve
            lum = ((lum - 0.5) * 1.12 + 0.5).clamp(0.0, 1.0);
            let mut col = if lum < 0.5 {
                lerp_rgb(sepia_dark, sepia_mid, lum * 2.0)
            } else {
                lerp_rgb(sepia_mid, sepia_hi, (lum - 0.5) * 2.0)
            };
            // Inner sepia vignette + paper grain
            let pv = smoothstep(0.65, 1.38, (nx * nx + ny * ny).sqrt());
            col = lerp_rgb(col, sepia_dark, pv * 0.42);
            let gn = (hash_u32(x + 99, y + 73) - 0.5) * 18.0;
            for ch in &mut col {
                *ch = (*ch as f32 + gn).round().clamp(0.0, 255.0) as u8;
            }
            blend_over_rgb(
                &mut canvas,
                (px0 + x) as i32,
                (py0 + y) as i32,
                col,
                p[3] as f32 / 255.0,
            );
        }
    }
    stroke_rounded_rect(
        &mut canvas,
        px0 as f32,
        py0 as f32,
        psize as f32,
        psize as f32,
        0.0,
        2.0,
        ink,
        0.85,
    );

    // Uppercase display name
    let name_raw = if display_name.trim().is_empty() {
        "OUTLAW"
    } else {
        display_name.trim()
    };
    let name_upper = name_raw.to_uppercase();
    let name_sz = fit_single_line_size(serif, &name_upper, 36.0, 22.0, 480.0);
    let name_t = truncate_with_ellipsis(serif, name_sz, &name_upper, 480.0);
    draw_text_centered(
        &mut canvas,
        serif,
        name_sz,
        300.0,
        636.0,
        ink,
        0.96,
        &name_t,
    );

    // Bounty divider + readout
    fill_rect(&mut canvas, 120, 650, 480, 652, ink, 0.6);
    let bounty_str = if bounty.trim().is_empty() {
        "$100,000"
    } else {
        bounty.trim()
    };
    let bounty_sz = fit_single_line_size(disp, bounty_str, 58.0, 32.0, 480.0);
    let bounty_t = truncate_with_ellipsis(disp, bounty_sz, bounty_str, 480.0);
    draw_text_centered(
        &mut canvas,
        disp,
        bounty_sz,
        300.0,
        710.0,
        rgb(0x3D1E13),
        0.98,
        &bounty_t,
    );

    // Crime caption wrapped
    let crime_text = if crime.trim().is_empty() {
        "Crime: Disturbing the peace"
    } else {
        crime.trim()
    };
    let crime_lines = wrap_text(sans_r, 18.0, crime_text, 470.0, 2);
    let base_y = if crime_lines.len() == 1 { 750.0 } else { 738.0 };
    for (i, line) in crime_lines.iter().enumerate() {
        draw_text_centered(
            &mut canvas,
            sans_r,
            18.0,
            300.0,
            base_y + i as f32 * 24.0,
            sub_ink,
            0.94,
            line,
        );
    }

    canvas
}

// =========================================================================
// 4. Jail Overlay (512x560 PNG)
// =========================================================================

pub fn render_jail_overlay(
    avatar: &[u8],
    inmate_label: &str,
    bail_paid: bool,
) -> Result<Vec<u8>, String> {
    render_single_or_gif(avatar, None, DisposalMethod::Keep, |src| {
        render_jail_overlay_frame(src, inmate_label, bail_paid)
    })
}

fn render_jail_overlay_frame(src: &RgbaImage, inmate_label: &str, bail_paid: bool) -> RgbaImage {
    let (w, h) = (512u32, 560u32);
    let cell_h = 488u32;

    let mut canvas = RgbaImage::from_pixel(w, h, Rgba([22, 26, 33, 255]));
    let av = cover_crop(src, w, cell_h);

    // Desaturated cool-steel cover-cropped avatar
    for y in 0..cell_h {
        let ny = (y as f32 / cell_h as f32 - 0.5) * 2.0;
        for x in 0..w {
            let nx = (x as f32 / w as f32 - 0.5) * 2.0;
            let p = av.get_pixel(x, y).0;
            let lum = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
            let steel = [
                (lum * 0.88).clamp(0.0, 255.0),
                (lum * 0.93).clamp(0.0, 255.0),
                (lum * 1.03 + 6.0).clamp(0.0, 255.0),
            ];
            let vig = smoothstep(0.45, 1.38, (nx * nx + ny * ny).sqrt()) * 0.42;
            let col = [
                lerp(lerp(steel[0], p[0] as f32, 0.16), 16.0, vig)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                lerp(lerp(steel[1], p[1] as f32, 0.16), 19.0, vig)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                lerp(lerp(steel[2], p[2] as f32, 0.16), 25.0, vig)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            ];
            blend_over_rgb(&mut canvas, x as i32, y as i32, col, p[3] as f32 / 255.0);
        }
    }

    // Subtle height-chart horizontal lines behind bars
    let sans_r = fonts::sans();
    let heights = [
        "6'6\"", "6'3\"", "6'0\"", "5'9\"", "5'6\"", "5'3\"", "5'0\"", "4'9\"",
    ];
    for (idx, label) in heights.iter().enumerate() {
        let ly = 56 + idx as i32 * 52;
        if ly < cell_h as i32 - 20 {
            let major = idx % 2 == 0;
            fill_rect(
                &mut canvas,
                0,
                ly,
                w as i32,
                ly + if major { 2 } else { 1 },
                rgb(0xC5D0DF),
                if major { 0.24 } else { 0.12 },
            );
            if major {
                draw_text(
                    &mut canvas,
                    sans_r,
                    12.0,
                    10.0,
                    ly as f32 - 4.0,
                    rgb(0xD8E1EE),
                    0.36,
                    label,
                );
            }
        }
    }

    // 6 vertical metallic gunmetal bars
    let bar_count = 6u32;
    let bar_w = 24.0f32;
    let gunmetal = rgb(0x3A3F47);
    let highlight = rgb(0x7C8594);
    let dark_edge = rgb(0x1E2228);

    let step = w as f32 / bar_count as f32;
    for i in 0..bar_count {
        let bx = step * (i as f32 + 0.5) - bar_w * 0.5;
        // Soft drop shadow to the right
        for sy in 0..cell_h {
            for dx in 0..14 {
                let t = dx as f32 / 14.0;
                blend_over_rgb(
                    &mut canvas,
                    (bx + bar_w) as i32 + dx,
                    sy as i32,
                    rgb(0x090B0E),
                    (1.0 - t) * 0.42,
                );
            }
        }
        // Cylindrical shaded bar
        let bxi = bx.floor() as i32;
        let bwi = bar_w.round() as i32;
        for dx in 0..bwi {
            let u = dx as f32 / (bwi - 1).max(1) as f32;
            let col = if u < 0.28 {
                lerp_rgb(dark_edge, gunmetal, u / 0.28)
            } else if u < 0.45 {
                lerp_rgb(gunmetal, highlight, (u - 0.28) / 0.17)
            } else if u < 0.62 {
                lerp_rgb(highlight, gunmetal, (u - 0.45) / 0.17)
            } else {
                lerp_rgb(gunmetal, dark_edge, (u - 0.62) / 0.38)
            };
            fill_rect(
                &mut canvas,
                bxi + dx,
                0,
                bxi + dx + 1,
                cell_h as i32,
                col,
                1.0,
            );
        }
    }

    // Top horizontal crossbar & lower brace with rivets
    for &(by, bh) in &[(0i32, 26i32), (cell_h as i32 - 22, 22i32)] {
        for dy in 0..bh {
            let v = dy as f32 / (bh - 1).max(1) as f32;
            let col = if v < 0.35 {
                lerp_rgb(highlight, gunmetal, v / 0.35)
            } else {
                lerp_rgb(gunmetal, dark_edge, (v - 0.35) / 0.65)
            };
            fill_rect(&mut canvas, 0, by + dy, w as i32, by + dy + 1, col, 1.0);
        }
        for i in 0..bar_count {
            let cx = step * (i as f32 + 0.5);
            let cy = by as f32 + bh as f32 * 0.5;
            fill_circle(&mut canvas, cx, cy, 4.5, rgb(0x181B20), 0.9);
            fill_circle(&mut canvas, cx - 1.0, cy - 1.0, 2.5, highlight, 0.85);
        }
    }

    // Optional bold angled "BAIL PAID" stamp across the bars
    if bail_paid {
        let sw = 360u32;
        let sh = 112u32;
        let mut stamp = RgbaImage::new(sw, sh);
        let stamp_green = rgb(0x22C55E);
        let stamp_bg = rgb(0x0D3B1E);
        fill_rounded_rect(
            &mut stamp,
            4.0,
            4.0,
            (sw - 8) as f32,
            (sh - 8) as f32,
            12.0,
            stamp_bg,
            0.84,
        );
        stroke_rounded_rect(
            &mut stamp,
            6.0,
            6.0,
            (sw - 12) as f32,
            (sh - 12) as f32,
            10.0,
            6.0,
            stamp_green,
            0.98,
        );
        stroke_rounded_rect(
            &mut stamp,
            16.0,
            16.0,
            (sw - 32) as f32,
            (sh - 32) as f32,
            6.0,
            2.5,
            stamp_green,
            0.92,
        );
        let disp = fonts::display();
        let text = "BAIL PAID";
        let tw = measure_text_tracked(disp, 64.0, text, 4.0);
        draw_text_tracked(
            &mut stamp,
            disp,
            64.0,
            (sw as f32 - tw) * 0.5,
            80.0,
            rgb(0x4ADE80),
            0.98,
            4.0,
            text,
        );
        // Subtle authentic rubber-stamp distressing
        for y in 0..sh {
            for x in 0..sw {
                let p = stamp.get_pixel_mut(x, y);
                if p[3] > 0 && hash_u32(x.wrapping_mul(5), y.wrapping_mul(11)) > 0.94 {
                    p[3] = (p[3] as f32 * 0.45) as u8;
                }
            }
        }
        blit_rotated(&mut canvas, &stamp, 256.0, 250.0, -0.28, 0.96);
    }

    // Bottom prison slate band
    fill_rect(
        &mut canvas,
        0,
        cell_h as i32,
        w as i32,
        h as i32,
        rgb(0x1B2029),
        1.0,
    );
    fill_rect(
        &mut canvas,
        0,
        cell_h as i32,
        w as i32,
        cell_h as i32 + 3,
        highlight,
        0.55,
    );

    let label = if inmate_label.trim().is_empty() {
        "INMATE"
    } else {
        inmate_label.trim()
    };
    let disp = fonts::display();
    let label_up = label.to_uppercase();
    let lsz = fit_single_line_size(disp, &label_up, 40.0, 24.0, 440.0);
    let label_t = truncate_with_ellipsis(disp, lsz, &label_up, 440.0);
    draw_text_centered(
        &mut canvas,
        disp,
        lsz,
        w as f32 * 0.5,
        cell_h as f32 + 50.0,
        rgb(0xE8EDF5),
        0.98,
        &label_t,
    );

    canvas
}

// =========================================================================
// 5. Bonkify Comic Panel (760x440 PNG)
// =========================================================================

#[allow(clippy::too_many_arguments)]
fn draw_starburst(
    canvas: &mut RgbaImage,
    cx: f32,
    cy: f32,
    outer_r: f32,
    inner_r: f32,
    spikes: usize,
    phase: f32,
    color: [u8; 3],
    outline_color: Option<[u8; 3]>,
) {
    let pad = outer_r + 8.0;
    let sx = (cx - pad).floor().max(0.0) as i32;
    let sy = (cy - pad).floor().max(0.0) as i32;
    let ex = (cx + pad).ceil().min(canvas.width() as f32) as i32;
    let ey = (cy + pad).ceil().min(canvas.height() as f32) as i32;

    for py in sy..ey {
        for px in sx..ex {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let ang = dy.atan2(dx) + phase;
            let seg = ((ang / TAU * spikes as f32).rem_euclid(1.0) - 0.5).abs() * 2.0; // 0..1 triangle
            let star_r = lerp(inner_r, outer_r, seg.powf(0.85));
            let d = dist - star_r;
            if let Some(oc) = outline_color {
                let ocov = (0.5 - (d - 4.0)).clamp(0.0, 1.0);
                if ocov > 0.0 {
                    blend_over_rgb(canvas, px, py, oc, ocov);
                }
            }
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_over_rgb(canvas, px, py, color, cov);
            }
        }
    }
}

pub fn render_bonkify(bonker_avatar: &[u8], target_avatar: &[u8]) -> Result<Vec<u8>, String> {
    render_pair_or_gif(bonker_avatar, target_avatar, render_bonkify_frame)
}

fn render_bonkify_frame(bonker: &RgbaImage, target: &RgbaImage) -> RgbaImage {
    let (w, h) = (760u32, 440u32);
    let cream = rgb(0xFDF6E3);
    let cream_shade = rgb(0xEFE1C1);
    let ink = rgb(0x1F1A17);
    let bat_wood = rgb(0xC88A4B);
    let bat_hi = rgb(0xE8B982);
    let bat_shade = rgb(0x8D5726);

    let mut canvas = RgbaImage::new(w, h);
    for y in 0..h {
        let ny = (y as f32 / h as f32 - 0.5) * 2.0;
        for x in 0..w {
            let nx = (x as f32 / w as f32 - 0.5) * 2.0;
            let vig = smoothstep(0.55, 1.45, (nx * nx + ny * ny).sqrt());
            let c = lerp_rgb(cream, cream_shade, vig * 0.85);
            canvas.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
        }
    }

    // Subtle comic halftone dots near corners
    let spacing = 18i32;
    for gy in (0..h as i32).step_by(spacing as usize) {
        let row_shift = ((gy / spacing) % 2) * (spacing / 2);
        for gx in (0..w as i32).step_by(spacing as usize) {
            let px = gx + row_shift;
            let nx = (px as f32 / w as f32 - 0.5) * 2.0;
            let ny = (gy as f32 / h as f32 - 0.5) * 2.0;
            let d = (nx * nx + ny * ny).sqrt();
            if d > 0.72 {
                let r = ((d - 0.72) * 5.2).clamp(0.8, 3.8);
                fill_circle(&mut canvas, px as f32, gy as f32, r, rgb(0xD9C398), 0.36);
            }
        }
    }

    // Ground shadows
    fill_ellipse(&mut canvas, 178.0, 354.0, 82.0, 16.0, rgb(0x1F1A17), 0.14);
    fill_ellipse(&mut canvas, 560.0, 368.0, 114.0, 18.0, rgb(0x1F1A17), 0.18);

    // Curved swing motion arcs sweeping right
    for i in 0..3 {
        let radius = 190.0 + i as f32 * 24.0;
        let acx = 246.0;
        let acy = 264.0;
        let mut theta = -1.75f32;
        while theta < -0.58 {
            let px = acx + theta.cos() * radius;
            let py = acy + theta.sin() * radius;
            let t = (theta + 1.75) / 1.17;
            let dot_r = 1.6 + t * 2.4;
            blend_over_rgb(&mut canvas, px as i32, py as i32, ink, 0.25 + t * 0.25);
            if dot_r > 2.2 {
                fill_circle(&mut canvas, px, py, dot_r * 0.55, rgb(0xFF9F43), 0.22 * t);
            }
            theta += 0.025;
        }
    }

    // Comic starburst at impact point
    let icx = 468.0;
    let icy = 152.0;
    draw_starburst(
        &mut canvas,
        icx,
        icy,
        122.0,
        62.0,
        11,
        0.22,
        rgb(0xE63946),
        Some(ink),
    );
    draw_starburst(
        &mut canvas,
        icx,
        icy,
        98.0,
        50.0,
        11,
        0.22,
        rgb(0xFF8A2B),
        None,
    );
    draw_starburst(
        &mut canvas,
        icx,
        icy,
        72.0,
        38.0,
        11,
        0.22,
        rgb(0xFFD43B),
        None,
    );

    // Target avatar on right — vertically squashed (scale_y = 0.62, widened)
    let target_base = 182.0f32;
    let trx = target_base * 0.5 * 1.16;
    let try_ = target_base * 0.5 * 0.62;
    let tcx = 560.0f32;
    let tcy = 314.0f32;
    blit_ellipse_avatar(&mut canvas, target, tcx, tcy, trx, try_);
    // Tiny comedic impact redness near crown
    fill_soft_glow(
        &mut canvas,
        tcx - 24.0,
        tcy - try_ * 0.55,
        42.0,
        rgb(0xFF4D4D),
        0.24,
    );
    stroke_ellipse(&mut canvas, tcx, tcy, trx, try_, 5.0, ink, 1.0);

    // Wooden bat angled from bonker toward target's head
    let bx0 = 266.0f32;
    let by0 = 248.0f32;
    let bx1 = 486.0f32;
    let by1 = 182.0f32;
    // Ink outline
    fill_capsule(&mut canvas, bx0, by0, bx1, by1, 13.0, 26.0, ink, 1.0);
    // Main bat body
    fill_capsule(&mut canvas, bx0, by0, bx1, by1, 8.5, 21.0, bat_wood, 1.0);
    // Wood shade along lower edge
    fill_capsule(
        &mut canvas,
        bx0 + 1.0,
        by0 + 4.0,
        bx1 + 1.0,
        by1 + 7.0,
        4.0,
        11.0,
        bat_shade,
        0.55,
    );
    // Specular wood highlight along upper edge
    fill_capsule(
        &mut canvas,
        bx0 + 8.0,
        by0 - 4.0,
        bx1 - 14.0,
        by1 - 8.0,
        2.5,
        6.5,
        bat_hi,
        0.72,
    );
    // Wrapped dark grip handle
    let gx1 = lerp(bx0, bx1, 0.30);
    let gy1 = lerp(by0, by1, 0.30);
    fill_capsule(
        &mut canvas,
        bx0,
        by0,
        gx1,
        gy1,
        9.0,
        10.5,
        rgb(0x3B2F2F),
        1.0,
    );
    fill_circle(&mut canvas, bx0 - 3.0, by0 + 1.0, 11.5, ink, 1.0);
    fill_circle(&mut canvas, bx0 - 3.0, by0 + 1.0, 7.5, rgb(0x5C4636), 1.0);

    // Bonker circular avatar on left
    let bcx = 174.0f32;
    let bcy = 246.0f32;
    fill_circle(&mut canvas, bcx, bcy, 92.0, ink, 1.0);
    blit_circle_avatar(&mut canvas, bonker, bcx, bcy, 174);
    stroke_circle(&mut canvas, bcx, bcy, 88.5, 5.0, ink, 1.0);

    // "BONK!" rotated comic lettering inside starburst
    let mut bonk_buf = RgbaImage::new(220, 96);
    let disp = fonts::display();
    draw_text_outlined_centered(
        &mut bonk_buf,
        disp,
        64.0,
        110.0,
        70.0,
        rgb(0xFFFDF5),
        ink,
        5,
        "BONK!",
    );
    blit_rotated(&mut canvas, &bonk_buf, icx + 4.0, icy - 6.0, -0.18, 1.0);

    // Outer comic panel border
    stroke_rounded_rect(
        &mut canvas,
        10.0,
        10.0,
        (w - 20) as f32,
        (h - 20) as f32,
        6.0,
        8.0,
        ink,
        1.0,
    );

    canvas
}

// =========================================================================
// 6. Triggered GIF (256x304, 6 frames, 50ms delay, infinite repeat)
// =========================================================================

pub fn render_triggered_gif(avatar: &[u8]) -> Result<Vec<u8>, String> {
    let src_frames = decode_frames_bounded(avatar, Some(288))?;
    let (w, h) = (256u32, 304u32);
    let banner_h = 48u32;
    let top_h = h - banner_h;
    let disp = fonts::display();
    let frame_count = if src_frames.len() == 1 {
        6
    } else {
        src_frames.len().clamp(6, 24)
    };
    let src_meta: Vec<DecodedFrame> = src_frames
        .into_iter()
        .map(|f| DecodedFrame {
            img: cover_crop(&f.img, 288, 288),
            delay_cs: f.delay_cs,
        })
        .collect();

    // Deterministic violent jitter offsets (±8px)
    let av_offsets: [(i32, i32); 6] = [(-8, -6), (7, -8), (-5, 8), (8, 5), (-7, 2), (4, -7)];
    let txt_offsets: [(i32, i32); 6] = [(3, 1), (-3, -2), (2, -1), (-2, 2), (3, -1), (-3, 1)];

    let mut frames = Vec::with_capacity(frame_count);
    for i in 0..frame_count {
        let zoomed = frame_at_time(&src_meta, i as u64 * 5);
        let mut frame = RgbaImage::from_pixel(w, h, Rgba([180, 18, 30, 255]));
        let (ox, oy) = av_offsets[i % av_offsets.len()];
        let base_x = 16 + ox; // centered in 288 -> 256 leaves 16px margin on each side
        let base_y = 16 + oy;
        let red_mix = 0.20 + (i % 2) as f32 * 0.08;

        for y in 0..top_h {
            for x in 0..w {
                let sx = (x as i32 + base_x).clamp(0, 287) as u32;
                let sy = (y as i32 + base_y).clamp(0, 287) as u32;
                let p = zoomed.get_pixel(sx, sy).0;
                let alpha = p[3] as f32 / 255.0;
                // Blend crimson rage tint #FF1E2D onto RGB, then alpha-blend over crimson background
                let tinted = [
                    lerp(p[0] as f32, 255.0, red_mix + 0.05)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    lerp(p[1] as f32, 30.0, red_mix).round().clamp(0.0, 255.0) as u8,
                    lerp(p[2] as f32, 45.0, red_mix).round().clamp(0.0, 255.0) as u8,
                ];
                blend_over_rgb(&mut frame, x as i32, y as i32, tinted, alpha);
            }
        }

        // Solid crimson bottom banner
        fill_rect(
            &mut frame,
            0,
            top_h as i32,
            w as i32,
            h as i32,
            rgb(0xE01122),
            1.0,
        );
        fill_rect(
            &mut frame,
            0,
            top_h as i32,
            w as i32,
            top_h as i32 + 3,
            rgb(0x7A0913),
            1.0,
        );

        let (tx, ty) = txt_offsets[i % txt_offsets.len()];
        let tcx = w as f32 * 0.5 + tx as f32;
        let tby = top_h as f32 + 39.0 + ty as f32;
        draw_text_centered(
            &mut frame,
            disp,
            40.0,
            tcx + 2.0,
            tby + 2.0,
            rgb(0x5B060D),
            0.9,
            "TRIGGERED",
        );
        draw_text_centered(
            &mut frame,
            disp,
            40.0,
            tcx,
            tby,
            rgb(0xFFFFFF),
            1.0,
            "TRIGGERED",
        );

        frames.push((frame.into_raw(), 5)); // 5 centiseconds = 50ms
    }

    encode_gif(w as u16, h as u16, frames, DisposalMethod::Keep)
}

// =========================================================================
// 7. PetPet GIF (128x128, 10 frames, fps clamped 5..=30, infinite repeat)
// =========================================================================

fn draw_pet_hand(canvas: &mut RgbaImage, cx: f32, top_y: f32, tilt: f32, squash: f32) {
    let hw = 104u32;
    let hh = 64u32;
    let mut hand = RgbaImage::new(hw, hh);
    let skin = rgb(0xFFD2AD);
    let skin_shade = rgb(0xEFA980);
    let skin_hi = rgb(0xFFEBDA);
    let outline = rgb(0x2B1B15);

    // Build plump cartoon patting hand from layered capsules (outline pass, then fill pass)
    type CapsuleSegment = ((f32, f32), (f32, f32), f32, f32);
    let segments: [CapsuleSegment; 6] = [
        // Palm core
        ((38.0, 26.0), (74.0, 28.0), 16.0, 17.0),
        // Wrist extending right-up
        ((72.0, 26.0), (96.0, 18.0), 14.0, 13.0),
        // Fingers draping left/down onto avatar head
        ((34.0, 32.0), (14.0, 42.0), 8.5, 6.5),
        ((44.0, 36.0), (26.0, 50.0), 8.5, 6.5),
        ((58.0, 37.0), (44.0, 52.0), 8.5, 6.5),
        // Thumb tucked lower-right
        ((66.0, 38.0), (62.0, 49.0), 8.0, 6.5),
    ];

    // Dark outline layer
    for &(a, b, ra, rb) in &segments {
        fill_capsule(
            &mut hand,
            a.0,
            a.1,
            b.0,
            b.1,
            ra + 2.8,
            rb + 2.8,
            outline,
            1.0,
        );
    }
    // Main peach skin fill
    for &(a, b, ra, rb) in &segments {
        fill_capsule(&mut hand, a.0, a.1, b.0, b.1, ra, rb, skin, 1.0);
    }
    // Subtle shading on underside of fingers & palm
    for &((ax, ay), (bx, by), ra, rb) in &segments[2..6] {
        fill_capsule(
            &mut hand,
            ax,
            ay + 2.0,
            bx,
            by + 2.0,
            ra * 0.55,
            rb * 0.55,
            skin_shade,
            0.55,
        );
    }
    // Highlight on back of hand
    fill_ellipse(&mut hand, 54.0, 20.0, 18.0, 7.0, skin_hi, 0.65);
    // Tiny knuckle creases
    for &(kx, ky) in &[(28.0f32, 38.0f32), (39.0, 43.0), (52.0, 44.0)] {
        fill_capsule(
            &mut hand,
            kx,
            ky - 2.0,
            kx + 5.0,
            ky + 3.0,
            0.9,
            0.9,
            outline,
            0.45,
        );
    }

    // Squash hand slightly wider on impact
    let stretch_w = (hw as f32 * (1.0 + 0.08 * squash)).round() as u32;
    let stretch_h = (hh as f32 * (1.0 - 0.10 * squash)).round() as u32;
    let scaled_hand = imageops::resize(&hand, stretch_w, stretch_h, FilterType::Triangle);

    blit_rotated(
        canvas,
        &scaled_hand,
        cx,
        top_y + stretch_h as f32 * 0.5,
        tilt,
        1.0,
    );
}

pub fn render_petpet_gif(avatar: &[u8], fps: u8) -> Result<Vec<u8>, String> {
    let src_frames = decode_frames_bounded(avatar, Some(112))?;
    let clamped_fps = if fps == 0 { 16 } else { fps.clamp(5, 30) };
    let delay = ((100.0 / clamped_fps as f32).round() as u16).max(2);

    let size = 128u32;
    let frame_count = if src_frames.len() == 1 {
        10
    } else {
        src_frames.len().clamp(10, 30)
    };
    let av_frames: Vec<DecodedFrame> = src_frames
        .iter()
        .map(|f| DecodedFrame {
            img: cover_crop(&f.img, 112, 112),
            delay_cs: f.delay_cs,
        })
        .collect();

    let mut frames = Vec::with_capacity(frame_count);
    for i in 0..frame_count {
        let base_av = frame_at_time(&av_frames, i as u64 * delay as u64);
        let phase = (i as f32 / frame_count as f32) * TAU;
        let squash = 0.5 - 0.5 * phase.cos(); // 0..1 smooth press cycle

        let mut frame = RgbaImage::new(size, size); // transparent background

        // Avatar anchored near bottom, squishing wide-flat when hand presses down
        let base_r = 44.0f32;
        let rx = base_r * (1.0 + 0.22 * squash);
        let ry = base_r * (1.0 - 0.25 * squash);
        let bottom_y = 122.0f32;
        let cy = bottom_y - ry;
        let cx = 64.0f32;

        // Subtle soft drop shadow below avatar
        fill_ellipse(
            &mut frame,
            cx,
            bottom_y - 2.0,
            rx * 0.92,
            6.0,
            rgb(0x282032),
            0.25,
        );

        blit_ellipse_avatar(&mut frame, base_av, cx, cy, rx, ry);

        // Cartoon hand patting in sync with squish curve
        let hand_top_y = 2.0 + squash * 22.0;
        let hand_tilt = -0.10 + squash * 0.16;
        draw_pet_hand(
            &mut frame,
            66.0 + (phase.sin() * 2.0),
            hand_top_y,
            hand_tilt,
            squash,
        );

        // GIF transparency is binary; snap near-transparent pixels cleanly to prevent halo fringes
        for p in frame.pixels_mut() {
            if p[3] < 96 {
                *p = Rgba([0, 0, 0, 0]);
            } else {
                p[3] = 255;
            }
        }

        frames.push((frame.into_raw(), delay));
    }

    encode_gif(size as u16, size as u16, frames, DisposalMethod::Background)
}

// =========================================================================
// 8. Image Filters
// =========================================================================

pub fn apply_blur(img_bytes: &[u8], strength: u8) -> Result<Vec<u8>, String> {
    let s = strength.clamp(1, 20);
    let sigma = s as f32 * 0.75;
    render_single_or_gif(
        img_bytes,
        Some(MAX_ANIMATED_FILTER_DIM),
        DisposalMethod::Background,
        |img| imageops::blur(img, sigma),
    )
}

pub fn apply_pixelate(img_bytes: &[u8], block_size: u32) -> Result<Vec<u8>, String> {
    let bs = block_size.clamp(4, 48);
    render_single_or_gif(
        img_bytes,
        Some(MAX_ANIMATED_FILTER_DIM),
        DisposalMethod::Background,
        |img| apply_pixelate_frame(img, bs),
    )
}

fn apply_pixelate_frame(img: &RgbaImage, bs: u32) -> RgbaImage {
    let (w, h) = (img.width(), img.height());
    let mut out = RgbaImage::new(w, h);

    let mut by = 0u32;
    while by < h {
        let ey = (by + bs).min(h);
        let mut bx = 0u32;
        while bx < w {
            let ex = (bx + bs).min(w);
            let mut sr = 0u64;
            let mut sg = 0u64;
            let mut sb = 0u64;
            let mut sa = 0u64;
            let mut count = 0u64;
            for y in by..ey {
                for x in bx..ex {
                    let p = img.get_pixel(x, y).0;
                    sr += p[0] as u64;
                    sg += p[1] as u64;
                    sb += p[2] as u64;
                    sa += p[3] as u64;
                    count += 1;
                }
            }
            let avg = match (
                sr.checked_div(count),
                sg.checked_div(count),
                sb.checked_div(count),
                sa.checked_div(count),
            ) {
                (Some(r), Some(g), Some(b), Some(a)) => Rgba([r as u8, g as u8, b as u8, a as u8]),
                _ => Rgba([0, 0, 0, 0]),
            };
            for y in by..ey {
                for x in bx..ex {
                    out.put_pixel(x, y, avg);
                }
            }
            bx = ex;
        }
        by = ey;
    }

    out
}

pub fn apply_invert(img_bytes: &[u8]) -> Result<Vec<u8>, String> {
    render_single_or_gif(
        img_bytes,
        Some(MAX_ANIMATED_FILTER_DIM),
        DisposalMethod::Background,
        |src| {
            let mut img = src.clone();
            for p in img.pixels_mut() {
                p[0] = 255 - p[0];
                p[1] = 255 - p[1];
                p[2] = 255 - p[2];
            }
            img
        },
    )
}
