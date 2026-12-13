//! The fixed generator the crate's fuzz tests share (#643).
//!
//! No dependency: SplitMix64 straight from the algorithm, seeded from a fixed list. Every test
//! names its seeds and its case count, and no verdict is read off a clock.

/// The seeds every fuzz test runs. Fixed, so a break replays from the seed its failure prints.
pub const SEEDS: [u64; 4] = [0x0643_0001, 0x0643_0002, 0x0643_0003, 0x0643_0004];

/// SplitMix64 (Steele, Lea and Flood): a fixed algorithm, so a seed gives the same bytes on
/// every platform and every run.
pub struct Rng(u64);

impl Rng {
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (`n` must not be zero).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// `len` bytes from fresh draws.
    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next_u64() & 0xFF) as u8).collect()
    }

    /// A length to try: the boundaries a byte decoder cares about most of the time, otherwise
    /// anything up to 4 KiB.
    pub fn len(&mut self) -> usize {
        const BOUNDS: [usize; 23] =
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 11, 13, 16, 17, 18, 52, 59, 63, 64, 65, 128, 255, 1024, 4096];
        if self.below(3) == 0 {
            return BOUNDS[self.below(BOUNDS.len())];
        }
        self.below(4096)
    }
}

/// Runs one case with the input handed to it; a panic is reported with the seed and the input,
/// so the case replays.
pub fn probe(seed: u64, input: &[u8], case: impl FnOnce(&[u8])) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(input))) {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no text".into());
        panic!(
            "fuzz case panicked: seed {seed:#x}, {} bytes: {message}\ninput: {}",
            input.len(),
            hex(input)
        );
    }
}

/// [`probe`] with the case index: a failure names the seed and the case, so the replay is exact
/// even when a test runs many cases from one seed. The index counts from 0 in the calling test.
pub fn probe_case(seed: u64, case: usize, input: &[u8], f: impl FnOnce(&[u8])) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(input))) {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no text".into());
        panic!(
            "fuzz case panicked: seed {seed:#x}, case {case}, {} bytes: {message}\ninput: {}",
            input.len(),
            hex(input)
        );
    }
}

/// The input as hex, bounded so a long case does not print megabytes.
pub fn hex(bytes: &[u8]) -> String {
    let shown: Vec<String> = bytes.iter().take(256).map(|b| format!("{b:02x}")).collect();
    if bytes.len() > 256 {
        format!("{} ... ({} bytes)", shown.join(" "), bytes.len())
    } else {
        shown.join(" ")
    }
}

/// Calls `f` on every truncation of `base`, every single-bit flip, and every byte replaced by
/// 0x00, 0x7f, 0x80 or 0xff. `base` itself is passed first.
pub fn variants(base: &[u8], f: &mut impl FnMut(&[u8])) {
    f(base);
    for len in 0..base.len() {
        f(&base[..len]);
    }
    for at in 0..base.len() {
        for bit in 0..8 {
            let mut v = base.to_vec();
            v[at] ^= 1 << bit;
            f(&v);
        }
        for byte in [0x00, 0x7f, 0x80, 0xff] {
            let mut v = base.to_vec();
            v[at] = byte;
            f(&v);
        }
    }
}
