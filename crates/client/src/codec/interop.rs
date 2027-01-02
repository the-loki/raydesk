use super::*;

#[cfg(ffmpeg)]
#[test]
fn portable_high_rate_slices_are_decodable_and_low_bandwidth_stays_single_slice() -> Result<()> {
    let source: Bytes = [16, 48, 212, 255].repeat(1920 * 1080).into();
    let cpus = std::thread::available_parallelism()?.get();
    for (fps, rate, limit) in [
        (120, 30_000_000, 4),
        (60, 15_000_000, 2),
        (30, 5_000_000, 1),
        (60, 1_000_000, 1),
    ] {
        let (mut enc, _) = portable::Codec::open(
            1920,
            1080,
            fps,
            rate,
            Acceleration::Software,
            VideoFormat::H264,
        )?;
        for idle in [false, true] {
            let key = enc.encode((!idle).then_some(&source), true)?;
            let slices = key
                .windows(4)
                .filter(|nal| nal[..3] == [0, 0, 1] && nal[3] & 31 == 5)
                .count();
            assert_eq!(slices, limit.min(cpus), "fps {fps} rate {rate}");
            for image in [
                Decoder::new()?.decode(&key)?,
                portable::Decoder::new()?.decode(&key)?,
            ] {
                let frame = image.unwrap();
                assert_eq!((frame.width, frame.height), (1920, 1080));
                assert!(
                    frame
                        .bgra
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|c| c[2] > 185 && c[0] < 40)
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs an NVIDIA H.264 encoder"]
fn nvenc_handles_full_and_half_size_transitions_in_one_viewer() -> Result<()> {
    let mut decoder = Decoder::new()?;
    let mut encoder = None;
    let source = Captured {
        width: 1920,
        height: 1080,
        bgra: [0, 10, 227, 255].repeat(1920 * 1080).into(),
    };
    let small = Captured {
        width: 960,
        height: 540,
        bgra: [0, 10, 227, 255].repeat(960 * 540).into(),
    };
    for frame in [&source, &small, &source] {
        let enc = Encoder::reopen(
            &mut encoder,
            (frame.width, frame.height),
            60,
            1_000_000,
            Acceleration::Nvidia,
            VideoFormat::H264,
        )?;
        for n in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(16));
            let packet = enc.encode(frame, n == 0)?;
            let out = decoder.decode(&packet)?.unwrap();
            assert_eq!((out.width, out.height), (frame.width, frame.height));
            assert!(out.bgra[2] > 190);
        }
    }
    Ok(())
}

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

fn is_keyframe(packet: &[u8]) -> bool {
    let mut units = packet.windows(4);
    units.any(|unit| unit[..3] == [0, 0, 1] && unit[3] & 31 == 5)
}

/// The bitrate falls and rises again, and a keyframe that is asked for in between keeps it.
#[cfg(ffmpeg)]
fn adapts(acceleration: Acceleration) -> Result<()> {
    let mut encoder = Encoder::new(640, 360, 60, 8_000_000, acceleration)?;
    let mut decoder = Decoder::new()?;
    let mut sizes = [0; 4];
    for (round, target) in [8_000_000, 1_000_000, 1_000_000, 8_000_000]
        .into_iter()
        .enumerate()
    {
        assert!(encoder.bitrate(target));
        for n in 0..60 {
            let picture = Captured {
                width: 640,
                height: 360,
                bgra: tiles(n),
            };
            let keyframe = n == 0 && round % 2 == 0;
            let packet = encoder.encode(&picture, keyframe)?;
            assert_eq!(is_keyframe(&packet), keyframe);
            assert!(decoder.decode(&packet)?.is_some());
            sizes[round] += packet.len();
        }
    }
    eprintln!("{} bytes each second: {sizes:?}", encoder.backend);
    assert!(sizes[1].max(sizes[2]) * 2 < sizes[0].min(sizes[3]));
    Ok(())
}

#[cfg(ffmpeg)]
#[test]
fn a_new_bitrate_takes_effect_without_a_keyframe() -> Result<()> {
    adapts(Acceleration::Software)
}

#[cfg(ffmpeg)]
#[test]
#[ignore = "needs a graphics card that encodes with VA-API"]
fn a_new_bitrate_takes_effect_on_the_card_without_a_keyframe() -> Result<()> {
    adapts(Acceleration::Vaapi)
}

#[test]
#[ignore = "needs an NVIDIA H.264 encoder"]
fn nvenc_adapts_to_rate_changes_without_padding_idle_frames() -> Result<()> {
    use std::time::{Duration, Instant};
    let period = Duration::from_secs_f64(1. / 60.);
    let mut now = Instant::now();
    let mut budget = crate::capture_schedule::VideoBudget::new(now, period);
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
            assert_eq!(is_keyframe(&packet), rates.is_empty() && n == 0);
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

#[cfg(ffmpeg)]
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
