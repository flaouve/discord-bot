use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use kekse_bot::fun::image_engine::{
    apply_blur, apply_invert, apply_pixelate, render_bonkify, render_jail_overlay,
    render_petpet_gif, render_quote_card, render_ship_card, render_triggered_gif,
    render_wanted_poster,
};

const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn make_gradient_png(w: u32, h: u32, r_base: u8, g_base: u8, b_base: u8) -> Vec<u8> {
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let fx = (x as f32 / w.max(1) as f32) * 180.0;
            let fy = (y as f32 / h.max(1) as f32) * 140.0;
            let r = (r_base as f32 + fx * 0.4).min(255.0) as u8;
            let g = (g_base as f32 + fy * 0.5).min(255.0) as u8;
            let b = (b_base as f32 + (fx + fy) * 0.25).min(255.0) as u8;
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .expect("encode synthetic png");
    out
}

fn make_checkerboard_png(w: u32, h: u32, cell: u32) -> Vec<u8> {
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let white = ((x / cell) + (y / cell)).is_multiple_of(2);
            let p = if white {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 255])
            };
            img.put_pixel(x, y, p);
        }
    }
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .expect("encode checkerboard png");
    out
}

fn decode_png(bytes: &[u8]) -> RgbaImage {
    assert!(
        bytes.starts_with(PNG_MAGIC),
        "expected PNG magic header, got {:?}",
        &bytes[..bytes.len().min(8)]
    );
    image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .expect("decode generated PNG")
        .to_rgba8()
}

fn is_gif_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a")
}

fn gif_has_infinite_loop(bytes: &[u8]) -> bool {
    // NETSCAPE2.0 application extension followed by sub-block [0x03, 0x01, 0x00, 0x00, 0x00]
    let needle = b"NETSCAPE2.0\x03\x01\x00\x00\x00";
    bytes.windows(needle.len()).any(|w| w == needle)
}

fn decode_gif_info(bytes: &[u8]) -> (u16, u16, Vec<u16>) {
    assert!(is_gif_header(bytes), "expected GIF header");
    let mut decoder = gif::DecodeOptions::new();
    decoder.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = decoder
        .read_info(Cursor::new(bytes))
        .expect("read GIF info");
    let (w, h) = (reader.width(), reader.height());
    let mut delays = Vec::new();
    while let Some(frame) = reader.read_next_frame().expect("read GIF frame") {
        delays.push(frame.delay);
    }
    (w, h, delays)
}

fn mean_abs_diff(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut sum = 0u64;
    let total = (a.width() * a.height() * 4) as u64;
    for (pa, pb) in a.as_raw().iter().zip(b.as_raw().iter()) {
        sum += (*pa as i32 - *pb as i32).unsigned_abs() as u64;
    }
    sum as f64 / total as f64
}

#[test]
fn quote_card_dimensions_and_turkish_unicode() {
    let avatar = make_gradient_png(128, 128, 60, 120, 190);
    let tr_bytes = render_quote_card(
        &avatar,
        "Şu çılgın Türkler ğüşıöç! İnanılmaz bir gün.",
        "Çağrı Şahin",
        "cagri",
        "22 Ara 2026",
    )
    .expect("render Turkish quote card");
    let blank_bytes = render_quote_card(&avatar, "", "", "", "").expect("render blank quote card");

    let tr_img = decode_png(&tr_bytes);
    let blank_img = decode_png(&blank_bytes);
    assert_eq!(tr_img.dimensions(), (900, 450));
    assert_eq!(blank_img.dimensions(), (900, 450));
    assert!(
        mean_abs_diff(&tr_img, &blank_img) > 1.0,
        "Turkish quote card must visually differ from blank quote card"
    );
}

#[test]
fn ship_card_dimensions_and_tiers() {
    let av1 = make_gradient_png(120, 120, 220, 90, 140);
    let av2 = make_gradient_png(120, 120, 70, 130, 230);

    let low = decode_png(&render_ship_card(&av1, "Alice", &av2, "Bob", 18).unwrap());
    let mid = decode_png(&render_ship_card(&av1, "Alice", &av2, "Bob", 62).unwrap());
    let high = decode_png(&render_ship_card(&av1, "Alice", &av2, "Bob", 96).unwrap());

    assert_eq!(low.dimensions(), (800, 320));
    assert_eq!(mid.dimensions(), (800, 320));
    assert_eq!(high.dimensions(), (800, 320));
    assert!(mean_abs_diff(&low, &high) > 2.0);
    assert!(mean_abs_diff(&mid, &high) > 1.5);
}

#[test]
fn wanted_poster_dimensions_and_defaults() {
    let av = make_gradient_png(140, 140, 180, 130, 80);
    let bytes = render_wanted_poster(
        &av,
        "Kızıl Sakal",
        "",
        "Çaldığı kurabiyeleri geri vermemekle suçlanıyor.",
    )
    .expect("render wanted poster");
    let img = decode_png(&bytes);
    assert_eq!(img.dimensions(), (600, 820));
}

#[test]
fn jail_overlay_dimensions_and_bail_paid_differs_significantly() {
    let av = make_gradient_png(160, 160, 100, 150, 200);
    let unpaid_bytes = render_jail_overlay(&av, "Prisoner #42", false).expect("unpaid jail");
    let paid_bytes = render_jail_overlay(&av, "Prisoner #42", true).expect("paid jail");

    let unpaid = decode_png(&unpaid_bytes);
    let paid = decode_png(&paid_bytes);
    assert_eq!(unpaid.dimensions(), (512, 560));
    assert_eq!(paid.dimensions(), (512, 560));
    assert_ne!(unpaid_bytes, paid_bytes);
    assert!(
        mean_abs_diff(&unpaid, &paid) > 3.0,
        "bail_paid=true stamp must produce a clearly visible difference"
    );
}

#[test]
fn bonkify_dimensions() {
    let av1 = make_gradient_png(128, 128, 230, 160, 70);
    let av2 = make_gradient_png(128, 128, 90, 180, 220);
    let bytes = render_bonkify(&av1, &av2).expect("render bonkify");
    let img = decode_png(&bytes);
    assert_eq!(img.dimensions(), (760, 440));
}

#[test]
fn triggered_gif_frames_dimensions_and_infinite_loop() {
    let av = make_gradient_png(128, 128, 110, 110, 210);
    let bytes = render_triggered_gif(&av).expect("render triggered gif");
    assert!(
        gif_has_infinite_loop(&bytes),
        "triggered GIF must loop infinitely"
    );

    let (w, h, delays) = decode_gif_info(&bytes);
    assert_eq!((w, h), (256, 304));
    assert!(
        delays.len() >= 6,
        "expected 6+ frames, got {}",
        delays.len()
    );
    assert!(
        delays.iter().all(|&d| d == 5),
        "expected 50ms (5cs) delay, got {:?}",
        delays
    );
}

#[test]
fn petpet_gif_frames_dimensions_and_fps_delay_scaling() {
    let av = make_gradient_png(128, 128, 240, 180, 150);
    let slow_bytes = render_petpet_gif(&av, 5).expect("petpet fps 5");
    let fast_bytes = render_petpet_gif(&av, 25).expect("petpet fps 25");
    let default_bytes = render_petpet_gif(&av, 0).expect("petpet fps 0 default");

    assert!(gif_has_infinite_loop(&slow_bytes));
    assert!(gif_has_infinite_loop(&fast_bytes));
    assert!(gif_has_infinite_loop(&default_bytes));

    let (sw, sh, slow_delays) = decode_gif_info(&slow_bytes);
    let (fw, fh, fast_delays) = decode_gif_info(&fast_bytes);
    let (dw, dh, default_delays) = decode_gif_info(&default_bytes);

    assert_eq!((sw, sh), (128, 128));
    assert_eq!((fw, fh), (128, 128));
    assert_eq!((dw, dh), (128, 128));
    assert_eq!(slow_delays.len(), 10);
    assert_eq!(fast_delays.len(), 10);
    assert_eq!(default_delays.len(), 10);
    assert!(
        slow_delays[0] > fast_delays[0],
        "fps=5 delay ({}) must exceed fps=25 delay ({})",
        slow_delays[0],
        fast_delays[0]
    );
    assert!(
        default_delays.iter().all(|&d| d == 6),
        "fps=0 (default 16) expected 6cs delay, got {:?}",
        default_delays
    );
    let clamped_fast_bytes = render_petpet_gif(&av, 200).expect("petpet fps 200");
    let (_, _, clamped_fast_delays) = decode_gif_info(&clamped_fast_bytes);
    assert_eq!(clamped_fast_delays.len(), 10);
    assert!(
        clamped_fast_delays.iter().all(|&d| d == 3),
        "fps=200 (clamped to 30) expected 3cs delay, got {:?}",
        clamped_fast_delays
    );
}

#[test]
fn invert_round_trip_is_pixel_exact_and_preserves_alpha() {
    let mut img = RgbaImage::new(32, 32);
    for y in 0..32 {
        for x in 0..32 {
            img.put_pixel(
                x,
                y,
                Rgba([
                    (x * 8) as u8,
                    (y * 8) as u8,
                    ((x + y) * 4) as u8,
                    ((x * 7) % 256) as u8,
                ]),
            );
        }
    }
    let mut orig_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut orig_bytes), ImageFormat::Png)
        .unwrap();

    let once = apply_invert(&orig_bytes).expect("first invert");
    let once_img = decode_png(&once);
    assert_ne!(once_img.as_raw(), img.as_raw());
    for (p_orig, p_inv) in img.pixels().zip(once_img.pixels()) {
        assert_eq!(p_inv[3], p_orig[3], "alpha must be preserved");
    }

    let twice = apply_invert(&once).expect("second invert");
    let twice_img = decode_png(&twice);
    assert_eq!(
        twice_img.as_raw(),
        img.as_raw(),
        "invert(invert(img)) must match original exactly"
    );
}

#[test]
fn blur_and_pixelate_measurably_modify_checkerboard() {
    let checker_bytes = make_checkerboard_png(128, 128, 4);
    let checker_img = decode_png(&checker_bytes);

    let blurred_img = decode_png(&apply_blur(&checker_bytes, 6).expect("apply blur"));
    let pixel_img = decode_png(&apply_pixelate(&checker_bytes, 16).expect("apply pixelate"));

    assert_eq!(blurred_img.dimensions(), checker_img.dimensions());
    assert_eq!(pixel_img.dimensions(), checker_img.dimensions());
    assert!(
        mean_abs_diff(&checker_img, &blurred_img) > 10.0,
        "blur should significantly smooth high-contrast checkerboard"
    );
    assert!(
        mean_abs_diff(&checker_img, &pixel_img) > 10.0,
        "pixelate should significantly average high-contrast checkerboard"
    );
}

#[test]
fn weird_aspect_ratios_and_unicode_emoji_do_not_panic() {
    let skinny = make_gradient_png(1, 100, 120, 40, 200);
    let wide = make_gradient_png(100, 1, 40, 200, 120);
    let long_quote = "🚀🔥 ".repeat(120) + "Çalışmak güzeldir ğüşıöç.";

    assert_eq!(
        decode_png(&render_quote_card(&skinny, &long_quote, "Emoji 😎", "@🎉", "").unwrap())
            .dimensions(),
        (900, 450)
    );
    assert_eq!(
        decode_png(&render_ship_card(&skinny, "🌙", &wide, "☀️", 150).unwrap()).dimensions(),
        (800, 320)
    );
    assert_eq!(
        decode_png(&render_wanted_poster(&wide, "", "", "🔥").unwrap()).dimensions(),
        (600, 820)
    );
    assert_eq!(
        decode_png(&render_jail_overlay(&skinny, "", false).unwrap()).dimensions(),
        (512, 560)
    );
    assert_eq!(
        decode_png(&render_bonkify(&skinny, &wide).unwrap()).dimensions(),
        (760, 440)
    );
    assert!(is_gif_header(&render_triggered_gif(&skinny).unwrap()));
    assert!(is_gif_header(&render_petpet_gif(&wide, 200).unwrap()));
}

#[test]
fn one_by_one_image_works_across_all_renderers_and_filters() {
    let pixel = make_gradient_png(1, 1, 200, 100, 50);

    assert_eq!(
        decode_png(&render_quote_card(&pixel, "Hi", "One", "one", "today").unwrap()).dimensions(),
        (900, 450)
    );
    assert_eq!(
        decode_png(&render_ship_card(&pixel, "A", &pixel, "B", 50).unwrap()).dimensions(),
        (800, 320)
    );
    assert_eq!(
        decode_png(&render_wanted_poster(&pixel, "Tiny", "$1", "Being 1x1").unwrap()).dimensions(),
        (600, 820)
    );
    assert_eq!(
        decode_png(&render_jail_overlay(&pixel, "DOT", true).unwrap()).dimensions(),
        (512, 560)
    );
    assert_eq!(
        decode_png(&render_bonkify(&pixel, &pixel).unwrap()).dimensions(),
        (760, 440)
    );
    assert_eq!(
        decode_gif_info(&render_triggered_gif(&pixel).unwrap())
            .2
            .len(),
        6
    );
    assert_eq!(
        decode_gif_info(&render_petpet_gif(&pixel, 15).unwrap())
            .2
            .len(),
        10
    );
    assert_eq!(
        decode_png(&apply_blur(&pixel, 5).unwrap()).dimensions(),
        (1, 1)
    );
    assert_eq!(
        decode_png(&apply_pixelate(&pixel, 8).unwrap()).dimensions(),
        (1, 1)
    );
    assert_eq!(
        decode_png(&apply_invert(&pixel).unwrap()).dimensions(),
        (1, 1)
    );
}

#[test]
fn extreme_1x4096_and_4096x1_images_render_safely_and_fast() {
    let tall = make_gradient_png(1, 4096, 80, 150, 220);
    let wide = make_gradient_png(4096, 1, 220, 150, 80);

    assert_eq!(
        decode_png(&render_quote_card(&tall, "Tall", "A", "a", "").unwrap()).dimensions(),
        (900, 450)
    );
    assert_eq!(
        decode_png(&render_quote_card(&wide, "Wide", "B", "b", "").unwrap()).dimensions(),
        (900, 450)
    );
    assert_eq!(
        decode_png(&render_ship_card(&tall, "Tall", &wide, "Wide", 88).unwrap()).dimensions(),
        (800, 320)
    );
    assert_eq!(
        decode_png(&render_wanted_poster(&tall, "Slender", "$50", "Height").unwrap()).dimensions(),
        (600, 820)
    );
    assert_eq!(
        decode_png(&render_jail_overlay(&wide, "WIDE", false).unwrap()).dimensions(),
        (512, 560)
    );
    assert_eq!(
        decode_png(&render_bonkify(&tall, &wide).unwrap()).dimensions(),
        (760, 440)
    );
    assert_eq!(
        decode_gif_info(&render_triggered_gif(&tall).unwrap())
            .2
            .len(),
        6
    );
    assert_eq!(
        decode_gif_info(&render_petpet_gif(&wide, 16).unwrap())
            .2
            .len(),
        10
    );
}

#[test]
fn oversized_dimensions_above_4096_are_rejected_by_limits() {
    let too_wide = make_gradient_png(4097, 1, 10, 20, 30);
    let too_tall = make_gradient_png(1, 4097, 10, 20, 30);

    for bad in [&too_wide[..], &too_tall[..]] {
        assert!(render_quote_card(bad, "q", "a", "h", "d").is_err());
        assert!(render_ship_card(bad, "a", bad, "b", 50).is_err());
        assert!(render_wanted_poster(bad, "n", "$1", "c").is_err());
        assert!(render_jail_overlay(bad, "i", false).is_err());
        assert!(render_bonkify(bad, bad).is_err());
        assert!(render_triggered_gif(bad).is_err());
        assert!(render_petpet_gif(bad, 15).is_err());
        assert!(apply_blur(bad, 5).is_err());
        assert!(apply_pixelate(bad, 8).is_err());
        assert!(apply_invert(bad).is_err());
    }
}

#[test]
fn invalid_image_bytes_return_err_on_all_functions() {
    let corrupt: &[u8] = b"not a real image at all";
    let empty: &[u8] = &[];
    let valid = make_gradient_png(16, 16, 10, 20, 30);

    for bad in [corrupt, empty] {
        assert!(render_quote_card(bad, "q", "a", "h", "d").is_err());
        assert!(render_ship_card(bad, "a", &valid, "b", 50).is_err());
        assert!(render_ship_card(&valid, "a", bad, "b", 50).is_err());
        assert!(render_wanted_poster(bad, "n", "$1", "c").is_err());
        assert!(render_jail_overlay(bad, "i", false).is_err());
        assert!(render_bonkify(bad, &valid).is_err());
        assert!(render_bonkify(&valid, bad).is_err());
        assert!(render_triggered_gif(bad).is_err());
        assert!(render_petpet_gif(bad, 15).is_err());
        assert!(apply_blur(bad, 5).is_err());
        assert!(apply_pixelate(bad, 8).is_err());
        assert!(apply_invert(bad).is_err());
    }
}

fn make_animated_gif(w: u16, h: u16, colors: &[[u8; 4]], delay_cs: u16) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, w, h, &[]).expect("init test gif encoder");
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .expect("set repeat");
        for color in colors {
            let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for _ in 0..(w as usize * h as usize) {
                rgba.extend_from_slice(color);
            }
            let mut frame = gif::Frame::from_rgba_speed(w, h, &mut rgba, 10);
            frame.delay = delay_cs;
            frame.dispose = gif::DisposalMethod::Keep;
            encoder.write_frame(&frame).expect("write test gif frame");
        }
    }
    out
}

fn decode_gif_frames(bytes: &[u8]) -> (u16, u16, Vec<(RgbaImage, u16)>) {
    assert!(
        is_gif_header(bytes),
        "expected GIF header, got {:?}",
        &bytes[..bytes.len().min(8)]
    );
    let mut decoder = gif::DecodeOptions::new();
    decoder.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = decoder
        .read_info(Cursor::new(bytes))
        .expect("read GIF info");
    let (w, h) = (reader.width(), reader.height());
    let mut frames = Vec::new();
    while let Some(frame) = reader.read_next_frame().expect("read GIF frame") {
        let img = RgbaImage::from_raw(
            frame.width as u32,
            frame.height as u32,
            frame.buffer.to_vec(),
        )
        .expect("frame buffer to RgbaImage");
        frames.push((img, frame.delay));
    }
    (w, h, frames)
}

#[test]
fn animated_gif_invert_blur_pixelate_return_animated_gifs_with_distinct_frames() {
    let anim = make_animated_gif(
        32,
        32,
        &[[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]],
        8,
    );

    let inv = apply_invert(&anim).expect("invert animated gif");
    assert!(gif_has_infinite_loop(&inv));
    let (w, h, inv_frames) = decode_gif_frames(&inv);
    assert_eq!((w, h), (32, 32));
    assert_eq!(inv_frames.len(), 3);
    assert!(inv_frames.iter().all(|(_, d)| *d == 8));
    assert!(mean_abs_diff(&inv_frames[0].0, &inv_frames[1].0) > 10.0);
    // Inverted red (255,0,0) should be cyan-ish (0,255,255)
    let p0 = inv_frames[0].0.get_pixel(16, 16).0;
    assert!(
        p0[0] < 20 && p0[1] > 235 && p0[2] > 235,
        "expected inverted red, got {p0:?}"
    );

    let blurred = apply_blur(&anim, 4).expect("blur animated gif");
    let (_, _, blur_frames) = decode_gif_frames(&blurred);
    assert_eq!(blur_frames.len(), 3);
    assert!(mean_abs_diff(&blur_frames[0].0, &blur_frames[1].0) > 10.0);

    let pixel = apply_pixelate(&anim, 8).expect("pixelate animated gif");
    let (_, _, pix_frames) = decode_gif_frames(&pixel);
    assert_eq!(pix_frames.len(), 3);
    assert!(mean_abs_diff(&pix_frames[0].0, &pix_frames[1].0) > 10.0);
}

#[test]
fn animated_gif_bonkify_preserves_animation_for_either_or_both_users() {
    let static_av = make_gradient_png(64, 64, 200, 120, 60);
    let anim_a = make_animated_gif(48, 48, &[[255, 0, 0, 255], [0, 255, 0, 255]], 10);
    let anim_b = make_animated_gif(
        48,
        48,
        &[[0, 0, 255, 255], [255, 255, 0, 255], [255, 0, 255, 255]],
        10,
    );

    // Animated bonker + static target
    let out1 = render_bonkify(&anim_a, &static_av).expect("bonkify anim bonker");
    assert!(gif_has_infinite_loop(&out1));
    let (w1, h1, f1) = decode_gif_frames(&out1);
    assert_eq!((w1, h1), (760, 440));
    assert_eq!(f1.len(), 2);
    assert!(mean_abs_diff(&f1[0].0, &f1[1].0) > 1.0);

    // Static bonker + animated target
    let out2 = render_bonkify(&static_av, &anim_b).expect("bonkify anim target");
    let (w2, h2, f2) = decode_gif_frames(&out2);
    assert_eq!((w2, h2), (760, 440));
    assert_eq!(f2.len(), 3);
    assert!(mean_abs_diff(&f2[0].0, &f2[1].0) > 1.0);

    // Both animated
    let out3 = render_bonkify(&anim_a, &anim_b).expect("bonkify both anim");
    let (w3, h3, f3) = decode_gif_frames(&out3);
    assert_eq!((w3, h3), (760, 440));
    assert!(f3.len() >= 3);
    assert!(mean_abs_diff(&f3[0].0, &f3[1].0) > 1.0);
}

#[test]
fn animated_gif_cards_return_animated_gifs_with_distinct_frames() {
    let static_av = make_gradient_png(48, 48, 50, 90, 200);
    let anim = make_animated_gif(48, 48, &[[255, 20, 20, 255], [20, 255, 255, 255]], 10);

    let quote = render_quote_card(&anim, "Test quote", "Alice", "alice", "today")
        .expect("quote animated gif");
    let (qw, qh, qf) = decode_gif_frames(&quote);
    assert_eq!((qw, qh), (900, 450));
    assert_eq!(qf.len(), 2);
    assert!(mean_abs_diff(&qf[0].0, &qf[1].0) > 1.0);

    let ship = render_ship_card(&anim, "Alice", &static_av, "Bob", 77).expect("ship animated gif");
    let (sw, sh, sf) = decode_gif_frames(&ship);
    assert_eq!((sw, sh), (800, 320));
    assert_eq!(sf.len(), 2);
    assert!(mean_abs_diff(&sf[0].0, &sf[1].0) > 0.5);

    let wanted =
        render_wanted_poster(&anim, "Outlaw", "$999", "Testing").expect("wanted animated gif");
    let (ww, wh, wf) = decode_gif_frames(&wanted);
    assert_eq!((ww, wh), (600, 820));
    assert_eq!(wf.len(), 2);
    assert!(mean_abs_diff(&wf[0].0, &wf[1].0) > 1.0);

    let jail = render_jail_overlay(&anim, "Inmate", false).expect("jail animated gif");
    let (jw, jh, jf) = decode_gif_frames(&jail);
    assert_eq!((jw, jh), (512, 560));
    assert_eq!(jf.len(), 2);
    assert!(mean_abs_diff(&jf[0].0, &jf[1].0) > 1.0);
}

#[test]
fn animated_gif_petpet_and_triggered_use_distinct_source_frames() {
    // Compare animated input (red -> bright cyan) against static red input.
    // If only frame 0 were decoded, outputs would be byte-for-byte identical.
    let anim = make_animated_gif(64, 64, &[[255, 0, 0, 255], [0, 255, 255, 255]], 10);
    let static_first_frame = {
        let mut out = Vec::new();
        let img = RgbaImage::from_pixel(64, 64, Rgba([255, 0, 0, 255]));
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    };

    let pet_anim = render_petpet_gif(&anim, 10).expect("petpet anim");
    let pet_static = render_petpet_gif(&static_first_frame, 10).expect("petpet static");
    assert_ne!(
        pet_anim, pet_static,
        "petpet with animated GIF must differ from static first frame"
    );

    let trig_anim = render_triggered_gif(&anim).expect("triggered anim");
    let trig_static = render_triggered_gif(&static_first_frame).expect("triggered static");
    assert_ne!(
        trig_anim, trig_static,
        "triggered with animated GIF must differ from static first frame"
    );
}

#[test]
fn single_frame_gif_stays_png_for_static_renderers() {
    let single = make_animated_gif(32, 32, &[[100, 150, 200, 255]], 10);
    let inv = apply_invert(&single).expect("invert single-frame gif");
    assert!(
        inv.starts_with(PNG_MAGIC),
        "single-frame GIF should still produce PNG"
    );
    let bonk = render_bonkify(&single, &single).expect("bonkify single-frame gif");
    assert!(bonk.starts_with(PNG_MAGIC));
}

#[test]
fn animated_jail_released_preserves_animation() {
    let anim = make_animated_gif(64, 64, &[[255, 0, 0, 255], [0, 0, 255, 255]], 10);
    let released = render_jail_overlay(&anim, "Inmate", true).expect("jail released animated gif");
    let (w, h, frames) = decode_gif_frames(&released);
    assert_eq!((w, h), (512, 560));
    assert_eq!(frames.len(), 2);
    assert!(mean_abs_diff(&frames[0].0, &frames[1].0) > 1.0);
}

#[test]
fn animated_gif_with_more_than_60_frames_is_subsampled_to_60() {
    let colors: Vec<[u8; 4]> = (0..75u8).map(|i| [i * 3, 255 - i * 3, 128, 255]).collect();
    let anim = make_animated_gif(16, 16, &colors, 5);
    let out = apply_invert(&anim).expect("invert 75-frame gif");
    let (_, _, frames) = decode_gif_frames(&out);
    assert_eq!(frames.len(), 60, "output GIF must be capped at 60 frames");
}
