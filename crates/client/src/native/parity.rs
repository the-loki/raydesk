//! Parity that replaces lost fragments: with as many parity rows as there are lost fragments, all
//! of them come back, whichever they are (Reed-Solomon code on a Cauchy matrix).

use crate::codec::simd::vectorized;

/// Fragments that one group of parity rows protects.
pub(crate) const GROUP: usize = 64;

/// So many rows that only one picture in 100 000 loses more than that, if packets get lost at
/// random. The part that gets lost is at most a half.
pub(crate) fn rows_for(fragments: usize, loss: f64) -> usize {
    let most = 2 + fragments / 4;
    let suffice = |&rows: &usize| {
        let packets = fragments + rows;
        // The chance to lose none, and then each time one more.
        let mut chance = (1. - loss).powi(packets as i32);
        let mut covered = chance;
        for lost in 0..rows {
            chance *= (packets - lost) as f64 / (lost + 1) as f64 * loss / (1. - loss);
            covered += chance;
        }
        1. - covered < 1e-5
    };
    (1..most).find(suffice).unwrap_or(most)
}

vectorized! {
    /// Adds the product of a factor and every byte of `data` to `sum`, in the field of 256 elements
    /// with the polynomial 0x11b.
    fn add_product(sum: &mut [u8], factor: u8, data: &[u8]) {
        for (sum, &byte) in sum.iter_mut().zip(data) {
            let mut double = byte;
            for bit in 0..8 {
                *sum ^= double & 0u8.wrapping_sub((factor >> bit) & 1);
                double = (double << 1) ^ (0x1b & 0u8.wrapping_sub(double >> 7));
            }
        }
    }
}

const fn product(a: u8, b: u8) -> u8 {
    let (mut sum, mut double, mut bit) = (0, b, 0);
    while bit < 8 {
        sum ^= double * ((a >> bit) & 1);
        double = (double << 1) ^ (0x1b * (double >> 7));
        bit += 1;
    }
    sum
}

const INVERSES: [u8; 256] = {
    // Every element but zero is a power of 3, and the 255th power is 1.
    let mut powers = [1; 256];
    let mut n = 1;
    while n < 256 {
        powers[n] = product(3, powers[n - 1]);
        n += 1;
    }
    let mut inverses = [0; 256];
    n = 0;
    while n < 256 {
        inverses[powers[n] as usize] = powers[255 - n];
        n += 1;
    }
    inverses
};

/// The element of the matrix. Every square part of such a matrix can be inverted, as long as rows
/// and columns together stay below 256.
fn factor(row: u8, column: usize) -> u8 {
    INVERSES[usize::from(255 - row) ^ column]
}

/// Parity rows for some fragments. Short fragments count as filled up with zeros.
pub(crate) fn protect(fragments: &[&[u8]], rows: usize) -> Vec<Vec<u8>> {
    let length = fragments.iter().map(|part| part.len()).max().unwrap_or(0);
    let row = |row| {
        let mut sum = vec![0; length];
        for (column, part) in fragments.iter().enumerate() {
            add_product(&mut sum, factor(row, column), part);
        }
        sum
    };
    (0..rows as u8).map(row).collect()
}

/// The missing fragments in their order, filled up with zeros. None if the rows do not suffice.
/// All rows have the same length, and no fragment is longer.
pub(crate) fn recover(fragments: &[Option<&[u8]>], rows: &[(u8, &[u8])]) -> Option<Vec<Vec<u8>>> {
    let missing: Vec<usize> = (0..fragments.len())
        .filter(|&column| fragments[column].is_none())
        .collect();
    let rows = rows.get(..missing.len())?;
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut matrix: Vec<Vec<u8>> = Vec::new();
    for &(row, parity) in rows {
        let mut sum = parity.to_vec();
        for (column, part) in fragments.iter().enumerate() {
            if let Some(part) = part {
                add_product(&mut sum, factor(row, column), part);
            }
        }
        parts.push(sum);
        matrix.push(missing.iter().map(|&column| factor(row, column)).collect());
    }
    // What is left in each row is a sum of missing fragments only. Solve for them.
    for step in 0..rows.len() {
        let scale = INVERSES[usize::from(matrix[step][step])];
        for line in [&mut matrix[step], &mut parts[step]] {
            let unscaled = std::mem::replace(line, vec![0; line.len()]);
            add_product(line, scale, &unscaled);
        }
        for other in (0..rows.len()).filter(|&other| other != step) {
            let times = matrix[other][step];
            for lines in [&mut matrix, &mut parts] {
                let [line, solved] = lines.get_disjoint_mut([other, step]).unwrap();
                add_product(line, times, solved);
            }
        }
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::simd::noise;

    #[test]
    fn products_and_inverses_are_those_of_the_field() {
        // Products that are known from the encryption AES, which uses the same field.
        for (a, b, expected) in [(0x57, 0x83, 0xc1), (0x57, 0x13, 0xfe), (0x53, 0xca, 0x01)] {
            assert_eq!(product(a, b), expected);
        }
        assert!((1..=255).all(|a| product(a, INVERSES[usize::from(a)]) == 1));
        // Longer than a vector, and not a multiple of its length.
        let data = noise(77);
        let mut sum = vec![0; 77];
        add_product(&mut sum, 0x83, &data);
        let single: Vec<u8> = data.iter().map(|&byte| product(0x83, byte)).collect();
        assert_eq!(sum, single);
    }

    #[test]
    fn more_losses_and_more_fragments_take_more_rows() {
        // Calculated by hand from binomial coefficients.
        for (fragments, loss, rows) in [
            (1, 0.0002, 1),
            (64, 0.0002, 2),
            (16, 0.002, 2),
            (16, 0.01, 4),
            (64, 0.01, 6),
            (16, 0.5, 6),
        ] {
            assert_eq!(rows_for(fragments, loss), rows, "{fragments} {loss}");
        }
    }

    #[test]
    fn as_many_fragments_come_back_as_there_are_rows() {
        let data = noise(GROUP * 100);
        for count in [1, 2, 9, GROUP] {
            let mut fragments: Vec<&[u8]> = data.chunks(100).take(count).collect();
            fragments[count - 1] = &fragments[count - 1][..33];
            let rows = protect(&fragments, 2 + count / 8);
            // Losses together, spread out and at the end, and any of the rows.
            for (from, stride) in [(0, 1), (1, 7), (count - 1, 1)] {
                let mut left: Vec<_> = fragments.iter().copied().map(Some).collect();
                let lost: Vec<_> = (from..count).step_by(stride).take(rows.len() - 1).collect();
                lost.iter().for_each(|&at| left[at] = None);
                let rows: Vec<_> = (0..).zip(rows.iter().map(Vec::as_slice)).skip(1).collect();
                let back = recover(&left, &rows).unwrap();
                assert_eq!(back.len(), lost.len());
                for (back, at) in back.iter().zip(lost) {
                    let (part, filling) = back.split_at(fragments[at].len());
                    assert_eq!(part, fragments[at]);
                    assert!(filling.iter().all(|&byte| byte == 0));
                }
            }
            if count > rows.len() {
                let mut left: Vec<_> = fragments.iter().copied().map(Some).collect();
                left[..=rows.len()].fill(None);
                let rows: Vec<_> = (0..).zip(rows.iter().map(Vec::as_slice)).collect();
                assert!(recover(&left, &rows).is_none());
            }
        }
    }
}
