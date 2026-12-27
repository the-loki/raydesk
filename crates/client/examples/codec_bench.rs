use anyhow::{Result, ensure};
use raydesk_client::codec::{Acceleration, Captured, Decoder, Encoder};
use std::time::Instant;

fn main() -> Result<()> {
    let backend = match std::env::args().nth(1).as_deref() {
        Some("nvenc") => Acceleration::Nvidia,
        #[cfg(ffmpeg)]
        Some("vaapi") => Acceleration::Vaapi,
        Some("cpu") => Acceleration::Software,
        _ => Acceleration::Auto,
    };
    let (w, h, factor) = if std::env::args().any(|arg| arg == "--laptop") {
        (1366, 768, 1)
    } else if std::env::args().any(|arg| arg == "--4k") {
        (3840, 2160, 2)
    } else {
        (1920, 1080, 1)
    };
    let (width, height) = if std::env::args().any(|arg| arg == "--window") {
        (1040, 585)
    } else if std::env::args().any(|arg| arg == "--half") {
        (w / 2, h / 2)
    } else {
        (w, h)
    };
    let mut enc = Encoder::new(w, h, 60, 30_000_000, backend)?;
    let mut dec = Decoder::new()?;
    let mut pixels = vec![255; (w * h * 4) as usize];
    let mut encode = Vec::new();
    let mut decode = Vec::new();
    for (n, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (n % w as usize, n / w as usize);
        pixel[..3].copy_from_slice(&[(x / 8) as u8, (y / 5) as u8, ((x ^ y) / 9) as u8]);
    }
    let mut size = 0;
    for i in 0..630 {
        pixels.rotate_left(32 * 4);
        let col = (i * 12) % (w - 480);
        for y in h / 2 - 220 * factor..h / 2 + 100 * factor {
            let offset = ((y * w + col) * 4) as usize;
            pixels[offset..offset + 480 * 4].fill(if i % 2 == 0 { 0 } else { 255 });
        }
        let frame = Captured {
            width: w,
            height: h,
            bgra: pixels.clone().into(),
        };
        let a = Instant::now();
        let data = enc.encode(&frame, i == 0)?;
        let b = Instant::now();
        let out = dec
            .decode_to_fit(&data, width, height)?
            .expect("frame delayed");
        let c = Instant::now();
        ensure!(out.width == width && out.height == height);
        let center = out.bgra[((height / 2 * width + (col + 240) * width / w) * 4) as usize];
        ensure!(
            if i % 2 == 0 {
                center < 16
            } else {
                center > 239
            },
            "unexpected center pixel {center}"
        );
        if i >= 30 {
            encode.push((b - a).as_secs_f64() * 1000.);
            decode.push((c - b).as_secs_f64() * 1000.);
            size += data.len();
        }
    }
    println!(
        "{} {w}x{h} to {width}x{height} 60 Hz 600 frames {:.2} Mbit/s",
        enc.backend,
        size as f64 * 8. / 10_000_000.
    );
    println!("decoder {}", dec.backend());
    for (stage, mut values) in [("encode", encode), ("decode", decode)] {
        values.sort_by(f64::total_cmp);
        println!(
            "{stage} p50={:.2} ms  p95={:.2} ms  p99={:.2} ms  max={:.2} ms",
            values[299], values[569], values[593], values[599]
        );
        if let Ok(budget) = std::env::var(format!("MAX_{}_MS", stage.to_uppercase())) {
            ensure!(
                values[569] <= budget.parse::<f64>()?,
                "{stage} p95 exceeded {budget} ms"
            );
        }
    }
    Ok(())
}
