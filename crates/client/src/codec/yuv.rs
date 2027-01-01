use super::{
    resample::{Columns, merge},
    simd::vectorized,
    *,
};

pub(super) struct I420<'a> {
    pub width: usize,
    pub height: usize,
    pub strides: (usize, usize, usize),
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
}

pub(super) fn present(
    yuv: &I420<'_>,
    room: Room,
    buffers: &[DisplayBuffer],
) -> Result<Option<Captured>> {
    let (width, height) = (yuv.width, yuv.height);
    let (width, height) = (width as u32, height as u32);
    frame_len(width, height)?;
    ensure!(
        width.is_multiple_of(2) && height.is_multiple_of(2),
        "invalid I420 dimensions"
    );
    let target = room.fit(width, height);
    display::convert(target, buffers, |out| {
        let bgra = &mut out[..(target.0 * target.1 * 4) as usize];
        if target == (width, height) {
            whole(yuv, bgra);
        } else if (target.0 * 2, target.1 * 2) == (width, height) {
            half(yuv, bgra);
        } else {
            resize(yuv, target, bgra);
        }
        Ok(())
    })
}

// The chroma of a row serves two of them. The decoder's planes have independent strides.
fn whole(yuv: &I420<'_>, bgra: &mut [u8]) {
    let (w, (ys, us, vs)) = (yuv.width, yuv.strides);
    let (mut u, mut v) = (vec![0; w], vec![0; w]);
    for (row, out) in bgra.chunks_exact_mut(w * 4).enumerate() {
        if row % 2 == 0 {
            twice(&yuv.u[row / 2 * us..], &mut u);
            twice(&yuv.v[row / 2 * vs..], &mut v);
        }
        colors(&yuv.y[row * ys..], &u, &v, out);
    }
}

// An I420 chroma pair already covers exactly one output pixel at half size.
fn half(yuv: &I420<'_>, bgra: &mut [u8]) {
    let (w, (ys, us, vs)) = (yuv.width / 2, yuv.strides);
    let mut y = vec![0; w];
    for (row, out) in bgra.chunks_exact_mut(w * 4).enumerate() {
        let (top, bottom) = yuv.y[2 * row * ys..].split_at(ys);
        means(top, bottom, &mut y);
        colors(&y, &yuv.u[row * us..], &yuv.v[row * vs..], out);
    }
}

// Filter each plane at its native resolution before expanding to BGRA.
fn resize(yuv: &I420<'_>, (width, height): (u32, u32), bgra: &mut [u8]) {
    let (w, h) = (yuv.width as u32, yuv.height as u32);
    let (ys, us, vs) = yuv.strides;
    let luma = Columns::new(w, width);
    let chroma = Columns::new(w / 2, width);
    let mut line = vec![0; yuv.width + luma.taps().max(chroma.taps())];
    let [mut y, mut u, mut v] = [(); 3].map(|()| vec![0; width as usize]);
    for (at, out) in (0..height).zip(bgra.chunks_exact_mut(width as usize * 4)) {
        for (plane, stride, (w, h), columns, samples) in [
            (yuv.y, ys, (w, h), &luma, &mut y),
            (yuv.u, us, (w / 2, h / 2), &chroma, &mut u),
            (yuv.v, vs, (w / 2, h / 2), &chroma, &mut v),
        ] {
            merge(plane, stride, (h, height), at, &mut line[..w as usize]);
            columns.apply(&line, samples);
        }
        colors(&y, &u, &v, out);
    }
}

vectorized! {
    /// Every sample twice.
    fn twice(samples: &[u8], out: &mut [u8]) {
        for (pair, sample) in out.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
            *pair = [*sample; 2];
        }
    }
}

vectorized! {
    /// The means of two by two samples.
    fn means(top: &[u8], bottom: &[u8], out: &mut [u8]) {
        let squares = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (mean, ([a, b], [c, d])) in out.iter_mut().zip(squares) {
            let sum = u16::from(*a) + u16::from(*b) + u16::from(*c) + u16::from(*d);
            *mean = ((sum + 2) >> 2) as u8;
        }
    }
}

/// Writes one row from limited-range BT.601, with a chroma for every pixel.
fn colors(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { colors_avx2(y, u, v, out) };
    }
    colors_plain(y, u, v, out);
}

#[inline(always)]
fn colors_plain(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    let samples = y.iter().zip(u).zip(v);
    for (pixel, ((y, u), v)) in out.as_chunks_mut::<4>().0.iter_mut().zip(samples) {
        *pixel = color(*y, *u, *v);
    }
}

// The factors in 256ths are 298 for the luma, 516 for blue, -100 and -208 for green and 409 for
// red. Without their whole parts, the sums stay exact in 16 bits.
#[inline(always)]
pub(super) fn color(y: u8, u: u8, v: u8) -> [u8; 4] {
    let y = i16::from(y) - 16;
    let u = i16::from(u) - 128;
    let v = i16::from(v) - 128;
    let luma = 42 * y + 128;
    let channel = |whole: i16, part: i16| (whole + (part >> 8)).clamp(0, 255) as u8;
    [
        channel(y + 2 * u, luma + 4 * u),
        channel(y - v, luma - 100 * u + 48 * v),
        channel(y + v, luma + 153 * v),
        255,
    ]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn colors_avx2(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    use std::arch::x86_64::*;
    let wide = |samples: &[u8; 16], zero: i16| {
        let samples = unsafe { _mm_loadu_si128(samples.as_ptr().cast()) };
        _mm256_sub_epi16(_mm256_cvtepu8_epi16(samples), _mm256_set1_epi16(zero))
    };
    let times = |samples, factor| _mm256_mullo_epi16(samples, _mm256_set1_epi16(factor));
    let add = |a, b| _mm256_add_epi16(a, b);
    let channel = |whole, part| add(whole, _mm256_srai_epi16::<8>(part));
    let samples = y.as_chunks::<16>().0.iter().zip(u.as_chunks::<16>().0);
    let samples = samples.zip(v.as_chunks::<16>().0);
    let blocks = out.as_chunks_mut::<64>().0;
    let done = blocks.len() * 16;
    for (out, ((y, u), v)) in blocks.iter_mut().zip(samples) {
        let (y, u, v) = (wide(y, 16), wide(u, 128), wide(v, 128));
        let luma = add(times(y, 42), _mm256_set1_epi16(128));
        let blue = channel(add(y, add(u, u)), add(luma, _mm256_slli_epi16::<2>(u)));
        let green = add(luma, _mm256_sub_epi16(times(v, 48), times(u, 100)));
        let green = channel(_mm256_sub_epi16(y, v), green);
        let red = channel(add(y, v), add(luma, times(v, 153)));
        // Within each half: eight of blue and green, then eight of red and the opaque alpha.
        let bg = _mm256_packus_epi16(blue, green);
        let bg = _mm256_unpacklo_epi8(bg, _mm256_unpackhi_epi64(bg, bg));
        let ra = _mm256_packus_epi16(red, _mm256_set1_epi16(255));
        let ra = _mm256_unpacklo_epi8(ra, _mm256_unpackhi_epi64(ra, ra));
        let (a, b) = (_mm256_unpacklo_epi16(bg, ra), _mm256_unpackhi_epi16(bg, ra));
        let (front, back) = out.split_at_mut(32);
        unsafe {
            let first = _mm256_permute2x128_si256::<0x20>(a, b);
            _mm256_storeu_si256(front.as_mut_ptr().cast(), first);
            let second = _mm256_permute2x128_si256::<0x31>(a, b);
            _mm256_storeu_si256(back.as_mut_ptr().cast(), second);
        }
    }
    let width = out.len() / 4;
    colors_plain(
        &y[done..width],
        &u[done..width],
        &v[done..width],
        &mut out[done * 4..],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::simd::noise;

    #[test]
    fn every_color_is_rounded_as_the_standard_asks() {
        for y in 0..=255u8 {
            for (u, v) in (0..=255)
                .step_by(5)
                .flat_map(|u| [(u, 255 - u), (u, u), (u, 0)])
            {
                let [l, cb, cr] =
                    [(y, 16), (u, 128), (v, 128)].map(|(n, zero)| i32::from(n) - zero);
                let channel = |sum: i32| ((298 * l + sum + 128) >> 8).clamp(0, 255) as u8;
                let expected = [516 * cb, -100 * cb - 208 * cr, 409 * cr].map(channel);
                assert_eq!(color(y, u, v)[..3], expected, "{y} {u} {v}");
            }
        }
    }

    #[test]
    fn a_row_is_the_same_on_every_processor() {
        for width in [6, 16, 70, 322] {
            let (y, u, v) = (noise(width), noise(2 * width), noise(3 * width));
            let (u, v) = (&u[width..], &v[2 * width..]);
            let (mut out, mut expected) = (vec![0; width * 4], vec![0; width * 4]);
            colors(&y, u, v, &mut out);
            colors_plain(&y, u, v, &mut expected);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn a_picture_of_one_color_keeps_it_in_every_size() {
        let (width, height) = (322, 180);
        let yuv = I420 {
            width,
            height,
            strides: (330, 170, 161),
            y: &[90; 330 * 180],
            u: &[200; 170 * 90],
            v: &[77; 161 * 90],
        };
        for target in [
            (322, 180),
            (161, 90),
            (301, 170),
            (200, 150),
            (43, 24),
            (16, 180),
        ] {
            let room = Room {
                width: target.0,
                height: target.1,
                stretch: true,
            };
            let shown = present(&yuv, room, &[]).unwrap().unwrap();
            assert_eq!((shown.width, shown.height), target);
            let expected = color(90, 200, 77);
            assert!(shown.bgra.as_chunks::<4>().0.iter().all(|p| *p == expected));
        }
    }
}
