//! Loops over whole pictures. The compiler turns them into vector instructions.

/// Defines a function that is compiled a second time for AVX2. That one runs where the processor
/// has it. Functions that the body calls take part when they are always inlined.
macro_rules! vectorized {
    (
        $(#[$note:meta])*
        $vis:vis fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $body:block
    ) => {
        $(#[$note])*
        $vis fn $name($($arg: $kind),*) {
            #[inline(always)]
            fn plain($($arg: $kind),*) $body

            #[cfg(target_arch = "x86_64")]
            if std::is_x86_feature_detected!("avx2") {
                #[target_feature(enable = "avx2")]
                fn wide($($arg: $kind),*) {
                    plain($($arg),*)
                }
                return unsafe { wide($($arg),*) };
            }
            plain($($arg),*)
        }
    };
}
pub(crate) use vectorized;

/// The part that 65536ths are of a number.
#[inline(always)]
pub(super) fn part(number: u16, of: u16) -> u16 {
    ((u32::from(number) * u32::from(of)) >> 16) as u16
}

vectorized! {
    /// Turns RGBA into BGRA, and back.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn swap_red_and_blue(pixels: &mut [u8]) {
        for p in pixels.as_chunks_mut::<4>().0 {
            *p = [p[2], p[1], p[0], p[3]];
        }
    }
}

vectorized! {
    /// Writes opaque pixels of four bytes from those of three.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn add_alpha(pixels: &[u8], out: &mut [u8]) {
        for (p, out) in pixels.as_chunks::<3>().0.iter().zip(out.as_chunks_mut::<4>().0) {
            *out = [p[0], p[1], p[2], 255];
        }
    }
}

vectorized! {
    /// Writes the first and the second bytes of pairs to a place of their own.
    pub(crate) fn split_pairs(pairs: &[u8], first: &mut [u8], second: &mut [u8]) {
        let pairs = pairs.as_chunks::<2>().0;
        for ((&[a, b], first), second) in pairs.iter().zip(first).zip(second) {
            *first = a;
            *second = b;
        }
    }
}

/// Samples without any order, the same each time.
#[cfg(test)]
pub(crate) fn noise(len: usize) -> Vec<u8> {
    let mut seed = 7u32;
    let next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    std::iter::repeat_with(next).take(len).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_of_other_layouts_become_bgra_up_to_the_last_one() {
        // Longer than a vector, and not a multiple of its length.
        for count in [1, 7, 37] {
            let rgb: Vec<u8> = (0..count * 3).map(|n| n as u8).collect();
            let mut pixels = vec![0; count * 4];
            add_alpha(&rgb, &mut pixels);
            swap_red_and_blue(&mut pixels);
            for (n, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let n = n as u8 * 3;
                assert_eq!(*pixel, [n + 2, n + 1, n, 255]);
            }
        }
    }
}
