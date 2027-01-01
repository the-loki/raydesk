//! From the pixels of a screen to the planes that encoders take.

use super::simd::split_pairs;

/// A plane to write, and the bytes from one of its rows to the next.
pub(super) type Plane<'a> = (&'a mut [u8], usize);

/// Writes a picture as limited-range BT.601. The chroma goes into two planes, or as pairs into one.
pub(super) fn convert(
    bgra: &[u8],
    width: usize,
    (luma, step): Plane<'_>,
    chroma: &mut [Plane<'_>],
) {
    let mut line = vec![0; width];
    let rows = bgra.chunks_exact(width * 8).zip(luma.chunks_mut(step * 2));
    for (row, (rows, lines)) in rows.enumerate() {
        let (top, bottom) = rows.split_at(width * 4);
        let (upper, lower) = lines.split_at_mut(step);
        lumas(top, &mut upper[..width]);
        lumas(bottom, &mut lower[..width]);
        match chroma {
            [(pairs, step)] => chromas(top, bottom, &mut pairs[row * *step..][..width]),
            [(u, us), (v, vs)] => {
                chromas(top, bottom, &mut line);
                split_pairs(&line, &mut u[row * *us..], &mut v[row * *vs..]);
            }
            _ => {}
        }
    }
}

fn lumas(pixels: &[u8], out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { lumas_avx2(pixels, out) };
    }
    lumas_plain(pixels, out);
}

#[inline(always)]
fn lumas_plain(pixels: &[u8], out: &mut [u8]) {
    for (y, p) in out.iter_mut().zip(pixels.as_chunks::<4>().0) {
        let [b, g, r, _] = p.map(u16::from);
        *y = ((66 * r + 129 * g + 25 * b + (16 << 8) + 128) >> 8) as u8;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn lumas_avx2(pixels: &[u8], out: &mut [u8]) {
    use std::arch::x86_64::*;
    // Green counts twice, as its factor is too large for one signed byte.
    let order = _mm256_set1_epi64x(0x05060504_01020100);
    let order = _mm256_add_epi8(
        order,
        _mm256_set_epi64x(0x0808080808080808, 0, 0x0808080808080808, 0),
    );
    let factors = _mm256_set1_epi32(i32::from_le_bytes([25, 100, 66, 29]));
    let bias = _mm256_set1_epi16((16 << 8) + 128);
    let blocks = out.as_chunks_mut::<32>().0;
    let done = blocks.len() * 32;
    for (out, pixels) in blocks.iter_mut().zip(pixels.as_chunks::<128>().0) {
        let sums = |at: usize| {
            let pixels = unsafe { _mm256_loadu_si256(pixels.as_ptr().add(at * 32).cast()) };
            _mm256_maddubs_epi16(_mm256_shuffle_epi8(pixels, order), factors)
        };
        // At most 60324, which fits 16 bits without a sign.
        let words = |a, b| {
            let sums = _mm256_hadd_epi16(a, b);
            _mm256_srli_epi16::<8>(_mm256_add_epi16(sums, bias))
        };
        let bytes = _mm256_packus_epi16(words(sums(0), sums(1)), words(sums(2), sums(3)));
        let places = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        let bytes = _mm256_permutevar8x32_epi32(bytes, places);
        unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), bytes) };
    }
    lumas_plain(&pixels[done * 4..], &mut out[done..]);
}

/// Writes one pair for every two by two pixels.
fn chromas(top: &[u8], bottom: &[u8], out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { chromas_avx2(top, bottom, out) };
    }
    chromas_plain(top, bottom, out);
}

#[inline(always)]
fn chromas_plain(top: &[u8], bottom: &[u8], out: &mut [u8]) {
    let squares = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
    for (pair, (a, b)) in out.as_chunks_mut::<2>().0.iter_mut().zip(squares) {
        let mean = |c: usize| {
            let sum = u16::from(a[c]) + u16::from(a[c + 4]) + u16::from(b[c]) + u16::from(b[c + 4]);
            ((sum + 2) >> 2) as i16
        };
        let (b, g, r) = (mean(0), mean(1), mean(2));
        let sums = [112 * b - 74 * g - 38 * r, 112 * r - 94 * g - 18 * b];
        *pair = sums.map(|sum| (((sum + 128) >> 8) + 128) as u8);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn chromas_avx2(top: &[u8], bottom: &[u8], out: &mut [u8]) {
    use std::arch::x86_64::*;
    // Brings the same color of two pixels together.
    let order = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15,
    ));
    let blue = _mm256_set1_epi64x(i64::from_le_bytes([112, 0, 182, 255, 218, 255, 0, 0]));
    let red = _mm256_set1_epi64x(i64::from_le_bytes([238, 255, 162, 255, 112, 0, 0, 0]));
    let blocks = out.as_chunks_mut::<16>().0;
    let done = blocks.len() * 16;
    let rows = top
        .as_chunks::<64>()
        .0
        .iter()
        .zip(bottom.as_chunks::<64>().0);
    for (out, (top, bottom)) in blocks.iter_mut().zip(rows) {
        let sums = |row: &[u8; 64], at: usize| {
            let pixels = unsafe { _mm256_loadu_si256(row.as_ptr().add(at * 32).cast()) };
            _mm256_maddubs_epi16(_mm256_shuffle_epi8(pixels, order), _mm256_set1_epi8(1))
        };
        let pairs = |at| {
            let sums = _mm256_add_epi16(sums(top, at), sums(bottom, at));
            let means = _mm256_srli_epi16::<2>(_mm256_add_epi16(sums, _mm256_set1_epi16(2)));
            let parts = (
                _mm256_madd_epi16(means, blue),
                _mm256_madd_epi16(means, red),
            );
            let sums = _mm256_hadd_epi32(parts.0, parts.1);
            _mm256_srai_epi32::<8>(_mm256_add_epi32(sums, _mm256_set1_epi32(128)))
        };
        let words = _mm256_packs_epi32(pairs(0), pairs(1));
        let words = _mm256_add_epi16(words, _mm256_set1_epi16(128));
        // In each half, two of the first kind stand before two of the other.
        let words = _mm256_shufflehi_epi16::<0b11011000>(words);
        let words = _mm256_shufflelo_epi16::<0b11011000>(words);
        let words = _mm256_permutevar8x32_epi32(words, _mm256_setr_epi32(0, 1, 4, 5, 2, 3, 6, 7));
        let (low, high) = (
            _mm256_castsi256_si128(words),
            _mm256_extracti128_si256::<1>(words),
        );
        unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_packus_epi16(low, high)) };
    }
    chromas_plain(&top[done * 4..], &bottom[done * 4..], &mut out[done..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{simd::noise, yuv::color};

    #[test]
    fn a_row_is_the_same_on_every_processor() {
        for width in [6, 16, 32, 70, 322] {
            let (top, bottom) = (noise(width * 4), noise(width * 8));
            let bottom = &bottom[width * 4..];
            let (mut out, mut expected) = (vec![0; width], vec![0; width]);
            lumas(&top, &mut out);
            lumas_plain(&top, &mut expected);
            assert_eq!(out, expected);
            chromas(&top, bottom, &mut out);
            chromas_plain(&top, bottom, &mut expected);
            assert_eq!(out, expected);
        }
        // The brightest and the darkest sums.
        for pixel in [
            [255; 4],
            [0; 4],
            [255, 0, 0, 0],
            [0, 255, 255, 0],
            [0, 0, 255, 0],
        ] {
            let row = pixel.repeat(64);
            let (mut out, mut expected) = (vec![0; 64], vec![0; 64]);
            lumas(&row, &mut out);
            lumas_plain(&row, &mut expected);
            assert_eq!(out, expected);
            chromas(&row, &row, &mut out);
            chromas_plain(&row, &row, &mut expected);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn both_layouts_hold_the_colors_of_a_picture_up_to_its_edges() {
        let (width, height) = (70, 6);
        let bgra: Vec<u8> = noise(width / 2)
            .iter()
            .flat_map(|n| [*n, 255 - n, n / 2, 255].repeat(2))
            .collect::<Vec<_>>()
            .repeat(height);
        let (step, half) = (80, 40);
        let (mut y, mut u, mut v) = (vec![9; step * height], vec![9; half * 3], vec![9; half * 3]);
        let mut planes = [(&mut u[..], half), (&mut v[..], half)];
        convert(&bgra, width, (&mut y, step), &mut planes);
        let (mut same, mut pairs) = (vec![9; step * height], vec![9; step * 3]);
        convert(&bgra, width, (&mut same, step), &mut [(&mut pairs, step)]);
        assert_eq!(y, same);
        for row in 0..height {
            assert_eq!(&y[row * step + width..][..step - width], [9; 10]);
            for x in 0..width {
                let (cb, cr) = (u[row / 2 * half + x / 2], v[row / 2 * half + x / 2]);
                assert_eq!(pairs[row / 2 * step + x / 2 * 2..][..2], [cb, cr]);
                let shown = color(y[row * step + x], cb, cr);
                let pixel = &bgra[(row * width + x) * 4..][..4];
                let off = shown.iter().zip(pixel).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(off <= Some(3), "{x} {row}: {shown:?} {pixel:?}");
            }
        }
    }
}
