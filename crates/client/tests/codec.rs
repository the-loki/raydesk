use raydesk_client::codec::{Acceleration, Captured, Decoder, Encoder, Frame};

fn sample(width: u32, height: u32, red: bool) -> Captured {
    let rgb = if red {
        [0, 0, 235, 255]
    } else {
        [210, 0, 0, 255]
    };
    Captured {
        width,
        height,
        bgra: rgb.repeat(width as usize * height as usize).into(),
    }
}

#[test]
#[ignore = "needs an NVIDIA H.264 decoder"]
fn nvdec_preserves_cropped_edges_and_frame_order_when_the_stream_resizes() {
    let mut decoder = Decoder::new().unwrap();
    for (w, h) in [(3840, 2160), (1366, 768), (638, 478), (1920, 1080)] {
        let mut enc = Encoder::new(w, h, 60, 30_000_000, Acceleration::Nvidia).unwrap();
        for n in 0..6 {
            let packet = enc.encode(&sample(w, h, n % 2 == 0), n == 0).unwrap();
            let frame = decoder.decode(&packet).unwrap().expect("delayed frame");
            assert_eq!(decoder.backend(), "NVDEC");
            assert_eq!((frame.width, frame.height), (w, h));
            let color = if n % 2 == 0 { 2 } else { 0 };
            for offset in [0, frame.bgra.len() / 2, frame.bgra.len() - 4] {
                let pixel = &frame.bgra[offset..][..4];
                assert!(
                    pixel[color] > 155 && pixel[1] < 40,
                    "{w}x{h} #{n} {pixel:?}"
                );
            }
        }
    }
}

#[test]
#[ignore = "run without device passthrough"]
fn viewer_without_a_driver_displays_the_first_frame_in_software() {
    let mut decoder = Decoder::new().unwrap();
    let mut enc = Encoder::new(320, 240, 60, 5_000_000, Acceleration::Software).unwrap();
    let packet = enc.encode(&sample(320, 240, true), true).unwrap();
    let frame = decoder.decode(&packet).unwrap().unwrap();
    assert_ne!(decoder.backend(), "NVDEC");
    assert!(frame.bgra[2] > 180);
}

#[test]
#[ignore = "needs an NVIDIA H.264 decoder with automatic fallback"]
fn nvdec_failure_recovers_at_the_next_software_keyframe() {
    let mut decoder = Decoder::new().unwrap();
    let mut enc = Encoder::new(640, 480, 60, 5_000_000, Acceleration::Software).unwrap();
    let packet = enc.encode(&sample(640, 480, true), true).unwrap();
    assert!(decoder.decode(&packet).unwrap().unwrap().bgra[2] > 180);
    assert_eq!(decoder.backend(), "NVDEC");
    // A delimiter by itself cannot return the promised complete frame.
    assert!(decoder.decode(&[0, 0, 0, 1, 9, 16]).is_err());
    assert_ne!(decoder.backend(), "NVDEC");
    let refresh = enc.encode(&sample(640, 480, false), true).unwrap();
    let recovered = decoder.decode(&refresh).unwrap().unwrap();
    assert!(recovered.bgra[0] > 180 && recovered.bgra[2] < 40);
}

#[test]
fn h264_displays_every_frame_without_lookahead_and_refreshes_on_demand() {
    let mut enc = Encoder::new(320, 240, 60, 4_000_000, Acceleration::Software).unwrap();
    let mut dec = Decoder::new().unwrap();
    for i in 0..4 {
        let red = i % 2 == 0;
        let data = enc.encode(&sample(320, 240, red), i == 3).unwrap();
        assert!(!data.is_empty());
        if i == 3 {
            dec = Decoder::new().unwrap();
        }
        let frame = dec.decode(&data).unwrap().unwrap();
        assert_eq!((frame.width, frame.height), (320, 240));
        assert_eq!(frame.bgra.len(), 320 * 240 * 4);
        let center = &frame.bgra[(120 * 320 + 160) * 4..][..4];
        assert!(center[if red { 2 } else { 0 }] > 180, "{center:?}");
        assert!(center[1] < 20);
        assert_eq!(center[3], 255);
    }
    assert!(enc.encode(&sample(640, 480, false), false).is_err());
}

#[test]
#[cfg(target_os = "linux")]
fn decoding_reuses_only_matching_released_display_buffers() {
    use raydesk_client::codec::{DisplayBuffer, Room};
    let len = 320 * 240 * 4;
    let targets =
        [(); 2].map(|_| DisplayBuffer::new(memmap2::MmapMut::map_anon(len + 64).unwrap()));
    let mut enc = Encoder::new(320, 240, 60, 4_000_000, Acceleration::Software).unwrap();
    let mut dec = Decoder::new().unwrap();
    let mut show = |red, w| {
        let data = enc.encode(&sample(320, 240, red), true).unwrap();
        let room = Room {
            width: w,
            height: 240,
            stretch: false,
        };
        let frame = dec
            .decode_to_display(&data, room, &targets)
            .unwrap()
            .unwrap();
        assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
        assert!(
            frame
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .all(|c| c[3] == 255 && c[if red { 2 } else { 0 }] > 180)
        );
        frame.bgra
    };
    let front = show(true, 320);
    let held = front.clone();
    drop(front);
    assert!(targets[0].contains(&held));
    let back = show(false, 320);
    assert!(targets[1].contains(&back));
    let extra = show(false, 320);
    assert!(!targets.iter().any(|t| t.contains(&extra)));
    assert!(held[2] > 180);
    drop(held);
    let small = show(false, 221);
    assert!(!targets.iter().any(|t| t.contains(&small)));
    let next = show(true, 320);
    assert!(targets[0].contains(&next));
    assert!(back[0] > 180);
    let obsolete = targets[0].clone();
    targets[0].retire();
    assert!(next[2] > 180);
    drop(next);
    assert!(
        obsolete
            .write(|_| panic!("retired mapping reused"))
            .unwrap()
            .is_none()
    );
    drop(back);
    let after_resize = show(false, 320);
    assert!(targets[1].contains(&after_resize));
}

#[test]
fn an_idle_stream_can_refresh_its_last_image_for_a_new_decoder() {
    let mut enc = Encoder::new(320, 240, 60, 2_000_000, Acceleration::Software).unwrap();
    assert!(enc.refresh(true).is_err());
    enc.encode(&sample(320, 240, true), true).unwrap();
    enc.encode(&sample(320, 240, false), false).unwrap();
    let _ = enc.refresh(false).unwrap();
    let mut dec = Decoder::new().unwrap();
    let blue = dec.decode(&enc.refresh(true).unwrap()).unwrap().unwrap();
    assert_eq!((blue.width, blue.height), (320, 240));
    assert!(blue.bgra[0] > 180 && blue.bgra[2] < 20);
}

#[test]
fn decoding_for_a_window_tracks_its_size_without_enlarging_the_source() {
    let mut enc = Encoder::new(320, 240, 60, 4_000_000, Acceleration::Software).unwrap();
    let mut dec = Decoder::new().unwrap();
    for ((w, h), expected) in [
        ((160, 160), (160, 120)),
        ((221, 111), (148, 111)),
        ((1000, 800), (320, 240)),
        ((0, 0), (320, 240)),
        ((151, 200), (151, 113)),
    ] {
        let packet = enc.encode(&sample(320, 240, true), false).unwrap();
        let frame = dec.decode_to_fit(&packet, w, h).unwrap().unwrap();
        assert_eq!((frame.width, frame.height), expected);
        assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
        assert!(
            frame
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] < 30 && p[2] > 180 && p[3] == 255)
        );
    }
}

// Independent area reference over the decoded pixels, including color loss in the codec.
fn area_pixel(source: &Frame, scaled: &Frame, x: u32, y: u32) -> [u8; 4] {
    let x0 = f64::from(x) * f64::from(source.width) / f64::from(scaled.width);
    let x1 = f64::from(x + 1) * f64::from(source.width) / f64::from(scaled.width);
    let y0 = f64::from(y) * f64::from(source.height) / f64::from(scaled.height);
    let y1 = f64::from(y + 1) * f64::from(source.height) / f64::from(scaled.height);
    let mut sum = [0.; 4];
    for j in y0.floor() as u32..y1.ceil() as u32 {
        for i in x0.floor() as u32..x1.ceil() as u32 {
            let w = x1.min(f64::from(i + 1)) - x0.max(f64::from(i));
            let h = y1.min(f64::from(j + 1)) - y0.max(f64::from(j));
            let offset = ((j * source.width + i) * 4) as usize;
            for (value, sample) in sum.iter_mut().zip(&source.bgra[offset..offset + 4]) {
                *value += w * h * f64::from(*sample);
            }
        }
    }
    sum.map(|v| (v / ((x1 - x0) * (y1 - y0))).round() as u8)
}

#[test]
fn a_window_with_fractional_scaling_preserves_fine_rows() {
    let (width, height) = (638, 478);
    let mut encoder = Encoder::new(width, height, 60, 15_000_000, Acceleration::Software).unwrap();
    let mut pixels = Vec::new();
    for y in 0..height {
        let level = if y % 2 == 0 { 48 } else { 208 };
        pixels.extend([level, level, level, 255].repeat(width as usize));
    }
    let data = encoder
        .encode(
            &Captured {
                width,
                height,
                bgra: pixels.into(),
            },
            true,
        )
        .unwrap();
    let original = Decoder::new().unwrap().decode(&data).unwrap().unwrap();
    for limit in [347, 205, 81] {
        let scaled = Decoder::new()
            .unwrap()
            .decode_to_fit(&data, limit, limit)
            .unwrap()
            .unwrap();
        assert_eq!(scaled.width, limit);
        for y in 0..scaled.height {
            let expected = area_pixel(&original, &scaled, 0, y)[0];
            let actual = scaled.bgra[(y * limit * 4) as usize];
            assert!(
                expected.abs_diff(actual) <= 6,
                "width {limit} row {y}: expected {expected}, got {actual}"
            );
        }
    }
}

#[test]
fn scaled_output_averages_lines_and_preserves_chroma_on_padded_rows() {
    let (width, height) = (638, 478);
    let mut enc = Encoder::new(width, height, 60, 15_000_000, Acceleration::Software).unwrap();
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let base = if y % 2 == 0 { 38u8 } else { 152 };
            let mut pixel = [base, base, base, 255];
            pixel[if x < 320 { 0 } else { 2 }] += 50;
            pixels.extend(pixel);
        }
    }
    let data = enc
        .encode(
            &Captured {
                width,
                height,
                bgra: pixels.into(),
            },
            true,
        )
        .unwrap();
    let mut dec = Decoder::new().unwrap();
    let frame = dec
        .decode_to_fit(&data, width / 2, height / 2)
        .unwrap()
        .unwrap();
    assert_eq!((frame.width, frame.height), (319, 239));
    for row in frame.bgra.as_chunks::<{ 319 * 4 }>().0 {
        for (color, expected) in [
            (row.first_chunk::<4>().unwrap(), [145, 95, 95, 255]),
            (row.last_chunk::<4>().unwrap(), [95, 95, 145, 255]),
        ] {
            assert!(
                color.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 10),
                "{color:?}"
            );
        }
    }
    let source = Decoder::new().unwrap().decode(&data).unwrap().unwrap();
    for width in [205, 347, 601] {
        let frame = Decoder::new()
            .unwrap()
            .decode_to_fit(&data, width, height)
            .unwrap()
            .unwrap();
        assert_eq!(frame.width, width);
        for y in 0..frame.height {
            for x in [0, width - 1] {
                let expected = area_pixel(&source, &frame, x, y);
                let start = ((y * width + x) * 4) as usize;
                let actual = &frame.bgra[start..start + 4];
                assert!(
                    actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 6),
                    "{width} at {x},{y}: expected {expected:?}, got {actual:?}"
                );
            }
        }
    }
}

#[cfg(ffmpeg)]
#[test]
#[ignore = "needs a VA-API H.264 encoder"]
fn vaapi_exposes_each_frame_without_delay_and_can_recover_an_idle_viewer() {
    let mut enc = Encoder::new(1920, 1080, 60, 30_000_000, Acceleration::Vaapi).unwrap();
    assert_eq!(enc.backend, "VA-API");
    let mut dec = Decoder::new().unwrap();
    for n in 0..15 {
        let pixels = sample(1920, 1080, n % 2 == 0);
        let data = enc.encode(&pixels, n == 0 || n == 7).unwrap();
        if n == 7 {
            dec = Decoder::new().unwrap();
        }
        let out = dec.decode(&data).unwrap().unwrap();
        assert_eq!((out.width, out.height), (1920, 1080));
        assert!(out.bgra[if n % 2 == 0 { 2 } else { 0 }] > 180);
        assert!(out.bgra[1] < 24);
    }
    let mut fresh = Decoder::new().unwrap();
    let out = fresh.decode(&enc.refresh(true).unwrap()).unwrap().unwrap();
    assert!(out.bgra[2] > 180 && out.bgra[0] < 24);
}

#[cfg(ffmpeg)]
#[test]
#[ignore = "needs an NVIDIA H.264 encoder"]
fn nvenc_keeps_only_the_latest_capture_for_idle_refresh() {
    use bytes::Bytes;
    use std::sync::Arc;
    let mut enc = Encoder::new(1920, 1080, 60, 30_000_000, Acceleration::Nvidia).unwrap();
    let mut buffers: [Arc<[u8]>; 2] =
        std::array::from_fn(|i| Arc::from(sample(1920, 1080, i == 0).bgra.as_ref()));
    for n in 0..6 {
        let index = n % 2;
        assert!(Arc::get_mut(&mut buffers[index]).is_some());
        let frame = Captured {
            width: 1920,
            height: 1080,
            bgra: Bytes::from_owner(buffers[index].clone()),
        };
        enc.encode(&frame, n == 0).unwrap();
        drop(frame);
        assert_eq!(Arc::strong_count(&buffers[index]), 2);
        assert_eq!(Arc::strong_count(&buffers[index ^ 1]), 1);
        let mut fresh = Decoder::new().unwrap();
        let idle = fresh.decode(&enc.refresh(true).unwrap()).unwrap().unwrap();
        assert!(idle.bgra[if index == 0 { 2 } else { 0 }] > 180);
    }
    drop(enc);
    assert!(buffers.iter_mut().all(|b| Arc::get_mut(b).is_some()));
}

#[cfg(not(ffmpeg))]
#[test]
#[ignore = "needs an NVIDIA H.264 encoder"]
fn nvenc_displays_every_current_picture_and_refreshes_after_reopening() {
    for (w, h, rate, acceleration) in [
        (1920, 1080, 30_000_000, Acceleration::Nvidia),
        (960, 540, 1_000_000, Acceleration::Auto),
        (638, 478, 5_000_000, Acceleration::Auto),
        (1920, 1080, 15_000_000, Acceleration::Nvidia),
    ] {
        let mut encoder = Encoder::new(w, h, 60, rate, acceleration).unwrap();
        assert_eq!(encoder.backend, "NVENC");
        assert!(encoder.refresh(true).is_err());
        let mut decoder = Decoder::new().unwrap();
        for i in 0..12 {
            let image = sample(w, h, i % 2 == 0);
            let packet = encoder.encode(&image, i == 0).unwrap();
            let out = decoder.decode(&packet).unwrap().expect("delayed frame");
            assert_eq!((out.width, out.height), (w, h));
            let color = if i % 2 == 0 { 2 } else { 0 };
            for pixel in [0, out.bgra.len() / 2, out.bgra.len() - 4] {
                assert!(out.bgra[pixel + color] > 155 && out.bgra[pixel + 1] < 40);
            }
        }
        let key = encoder.refresh(true).unwrap();
        let idle = Decoder::new().unwrap().decode(&key).unwrap().unwrap();
        assert!(idle.bgra[0] > 155 && idle.bgra[2] < 45);
    }
}

#[cfg(not(ffmpeg))]
#[test]
#[ignore = "run without device passthrough"]
fn portable_host_without_a_driver_falls_back_to_software() {
    assert!(Encoder::new(640, 480, 60, 5_000_000, Acceleration::Nvidia).is_err());
    let mut enc = Encoder::new(640, 480, 60, 5_000_000, Acceleration::Auto).unwrap();
    assert_eq!(enc.backend, "OpenH264");
    let data = enc.encode(&sample(640, 480, true), true).unwrap();
    assert!(Decoder::new().unwrap().decode(&data).unwrap().unwrap().bgra[2] > 180);
}
