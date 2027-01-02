use std::collections::HashMap;
use std::io::Cursor;

use ab_glyph::{Font, PxScale, ScaleFont};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder, Rgba, RgbaImage};

use crate::fun::fonts::{sans, sans_bold};

use super::error::MathError;
use super::number::{AngleUnit, Number};
use super::parser::{evaluate_with_vars, Value, MAX_INPUT_LEN};

const WIDTH: u32 = 800;
const HEIGHT: u32 = 520;
const PAD_LEFT: i32 = 68;
const PAD_RIGHT: i32 = 36;
const PAD_TOP: i32 = 56;
const PAD_BOTTOM: i32 = 52;

const X_MIN: f64 = -10.0;
const X_MAX: f64 = 10.0;
const SAMPLES: usize = 400;

const BG_COLOR: Rgba<u8> = Rgba([0x1E, 0x1F, 0x22, 0xFF]);
const PLOT_BG: Rgba<u8> = Rgba([0x2B, 0x2D, 0x31, 0xFF]);
const GRID_COLOR: Rgba<u8> = Rgba([0x38, 0x3A, 0x40, 0xFF]);
const AXIS_COLOR: Rgba<u8> = Rgba([0x94, 0x9B, 0xA4, 0xFF]);
const TEXT_COLOR: Rgba<u8> = Rgba([0xDB, 0xDE, 0xE1, 0xFF]);
const TITLE_COLOR: Rgba<u8> = Rgba([0xFF, 0xFF, 0xFF, 0xFF]);

/// Strips an optional leading `f(x) =` or `y =` declaration so users can plot
/// standard textbook notation like `f(x) = 2*x + 1` or `y = x^2 - 4`.
fn strip_function_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((lhs, rhs)) = trimmed.split_once('=') {
        let lhs_compact: String = lhs.chars().filter(|c| !c.is_whitespace()).collect();
        if lhs_compact == "f(x)" || lhs_compact == "y" {
            return rhs.trim();
        }
    }
    trimmed
}

fn rgb_from_u32(color: u32) -> Rgba<u8> {
    Rgba([
        ((color >> 16) & 0xFF) as u8,
        ((color >> 8) & 0xFF) as u8,
        (color & 0xFF) as u8,
        0xFF,
    ])
}

/// Renders a 2D plot of `expression` as a function of `x` into PNG bytes.
pub fn render_function_graph(
    expression: &str,
    angle: AngleUnit,
    accent_color: u32,
) -> Result<Vec<u8>, MathError> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
        return Err(MathError::SyntaxError("empty expression".to_string()));
    }
    if trimmed.chars().count() > MAX_INPUT_LEN {
        return Err(MathError::InputTooLong { max: MAX_INPUT_LEN });
    }

    let body = strip_function_prefix(trimmed);
    if body.is_empty() {
        return Err(MathError::SyntaxError("empty expression".to_string()));
    }

    let mut vars = HashMap::with_capacity(1);
    let mut xs = Vec::with_capacity(SAMPLES + 1);
    let mut ys: Vec<Option<f64>> = Vec::with_capacity(SAMPLES + 1);
    let mut first_err: Option<MathError> = None;

    for i in 0..=SAMPLES {
        let t = i as f64 / SAMPLES as f64;
        let x = X_MIN + t * (X_MAX - X_MIN);
        xs.push(x);

        let Ok(x_num) = Number::from_f64(x) else {
            ys.push(None);
            continue;
        };
        vars.insert("x".to_string(), Value::Scalar(x_num));

        match evaluate_with_vars(body, angle, &vars) {
            Ok(Value::Scalar(n)) => match n.to_f64() {
                Some(y) if y.is_finite() && y.abs() < 1e12 => ys.push(Some(y)),
                _ => ys.push(None),
            },
            Ok(Value::Matrix(_)) => {
                return Err(MathError::TypeError(
                    "matrices cannot be plotted as a 2D function".to_string(),
                ));
            }
            Err(err) => {
                // Fail fast on syntax / limit / unknown identifier errors so bad inputs
                // don't waste 400 evaluations.
                if matches!(
                    err,
                    MathError::SyntaxError(_)
                        | MathError::UnexpectedToken(_)
                        | MathError::UnknownIdentifier(_)
                        | MathError::ConstantReassignment(_)
                        | MathError::WrongArity { .. }
                        | MathError::InputTooLong { .. }
                        | MathError::TooManyTokens { .. }
                        | MathError::RecursionLimit { .. }
                        | MathError::TooManyStatements { .. }
                        | MathError::TypeError(_)
                ) {
                    return Err(err);
                }
                if first_err.is_none() {
                    first_err = Some(err);
                }
                ys.push(None);
            }
        }
    }

    let mut finite_ys: Vec<f64> = ys.iter().filter_map(|y| *y).collect();
    if finite_ys.is_empty() {
        return Err(first_err.unwrap_or_else(|| {
            MathError::DomainError("function has no real finite values on [-10, 10]".to_string())
        }));
    }

    // Use robust percentile bounds when a function has vertical asymptotes (e.g. tan(x), 1/x).
    finite_ys.sort_by(|a, b| a.total_cmp(b));
    let (mut y_min, mut y_max) = if finite_ys.len() >= 20 {
        let lo = finite_ys[finite_ys.len() / 50];
        let hi = finite_ys[(finite_ys.len() * 49) / 50];
        (lo, hi)
    } else {
        (finite_ys[0], finite_ys[finite_ys.len() - 1])
    };

    if (y_max - y_min).abs() < 1e-9 {
        let center = y_min;
        y_min = center - 5.0;
        y_max = center + 5.0;
    } else {
        let pad = (y_max - y_min) * 0.12;
        y_min -= pad;
        y_max += pad;
    }

    let mut img = RgbaImage::from_pixel(WIDTH, HEIGHT, BG_COLOR);
    let plot_w = WIDTH as i32 - PAD_LEFT - PAD_RIGHT;
    let plot_h = HEIGHT as i32 - PAD_TOP - PAD_BOTTOM;

    fill_rect(&mut img, PAD_LEFT, PAD_TOP, plot_w, plot_h, PLOT_BG);

    let map_x = |x: f64| -> f64 { PAD_LEFT as f64 + ((x - X_MIN) / (X_MAX - X_MIN)) * plot_w as f64 };
    let map_y = |y: f64| -> f64 { PAD_TOP as f64 + ((y_max - y) / (y_max - y_min)) * plot_h as f64 };

    let label_scale = PxScale::from(13.0);
    let label_font = sans();

    // Vertical grid & X ticks (-10..=10 step 2)
    for gx in (-10..=10).step_by(2) {
        let px = map_x(gx as f64).round() as i32;
        draw_vline(&mut img, px, PAD_TOP, PAD_TOP + plot_h, GRID_COLOR);
        let text = gx.to_string();
        let tw = measure_text(label_font, label_scale, &text);
        draw_text(
            &mut img,
            label_font,
            label_scale,
            px - (tw / 2.0) as i32,
            PAD_TOP + plot_h + 18,
            &text,
            TEXT_COLOR,
        );
    }

    // Horizontal grid & Y ticks (5 evenly spaced)
    let y_step = nice_step((y_max - y_min) / 5.0);
    let y_start = (y_min / y_step).ceil() * y_step;
    let mut gy = y_start;
    let mut guard = 0;
    while gy <= y_max + y_step * 0.01 && guard < 20 {
        let py = map_y(gy).round() as i32;
        if py >= PAD_TOP && py <= PAD_TOP + plot_h {
            draw_hline(&mut img, PAD_LEFT, PAD_LEFT + plot_w, py, GRID_COLOR);
            let label = format_tick(gy);
            let tw = measure_text(label_font, label_scale, &label);
            draw_text(
                &mut img,
                label_font,
                label_scale,
                PAD_LEFT - tw as i32 - 8,
                py + 4,
                &label,
                TEXT_COLOR,
            );
        }
        gy += y_step;
        guard += 1;
    }

    // Axes x = 0 and y = 0 when inside view
    if (X_MIN..=X_MAX).contains(&0.0) {
        let ax = map_x(0.0).round() as i32;
        draw_vline(&mut img, ax, PAD_TOP, PAD_TOP + plot_h, AXIS_COLOR);
    }
    if y_min <= 0.0 && y_max >= 0.0 {
        let ay = map_y(0.0).round() as i32;
        draw_hline(&mut img, PAD_LEFT, PAD_LEFT + plot_w, ay, AXIS_COLOR);
    }

    // Plot curve with thick line segments, breaking across discontinuities/asymptotes
    let curve_color = rgb_from_u32(accent_color);
    let max_jump = (y_max - y_min) * 0.8;
    let mut prev: Option<(f64, f64, f64)> = None;
    for (x, maybe_y) in xs.iter().zip(ys.iter()) {
        if let Some(y) = *maybe_y {
            let px = map_x(*x);
            let py = map_y(y);
            if let Some((prev_px, prev_py, prev_y)) = prev {
                if (y - prev_y).abs() <= max_jump {
                    draw_thick_line_clipped(
                        &mut img,
                        prev_px,
                        prev_py,
                        px,
                        py,
                        curve_color,
                        1.8,
                        PAD_LEFT,
                        PAD_TOP,
                        PAD_LEFT + plot_w,
                        PAD_TOP + plot_h,
                    );
                }
            }
            prev = Some((px, py, y));
        } else {
            prev = None;
        }
    }

    // Title
    let title = if trimmed.chars().count() > 56 {
        format!("{}...", trimmed.chars().take(53).collect::<String>())
    } else {
        trimmed.to_string()
    };
    draw_text(
        &mut img,
        sans_bold(),
        PxScale::from(20.0),
        PAD_LEFT,
        34,
        &title,
        TITLE_COLOR,
    );

    let mut out = Vec::new();
    let encoder = PngEncoder::new(Cursor::new(&mut out));
    encoder
        .write_image(&img, WIDTH, HEIGHT, ColorType::Rgba8.into())
        .map_err(|_| MathError::Overflow)?;
    Ok(out)
}

fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let exp = raw.log10().floor();
    let frac = raw / 10_f64.powf(exp);
    let nice = if frac < 1.5 {
        1.0
    } else if frac < 3.5 {
        2.0
    } else if frac < 7.5 {
        5.0
    } else {
        10.0
    };
    nice * 10_f64.powf(exp)
}

fn format_tick(val: f64) -> String {
    let v = if val.abs() < 1e-10 { 0.0 } else { val };
    if (v - v.round()).abs() < 1e-6 && v.abs() < 1e9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

fn fill_rect(img: &mut RgbaImage, x: i32, y: i32, w: i32, h: i32, color: Rgba<u8>) {
    for py in y..(y + h) {
        for px in x..(x + w) {
            if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                img.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}

fn draw_hline(img: &mut RgbaImage, x0: i32, x1: i32, y: i32, color: Rgba<u8>) {
    if y < 0 || (y as u32) >= img.height() {
        return;
    }
    for x in x0..=x1 {
        if x >= 0 && (x as u32) < img.width() {
            img.put_pixel(x as u32, y as u32, color);
        }
    }
}

fn draw_vline(img: &mut RgbaImage, x: i32, y0: i32, y1: i32, color: Rgba<u8>) {
    if x < 0 || (x as u32) >= img.width() {
        return;
    }
    for y in y0..=y1 {
        if y >= 0 && (y as u32) < img.height() {
            img.put_pixel(x as u32, y as u32, color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_thick_line_clipped(
    img: &mut RgbaImage,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    color: Rgba<u8>,
    radius: f64,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil() as usize;
    let steps = steps.max(1);
    let r_ceil = radius.ceil() as i32;

    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let cx = x0 + dx * t;
        let cy = y0 + dy * t;
        let ix = cx.round() as i32;
        let iy = cy.round() as i32;
        for oy in -r_ceil..=r_ceil {
            for ox in -r_ceil..=r_ceil {
                let px = ix + ox;
                let py = iy + oy;
                if px < min_x || px > max_x || py < min_y || py > max_y {
                    continue;
                }
                let dist = ((px as f64 - cx).powi(2) + (py as f64 - cy).powi(2)).sqrt();
                if dist <= radius {
                    let alpha = ((radius - dist + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                    blend_pixel(img, px as u32, py as u32, color, alpha);
                }
            }
        }
    }
}

fn blend_pixel(img: &mut RgbaImage, x: u32, y: u32, src: Rgba<u8>, alpha: u8) {
    if x >= img.width() || y >= img.height() || alpha == 0 {
        return;
    }
    let dst = *img.get_pixel(x, y);
    let a = alpha as f32 / 255.0;
    let inv = 1.0 - a;
    img.put_pixel(
        x,
        y,
        Rgba([
            (src[0] as f32 * a + dst[0] as f32 * inv).round() as u8,
            (src[1] as f32 * a + dst[1] as f32 * inv).round() as u8,
            (src[2] as f32 * a + dst[2] as f32 * inv).round() as u8,
            0xFF,
        ]),
    );
}

fn measure_text(font: &impl Font, scale: PxScale, text: &str) -> f32 {
    let scaled = font.as_scaled(scale);
    let mut width = 0.0_f32;
    for ch in text.chars() {
        width += scaled.h_advance(scaled.glyph_id(ch));
    }
    width
}

fn draw_text(
    img: &mut RgbaImage,
    font: &impl Font,
    scale: PxScale,
    x: i32,
    baseline_y: i32,
    text: &str,
    color: Rgba<u8>,
) {
    let scaled = font.as_scaled(scale);
    let mut caret_x = x as f32;
    for ch in text.chars() {
        let glyph_id = scaled.glyph_id(ch);
        let glyph = glyph_id.with_scale_and_position(
            scale,
            ab_glyph::point(caret_x, baseline_y as f32),
        );
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= 0 && py >= 0 {
                    let alpha = (cov.clamp(0.0, 1.0) * 255.0) as u8;
                    blend_pixel(img, px as u32, py as u32, color, alpha);
                }
            });
        }
        caret_x += scaled.h_advance(glyph_id);
    }
}
