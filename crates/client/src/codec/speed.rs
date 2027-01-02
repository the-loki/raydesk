use super::*;
use std::{hint::black_box, time::Instant};

fn time(name: &str, mut work: impl FnMut()) {
    for _ in 0..3 {
        work();
    }
    let mut times: Vec<_> = (0..40)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{name:44} {:7.3} ms", times[20]);
}

fn noise(len: usize) -> Vec<u8> {
    let mut seed = 1u32;
    (0..len)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect()
}

#[test]
#[ignore = "measures, build it in release mode"]
fn pixel_speed() {
    for (w, h) in [(1920u32, 1080u32), (2560, 1440)] {
        let n = (w * h) as usize;
        let bgra = Captured {
            width: w,
            height: h,
            bgra: noise(n * 4).into(),
        };
        let yuv = noise(n * 3 / 2);
        let (y, rest) = yuv.split_at(n);
        let (u, v) = rest.split_at(n / 4);
        let (wu, hu) = (w as usize, h as usize);
        let planes = yuv::I420 {
            width: wu,
            height: hu,
            strides: (wu, wu / 2, wu / 2),
            y,
            u,
            v,
        };
        println!("-- {w}x{h}");
        for (name, size) in [
            ("yuv to bgra, same size", (w, h)),
            ("yuv to bgra, half", (w / 2, h / 2)),
            ("yuv to bgra, 1040x585", (1040, 585)),
            ("yuv to bgra, 5/6", (w * 5 / 6, h * 5 / 6)),
        ] {
            let room = Room {
                width: size.0,
                height: size.1,
                stretch: true,
            };
            let len = (size.0 * size.1 * 4) as usize + DisplayBuffer::PADDING;
            let buffer = [DisplayBuffer::new(memmap2::MmapMut::map_anon(len).unwrap())];
            time(name, || {
                black_box(yuv::present(black_box(&planes), room, &buffer).unwrap());
            });
        }
        time("bgra half", || {
            black_box(black_box(&bgra).resized(w / 2, h / 2));
        });
        time("bgra to 3/4", || {
            black_box(black_box(&bgra).resized(w * 3 / 4, h * 3 / 4));
        });
        let copy = Captured {
            width: w,
            height: h,
            bgra: bgra.bgra.to_vec().into(),
        };
        time("compare equal", || {
            assert!(black_box(&bgra) == black_box(&copy));
        });
        let mut swapped = bgra.bgra.to_vec();
        time("swap red and blue", || {
            simd::swap_red_and_blue(black_box(&mut swapped));
        });
        let mut wide = vec![0; n * 4];
        time("rgb24 to bgra", || {
            simd::add_alpha(black_box(&bgra.bgra[..n * 3]), black_box(&mut wide));
        });
        let uv = &yuv[n..];
        let mut chroma = vec![0; n / 2];
        time("split nv12 chroma", || {
            let (u, v) = black_box(&mut chroma).split_at_mut(n / 4);
            simd::split_pairs(uv, u, v);
        });
        let mut luma = vec![0; n];
        let mut pairs = vec![0; n / 2];
        time("bgra to nv12", || {
            let chroma = &mut [(&mut pairs[..], wu)];
            bgra::convert(black_box(&bgra.bgra), wu, (&mut luma, wu), chroma);
        });
        time("bgra to i420", || {
            let (u, v) = pairs.split_at_mut(n / 4);
            let chroma = &mut [(u, wu / 2), (v, wu / 2)];
            bgra::convert(black_box(&bgra.bgra), wu, (&mut luma, wu), chroma);
        });
        let mut large = vec![0; n * 4];
        time("bgra doubled to this size", || {
            double(black_box(&bgra.bgra[..n]), &mut large, wu * 4);
        });
    }
    use crate::native::parity::{GROUP, protect, recover};
    let data = noise(GROUP * 1148);
    let packets: Vec<&[u8]> = data.chunks(1148).collect();
    let rows = 10;
    time("parity of 64 packets", || {
        black_box(protect(black_box(&packets), rows));
    });
    let parity = protect(&packets, rows);
    let parity: Vec<_> = (0..).zip(parity.iter().map(Vec::as_slice)).collect();
    let mut left: Vec<_> = packets.iter().copied().map(Some).collect();
    left[..rows].fill(None);
    time("10 lost ones of 64 packets", || {
        black_box(recover(black_box(&left), &parity).unwrap());
    });
}
