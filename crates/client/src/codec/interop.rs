use super::*;

fn tiles(n: u32) -> Bytes {
    let mut rows = Vec::with_capacity(640 * 360 * 4);
    for y in 0..15 {
        let mut line = Vec::new();
        for x in 0..40 {
            let s = (x * 97 + y * 173 + n * 53) ^ (x * y + n);
            line.extend([s as u8, (s * 5) as u8, (s * 11) as u8, 255].repeat(16));
        }
        rows.extend(line.repeat(24));
    }
    rows.into()
}

#[test]
#[ignore = "needs an NVIDIA H.264 encoder"]
fn nvenc_adapts_to_rate_changes_without_padding_idle_frames() -> Result<()> {
    use std::time::{Duration, Instant};
    let period = Duration::from_secs_f64(1. / 60.);
    let mut now = Instant::now();
    let mut budget = crate::rate::VideoBudget::new(now, period);
    let mut encoder = Encoder::new(640, 360, 60, 4_000_000, Acceleration::Nvidia)?;
    let mut decoder = Decoder::new()?;
    let mut rates = Vec::new();
    for target in [4_000_000, 1_000_000, 8_000_000] {
        assert!(encoder.bitrate(target));
        let mut bytes = 0;
        let mut start = now;
        for n in 0..90 {
            if n == 30 {
                start = now;
            }
            let packet = encoder.encode(
                &Captured {
                    width: 640,
                    height: 360,
                    bgra: tiles(n),
                },
                false,
            )?;
            assert!(decoder.decode(&packet)?.is_some());
            now = (now + period).max(budget.after_frame(now, packet.len(), target));
            if n >= 30 {
                bytes += packet.len();
            }
        }
        rates.push(((bytes * 8) as f64 / (now - start).as_secs_f64()) as u32);
    }
    let mut idle = 0;
    for _ in 0..60 {
        let packet = encoder.refresh(false)?;
        assert!(decoder.decode(&packet)?.is_some());
        idle += packet.len() * 8;
    }
    eprintln!("NVENC bit/s {rates:?} and {idle} on repeated frames");
    assert!(rates[1] < 1_400_000 && rates[1] * 2 < rates[0]);
    assert!(rates[2] > rates[1] * 2 && rates[2] < 10_000_000);
    assert!(idle < 500_000);
    Ok(())
}

#[test]
fn openh264_bounds_screen_traffic_and_sends_the_last_picture_after_pressure() -> Result<()> {
    let (width, height, fps, rate) = (640, 360, 60, 1_000_000);
    let (mut enc, _) = portable::Codec::open(
        width,
        height,
        fps,
        rate,
        Acceleration::Software,
        VideoFormat::H264,
    )?;
    let mut viewer = Decoder::new()?;
    let mut bytes = 0;
    let mut frames = 0;
    for n in 0..fps * 3 {
        let packet = enc.encode(Some(&tiles(n)), n == 0)?;
        if !packet.is_empty() {
            assert!(viewer.decode(&packet)?.is_some());
            bytes += packet.len();
            frames += 1;
        }
    }
    let traffic = bytes * 8 / 3;
    eprintln!("OpenH264 {frames} pictures in 3s at {traffic} bit/s");
    assert!(frames >= 30, "screen stopped updating");
    assert!(
        traffic < rate as usize * 3 / 2,
        "sustained bitrate {traffic}"
    );
    let blue = [225, 0, 0, 255].repeat((width * height) as usize).into();
    enc.encode(Some(&blue), false)?;
    let mut fresh = Decoder::new()?;
    let frame = fresh
        .decode(&enc.encode(None, true)?)?
        .expect("missed refresh");
    assert!(frame.bgra[0] > 180);
    Ok(())
}

#[test]
fn ffmpeg_and_openh264_exchange_pictures_and_refresh_without_lookahead() -> Result<()> {
    let (width, height) = (638, 478);
    for fps in [30, 60, 120] {
        let (mut cisco, _) = portable::Codec::open(
            width,
            height,
            fps,
            4_000_000,
            Acceleration::Software,
            VideoFormat::H264,
        )?;
        let mut av = Encoder::new(width, height, fps, 4_000_000, Acceleration::Software)?;
        let mut av_viewer = Decoder::new()?;
        let mut cisco_viewer = portable::Decoder::new()?;
        for i in 0..5 {
            let channel = if i == 0 || i == 2 { 2 } else { 0 };
            let mut pixel = [0, 0, 0, 255];
            pixel[channel] = 225;
            let frame = Captured {
                width,
                height,
                bgra: pixel.repeat((width * height) as usize).into(),
            };
            let (for_av, for_cisco) = if i == 4 {
                av_viewer = Decoder::new()?;
                cisco_viewer = portable::Decoder::new()?;
                (cisco.encode(None, true)?, av.refresh(true)?)
            } else {
                (
                    cisco.encode(Some(&frame.bgra), i == 0)?,
                    av.encode(&frame, i == 0)?,
                )
            };
            for image in [
                av_viewer
                    .decode(&for_av)?
                    .expect("delayed OpenH264 picture"),
                cisco_viewer
                    .decode(&for_cisco)?
                    .expect("delayed FFmpeg picture"),
            ] {
                assert_eq!((image.width, image.height), (width, height));
                let color = image.bgra.last_chunk::<4>().unwrap();
                assert!(
                    color[channel] >= 185 && color[2 - channel] < 32 && color[1] < 32,
                    "{color:?}"
                );
                assert_eq!(color[3], 255);
            }
        }
    }
    Ok(())
}
