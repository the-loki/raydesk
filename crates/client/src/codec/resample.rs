//! One line of a picture from those that it covers in a picture of another size.

use super::simd::part;

/// The samples of a line that one of a line with another length covers, and its parts of each.
/// Together these are `one`.
fn shares(
    input: u32,
    output: u32,
    at: u32,
    one: u64,
) -> impl ExactSizeIterator<Item = (usize, u16)> {
    // In units of 1/output samples.
    let (start, end) = (at * input, (at + 1) * input);
    // Rounding the sums of the parts keeps their total.
    let rounded = move |covered: u32| {
        let input = u64::from(input);
        (2 * u64::from(covered) * one + input) / (2 * input)
    };
    (start / output..end.div_ceil(output)).map(move |n| {
        let from = (n * output).max(start) - start;
        let to = ((n + 1) * output).min(end) - start;
        (n as usize, (rounded(to) - rounded(from)) as u16)
    })
}

/// Averages the rows of a plane that one row of the result covers. The line holds 128ths.
pub(super) fn merge(
    plane: &[u8],
    stride: usize,
    (input, output): (u32, u32),
    at: u32,
    line: &mut [u16],
) {
    line.fill(0);
    for (row, weight) in shares(input, output, at, 65535) {
        add_part(line, &plane[row * stride..][..line.len()], weight);
    }
}

/// Adds so many 65536ths of the samples, in 128ths.
pub(super) fn add_part(line: &mut [u16], row: &[u8], weight: u16) {
    let row = &row[..line.len()];
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return unsafe { add_part_avx2(line, row, weight) };
    }
    add_part_plain(line, row, weight);
}

#[inline(always)]
fn add_part_plain(line: &mut [u16], row: &[u8], weight: u16) {
    for (sum, sample) in line.iter_mut().zip(row) {
        *sum += part(u16::from(*sample) << 7, weight);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn add_part_avx2(line: &mut [u16], row: &[u8], weight: u16) {
    use std::arch::x86_64::*;
    let (sums, rest) = line.as_chunks_mut::<16>();
    let (samples, last) = row.as_chunks::<16>();
    let weights = _mm256_set1_epi16(weight as i16);
    for (sum, samples) in sums.iter_mut().zip(samples) {
        unsafe {
            let samples = _mm256_cvtepu8_epi16(_mm_loadu_si128(samples.as_ptr().cast()));
            let parts = _mm256_mulhi_epu16(_mm256_slli_epi16::<7>(samples), weights);
            let sum = sum.as_mut_ptr().cast();
            _mm256_storeu_si256(sum, _mm256_add_epi16(_mm256_loadu_si256(sum), parts));
        }
    }
    add_part_plain(rest, last, weight);
}

const TAPS: usize = 4;

/// How much each sample of a line adds to those of a line with another length.
pub(super) struct Columns {
    first: Vec<u32>,
    /// For groups of neighbours, in 16384ths.
    weights: Vec<Vec<[i16; TAPS]>>,
}

impl Columns {
    pub fn new(input: u32, output: u32) -> Self {
        let covered = |at| shares(input, output, at, 1 << 14);
        let most = (0..output).map(|at| covered(at).len()).max();
        let groups = most.unwrap_or(1).div_ceil(TAPS);
        let mut first = Vec::with_capacity(output as usize);
        let mut weights = vec![vec![[0; TAPS]; output as usize]; groups];
        for at in 0..output {
            first.push(at * input / output);
            for (n, (_, weight)) in covered(at).enumerate() {
                weights[n / TAPS][at as usize][n % TAPS] = weight as i16;
            }
        }
        Self { first, weights }
    }

    /// Every result reads this many samples, beyond the end if need be.
    pub fn taps(&self) -> usize {
        self.weights.len() * TAPS
    }

    /// Shrinks or stretches a line of 128ths to samples.
    pub fn apply(&self, line: &[u16], out: &mut [u8]) {
        let end = self.first.last().map_or(0, |last| *last as usize);
        assert!(end + self.taps() <= line.len() && out.len() == self.first.len());
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx2") {
            return unsafe { self.apply_avx2(line, out) };
        }
        self.apply_plain(line, out, 0);
    }

    #[inline(always)]
    fn apply_plain(&self, line: &[u16], out: &mut [u8], from: usize) {
        for (at, out) in out.iter_mut().enumerate().skip(from) {
            let weights = self.weights.iter().flat_map(|group| &group[at]);
            let products = weights.zip(&line[self.first[at] as usize..]);
            let sum: i32 = products.map(|(w, p)| i32::from(*w) * i32::from(*p)).sum();
            *out = ((sum + ROUND) >> 21) as u8;
        }
    }

    /// Needs a line that is long enough, which `apply` checks.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn apply_avx2(&self, line: &[u16], out: &mut [u8]) {
        use std::arch::x86_64::*;
        let eights = out.as_chunks_mut::<8>().0;
        let done = eights.len() * 8;
        for (first, (n, out)) in
            (self.first.as_chunks::<8>().0.iter()).zip(eights.iter_mut().enumerate())
        {
            let mut sums = [_mm256_setzero_si256(); 2];
            for (group, weights) in self.weights.iter().enumerate() {
                let four = |i: usize| unsafe {
                    let place = first[i] as usize + group * TAPS;
                    line.as_ptr().add(place).cast::<i64>().read_unaligned()
                };
                let samples = [
                    _mm256_set_epi64x(four(3), four(2), four(1), four(0)),
                    _mm256_set_epi64x(four(7), four(6), four(5), four(4)),
                ];
                let weights = weights.as_chunks::<4>().0[2 * n..]
                    .first_chunk::<2>()
                    .unwrap();
                for ((sum, samples), weights) in sums.iter_mut().zip(samples).zip(weights) {
                    let weights = unsafe { _mm256_loadu_si256(weights.as_ptr().cast()) };
                    *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(samples, weights));
                }
            }
            let sums = _mm256_hadd_epi32(sums[0], sums[1]);
            let sums = _mm256_permute4x64_epi64::<0b11011000>(sums);
            let sums = _mm256_srai_epi32::<21>(_mm256_add_epi32(sums, _mm256_set1_epi32(ROUND)));
            let high = _mm256_extracti128_si256::<1>(sums);
            let words = _mm_packs_epi32(_mm256_castsi256_si128(sums), high);
            *out = _mm_cvtsi128_si64(_mm_packus_epi16(words, words)).to_le_bytes();
        }
        self.apply_plain(line, out, done);
    }
}

/// Half of what the products are more than samples: 128 times 16384.
const ROUND: i32 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_the_same_on_every_processor_and_keep_their_brightness() {
        // Larger ones need several groups of neighbours, or only one.
        for (input, output) in [(322, 301), (322, 43), (161, 322), (90, 8), (40, 1)] {
            let row: Vec<u8> = (0..input).map(|n| ((n * n * 89) >> 4) as u8).collect();
            let columns = Columns::new(input, output);
            let mut line = vec![0; input as usize + columns.taps()];
            let mut plain = line.clone();
            let samples = &mut line[..input as usize];
            for weight in [40000, 25535] {
                // The rest of a picture follows a row.
                add_part(samples, &row.repeat(2), weight);
                add_part_plain(&mut plain, &row, weight);
            }
            assert_eq!(line, plain);
            let mut out = vec![0; output as usize];
            let mut expected = out.clone();
            columns.apply(&line, &mut out);
            columns.apply_plain(&line, &mut expected, 0);
            assert_eq!(out, expected, "{input} to {output}");

            let samples = &mut line[..input as usize];
            samples.fill(0);
            add_part(samples, &vec![255; input as usize], 65535);
            columns.apply(&line, &mut out);
            assert!(out.iter().all(|sample| *sample == 255));
        }
    }
}
