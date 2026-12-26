use raydesk_client::codec::{Acceleration, Decoder, Encoder, Frame};

fn sample(width: u32, height: u32, red: bool) -> Frame {
    let rgb = if red {
        [0, 0, 235, 255]
    } else {
        [210, 0, 0, 255]
    };
    Frame {
        width,
        height,
        bgra: rgb.repeat(width as usize * height as usize),
    }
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
