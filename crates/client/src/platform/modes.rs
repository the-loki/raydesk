//! Which resolutions of a monitor can be chosen.
use crate::codec::frame_len;
use std::cmp::Reverse;

/// Smaller screens are of no use, and some programs cannot show their buttons on them.
const LEAST: (u32, u32) = (800, 600);

/// The fastest mode of each size that can be shown and sent, the largest size first.
pub(super) fn choices<M>(
    modes: impl Iterator<Item = M>,
    size: impl Fn(&M) -> (u32, u32),
    refresh: impl Fn(&M) -> u32,
) -> Vec<M> {
    let mut modes: Vec<M> = modes
        .filter(|mode| {
            let (width, height) = size(mode);
            width >= LEAST.0
                && height >= LEAST.1
                && width.is_multiple_of(2)
                && height.is_multiple_of(2)
                && frame_len(width, height).is_ok()
        })
        .collect();
    modes.sort_by_key(|mode| {
        let (width, height) = size(mode);
        Reverse((width * height, width, refresh(mode)))
    });
    modes.dedup_by_key(|mode| size(mode));
    modes
}

#[test]
fn each_size_is_offered_once_with_its_fastest_mode_and_the_largest_first() {
    let modes = [
        (1024, 768, 60),
        (1920, 1080, 60),
        (1920, 1080, 144),
        (1366, 769, 60),
        (1367, 768, 60),
        (640, 480, 60),
        (800, 500, 60),
        (7680, 4320, 60),
        (800, 600, 75),
        (1920, 1080, 120),
        (1440, 900, 60),
        (1600, 810, 60),
    ];
    let chosen = choices(
        modes.into_iter(),
        |&(width, height, _)| (width, height),
        |mode| mode.2,
    );
    assert_eq!(
        chosen,
        [
            (1920, 1080, 144),
            (1600, 810, 60),
            (1440, 900, 60),
            (1024, 768, 60),
            (800, 600, 75),
        ]
    );
}
