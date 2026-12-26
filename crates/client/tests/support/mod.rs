pub fn shared(pixels: &[u8]) -> bool {
    let start = pixels.as_ptr() as usize;
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .lines()
        .any(|line| {
            let mut words = line.split_whitespace();
            let (lo, hi) = words.next().unwrap().split_once('-').unwrap();
            words.next().unwrap().ends_with('s')
                && usize::from_str_radix(lo, 16).unwrap() <= start
                && start + pixels.len() <= usize::from_str_radix(hi, 16).unwrap()
        })
}
