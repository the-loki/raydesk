use super::{
    Captured,
    resample::add_part,
    simd::{part, vectorized},
};

/// Half of a size that encoders accept, and one with at most so many lines and the same shape.
pub(crate) fn half((width, height): (u32, u32)) -> (u32, u32) {
    ((width / 2) & !1, (height / 2) & !1)
}

pub(crate) fn with_lines((width, height): (u32, u32), lines: u32) -> (u32, u32) {
    if lines >= height {
        return (width, height);
    }
    let width = u64::from(width) * u64::from(lines) / u64::from(height);
    ((width as u32).max(16) & !1, lines & !1)
}

impl Captured {
    pub(crate) fn resized(&self, width: u32, height: u32) -> Self {
        if (width, height) == (self.width, self.height) {
            return Self {
                width,
                height,
                bgra: self.bgra.clone(),
            };
        }
        // Each pixel of the result sees two by two of the source. More of them need an average.
        if width * 2 <= self.width && height * 2 <= self.height {
            return self.half().resized(width, height);
        }
        self.blended(width, height)
    }

    fn half(&self) -> Self {
        let (width, height) = half((self.width, self.height));
        if (width * 2, height * 2) != (self.width, self.height) {
            return self.blended(width, height);
        }
        let mut bgra = vec![0; (width * height * 4) as usize];
        average(&self.bgra, self.width as usize * 4, &mut bgra);
        Self {
            width,
            height,
            bgra: bgra.into(),
        }
    }

    /// Bilinear between the centers of the pixels. First down the columns, then along the rows.
    fn blended(&self, width: u32, height: u32) -> Self {
        let mut bgra = vec![0; (width * height * 4) as usize];
        blend(&self.bgra, (self.width, self.height), &mut bgra, width);
        Self {
            width,
            height,
            bgra: bgra.into(),
        }
    }
}

/// Exact 2:1 scaling has a fixed box for every pixel.
fn average(source: &[u8], stride: usize, out: &mut [u8]) {
    let mut sums = vec![0; stride];
    for (rows, out) in source
        .chunks_exact(stride * 2)
        .zip(out.chunks_exact_mut(stride / 2))
    {
        let (top, bottom) = rows.split_at(stride);
        add(top, bottom, &mut sums);
        fold(&sums, 2, out);
    }
}

vectorized! {
    fn add(a: &[u8], b: &[u8], out: &mut [u16]) {
        for ((sum, a), b) in out.iter_mut().zip(a).zip(b) {
            *sum = u16::from(*a) + u16::from(*b);
        }
    }
}

fn blend(source: &[u8], size: (u32, u32), out: &mut [u8], width: u32) {
    let stride = size.0 as usize * 4;
    let length = width as usize * 4;
    let height = (out.len() / length) as u32;
    let columns = (0..width).map(|x| between(x, width, size.0));
    let (places, weights): (Vec<_>, Vec<_>) = columns
        .map(|(place, weight)| (place, [[u16::MAX - weight; 4], [weight; 4]]))
        .unzip();
    // In 128ths, with one more pixel for the neighbour of the last one.
    let mut line = vec![0; stride + 4];
    for (y, out) in out.chunks_exact_mut(length).enumerate() {
        let (above, weight) = between(y as u32, height, size.1);
        let below = (above + 1).min(size.1 - 1);
        line.fill(0);
        add_part(
            &mut line[..stride],
            &source[above as usize * stride..],
            u16::MAX - weight,
        );
        add_part(
            &mut line[..stride],
            &source[below as usize * stride..],
            weight,
        );
        line.copy_within(stride - 4..stride, stride);
        mingle(&line, &places, &weights, out);
    }
}

/// For the four colors of a pixel, and for those of the next one.
type Weights = [[u16; 4]; 2];

/// Writes a pixel for each place in a line of 128ths, from the two pixels there.
fn mingle(line: &[u16], places: &[u32], weights: &[Weights], out: &mut [u8]) {
    let pixels = line.len() / 4;
    assert!(places.iter().all(|place| (*place as usize) + 2 <= pixels));
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { mingle_avx2(line, places, weights, out) };
    }
    mingle_plain(line, places, weights, out);
}

fn mingle_plain(line: &[u16], places: &[u32], weights: &[Weights], out: &mut [u8]) {
    let pixels = line.as_chunks::<4>().0;
    let out = out.as_chunks_mut::<4>().0.iter_mut();
    for ((out, place), [near, far]) in out.zip(places).zip(weights) {
        let (a, b) = (pixels[*place as usize], pixels[*place as usize + 1]);
        *out =
            std::array::from_fn(|c| ((part(a[c], near[c]) + part(b[c], far[c]) + 64) >> 7) as u8);
    }
}

/// Needs two pixels at every place, which `mingle` checks.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mingle_avx2(line: &[u16], places: &[u32], weights: &[Weights], out: &mut [u8]) {
    use std::arch::x86_64::*;
    let (blocks, rest) = out.as_chunks_mut::<16>();
    let (fours, last) = places.as_chunks::<4>();
    let (factors, others) = weights.as_chunks::<4>();
    for ((out, places), weights) in blocks.iter_mut().zip(fours).zip(factors) {
        let two = |at: usize| unsafe {
            let pair = |n: usize| {
                let place = places[at + n] as usize * 4;
                _mm_loadu_si128(line.as_ptr().add(place).cast())
            };
            let weights = _mm256_loadu_si256(weights[at..at + 2].as_ptr().cast());
            _mm256_mulhi_epu16(_mm256_set_m128i(pair(1), pair(0)), weights)
        };
        fold_four(two(0), two(2), 7, out);
    }
    mingle_plain(line, last, others, rest);
}

/// Adds the two pixels of each pair, and divides by this power of two.
fn fold(pairs: &[u16], power: i32, out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { fold_avx2(pairs, power, out) };
    }
    fold_plain(pairs, power, out);
}

#[inline(always)]
fn fold_plain(pairs: &[u16], power: i32, out: &mut [u8]) {
    let pairs = pairs.as_chunks::<8>().0;
    for (pair, pixel) in pairs.iter().zip(out.as_chunks_mut::<4>().0) {
        *pixel = std::array::from_fn(|c| {
            let sum = pair[c] + pair[c + 4];
            ((sum + (1 << (power - 1))) >> power) as u8
        });
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn fold_avx2(pairs: &[u16], power: i32, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let (blocks, rest) = out.as_chunks_mut::<16>();
    let (eights, last) = pairs.as_chunks::<32>();
    for (out, pixels) in blocks.iter_mut().zip(eights) {
        let pixels: *const __m256i = pixels.as_ptr().cast();
        let (a, b) = unsafe {
            (
                _mm256_loadu_si256(pixels),
                _mm256_loadu_si256(pixels.add(1)),
            )
        };
        fold_four(a, b, power, out);
    }
    fold_plain(last, power, rest);
}

/// Writes four pixels from four pairs.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn fold_four(
    a: std::arch::x86_64::__m256i,
    b: std::arch::x86_64::__m256i,
    power: i32,
    out: &mut [u8; 16],
) {
    use std::arch::x86_64::*;
    let half = _mm256_set1_epi16(1 << (power - 1));
    let sums = _mm256_add_epi16(_mm256_unpacklo_epi64(a, b), _mm256_unpackhi_epi64(a, b));
    let sums = _mm256_add_epi16(_mm256_permute4x64_epi64::<0b11011000>(sums), half);
    let sums = _mm256_srl_epi16(sums, _mm_cvtsi32_si128(power));
    let high = _mm256_extracti128_si256::<1>(sums);
    let bytes = _mm_packus_epi16(_mm256_castsi256_si128(sums), high);
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), bytes) };
}

/// Bilinear 2x at pixel centers. Each odd line holds the horizontal result
/// until the next row arrives, so no intermediate image is needed.
pub fn double(source: &[u8], target: &mut [u8], stride: usize) {
    let mut previous: Option<&mut [u8]> = None;
    let (mut lefts, mut rights) = (vec![0; stride / 2 - 4], vec![0; stride / 2 - 4]);
    for (pixels, rows) in source
        .chunks_exact(stride / 2)
        .zip(target.chunks_exact_mut(stride * 2))
    {
        let (even, odd) = rows.split_at_mut(stride);
        let (first, last) = (&pixels[..lefts.len()], &pixels[4..]);
        mix(first, last, &mut lefts);
        mix(last, first, &mut rights);
        odd[..4].copy_from_slice(&first[..4]);
        join(&lefts, &rights, &mut odd[4..stride - 4]);
        odd[stride - 4..].copy_from_slice(&last[last.len() - 4..]);
        if let Some(previous) = previous {
            mix(odd, previous, even);
            lean(previous, odd);
        } else {
            even.copy_from_slice(odd);
        }
        previous = Some(odd);
    }
}

#[inline(always)]
fn closer(a: u8, b: u8) -> u8 {
    ((3 * u16::from(a) + u16::from(b) + 2) >> 2) as u8
}

vectorized! {
    /// Writes what lies between two lines, nearer to the first.
    fn mix(near: &[u8], far: &[u8], out: &mut [u8]) {
        for ((out, a), b) in out.iter_mut().zip(near).zip(far) {
            *out = closer(*a, *b);
        }
    }
}

vectorized! {
    /// Moves a line towards another one.
    fn lean(line: &mut [u8], far: &[u8]) {
        for (a, b) in line.iter_mut().zip(far) {
            *a = closer(*a, *b);
        }
    }
}

vectorized! {
    /// Writes the pixels of two lines in turns.
    fn join(first: &[u8], second: &[u8], out: &mut [u8]) {
        let pixels = first.as_chunks::<4>().0.iter().zip(second.as_chunks::<4>().0);
        let pairs = out.as_chunks_mut::<4>().0.as_chunks_mut::<2>().0;
        for (pair, (a, b)) in pairs.iter_mut().zip(pixels) {
            *pair = [*a, *b];
        }
    }
}

/// The neighbour in the source before a place in the result, and 65536ths of the next one.
fn between(at: u32, len: u32, source: u32) -> (u32, u16) {
    let position = ((u64::from(at) * 2 + 1) * (u64::from(source) << 15)) / u64::from(len);
    let position = position.saturating_sub(1 << 15);
    ((position >> 16) as u32, (position & 0xffff) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::simd::noise;

    fn screen(width: u32, height: u32) -> Captured {
        let mut bytes = [30, 42, 72, 255].repeat((width * height) as usize);
        bytes[0] = 230;
        let last = bytes.len() - 2;
        bytes[last] = 232;
        Captured {
            width,
            height,
            bgra: bytes.into(),
        }
    }

    #[test]
    fn smaller_pictures_average_pixels_and_keep_both_edges() {
        let sizes = [(960, 540), (1366, 768), (1920, 1080)];
        let halves = sizes.map(|size| (size, half(size)));
        let others = [
            ((2560, 1440), (1920, 1080)),
            ((2560, 1440), (1280, 720)),
            ((3840, 2160), (1280, 720)),
            ((1366, 768), (1280, 718)),
        ];
        for ((width, height), (small_width, small_height)) in halves.into_iter().chain(others) {
            let small = screen(width, height).resized(small_width, small_height);
            assert_eq!((small.width, small.height), (small_width, small_height));
            let bgra = &small.bgra;
            assert_eq!(bgra.len(), (small_width * small_height * 4) as usize);
            assert!(bgra[0] > 30 && bgra[0] < 230, "{}", bgra[0]);
            assert!(bgra[bgra.len() - 2] > 72);
            assert_eq!(&bgra[100..104], &[30, 42, 72, 255]);
        }
    }

    #[test]
    fn a_line_is_the_same_on_every_processor() {
        let line: Vec<u16> = noise(37 * 8).iter().map(|n| u16::from(*n) * 128).collect();
        let (mut out, mut expected) = ([0; 37 * 4], [0; 37 * 4]);
        let sums: Vec<u16> = line.iter().map(|n| n / 64).collect();
        fold(&sums, 2, &mut out);
        fold_plain(&sums, 2, &mut expected);
        assert_eq!(out, expected);
        let (places, weights): (Vec<_>, Vec<_>) = (0..37u16)
            .map(|n| {
                (
                    u32::from(n) * 73 / 37,
                    [[65535 - n * 1800; 4], [n * 1800; 4]],
                )
            })
            .unzip();
        mingle(&line, &places, &weights, &mut out);
        mingle_plain(&line, &places, &weights, &mut expected);
        assert_eq!(out, expected);
    }

    #[test]
    fn a_limit_of_lines_keeps_the_shape_and_never_enlarges() {
        assert_eq!(with_lines((2560, 1440), 1080), (1920, 1080));
        assert_eq!(with_lines((1366, 768), 720), (1280, 720));
        assert_eq!(with_lines((1080, 1920), 720), (404, 720));
        assert_eq!(with_lines((1280, 720), 1080), (1280, 720));
    }

    #[test]
    fn doubling_preserves_corners_and_interpolates_both_axes() {
        let pixels = [
            0, 0, 20, 255, 200, 0, 20, 255, 0, 120, 20, 255, 200, 120, 20, 255,
        ];
        let mut out = [0; 64];
        double(&pixels, &mut out, 16);
        for (y, row) in out.as_chunks::<16>().0.iter().enumerate() {
            for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                assert_eq!(*pixel, [[0, 50, 150, 200][x], [0, 30, 90, 120][y], 20, 255]);
            }
        }
    }
}
