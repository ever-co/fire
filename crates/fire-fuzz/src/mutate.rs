// SPDX-License-Identifier: Apache-2.0
//! Deterministic mutations (spec F20, D-F20-14): the same seed gives the same inputs on every
//! machine, so a failure is found again by its seed as well as by its saved input.

use crate::MAX_INPUT;

/// A small generator of our own (SplitMix64): no dependency, and the same numbers everywhere.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator that starts from `seed`.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next number.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..bound`; 0 when `bound` is 0.
    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        usize::try_from(self.next_u64() % (bound as u64)).unwrap_or(0)
    }
}

/// Values that make length and count fields interesting.
const INTERESTING: [u64; 12] = [
    0,
    1,
    0x7f,
    0x80,
    0xff,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0x7fff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    1 << 40,
];

/// One to four mutations of `base`, the other seeds at hand for a splice.
pub fn mutate(rng: &mut Rng, base: &[u8], seeds: &[Vec<u8>]) -> Vec<u8> {
    let mut input = base.to_vec();
    for _ in 0..=rng.below(4) {
        step(rng, &mut input, seeds);
        input.truncate(MAX_INPUT);
    }
    input
}

fn step(rng: &mut Rng, input: &mut Vec<u8>, seeds: &[Vec<u8>]) {
    let length = input.len();
    match rng.below(10) {
        // A bit flipped.
        0 if length > 0 => {
            let at = rng.below(length);
            input[at] ^= 1 << rng.below(8);
        }
        // A byte set to an edge value.
        1 if length > 0 => {
            let at = rng.below(length);
            input[at] = [0, 0x7f, 0x80, 0xff, b'\n', b'"', b'{', b'%'][rng.below(8)];
        }
        // Cut short.
        2 => input.truncate(rng.below(length + 1)),
        // A range taken out.
        3 if length > 1 => {
            let start = rng.below(length);
            let end = start + rng.below(length - start) + 1;
            input.drain(start..end.min(length));
        }
        // Random bytes put in.
        4 => {
            let at = rng.below(length + 1);
            let count = rng.below(16) + 1;
            let fresh: Vec<u8> = (0..count).map(|_| (rng.next_u64() & 0xff) as u8).collect();
            input.splice(at..at, fresh);
        }
        // A piece of the input repeated, a few times or very many.
        5 if length > 0 => {
            let start = rng.below(length);
            let piece = input[start..(start + rng.below(16) + 1).min(length)].to_vec();
            let times = if rng.below(4) == 0 {
                4096
            } else {
                rng.below(8) + 1
            };
            let at = rng.below(length + 1);
            let repeated: Vec<u8> = piece
                .iter()
                .copied()
                .cycle()
                .take(piece.len() * times)
                .collect();
            input.splice(at..at, repeated);
        }
        // A 1, 2, 4 or 8 byte little- or big-endian integer overwritten with an edge value.
        6 if length > 0 => {
            let width = [1, 2, 4, 8][rng.below(4)];
            let value = INTERESTING[rng.below(INTERESTING.len())];
            let bytes = if rng.below(2) == 0 {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            let at = rng.below(length);
            for (offset, byte) in bytes.iter().take(width).enumerate() {
                if let Some(slot) = input.get_mut(at + offset) {
                    *slot = *byte;
                }
            }
        }
        // Spliced with another seed: a head of this one, a tail of that one.
        7 if !seeds.is_empty() => {
            let other = &seeds[rng.below(seeds.len())];
            let cut = rng.below(length + 1);
            let from = rng.below(other.len() + 1);
            input.truncate(cut);
            input.extend_from_slice(&other[from..]);
        }
        // A decimal number in the text made huge or negative.
        8 if length > 0 => {
            let at = rng.below(length);
            if let Some(start) = input[at..]
                .iter()
                .position(u8::is_ascii_digit)
                .map(|p| p + at)
            {
                let end = input[start..]
                    .iter()
                    .position(|byte| !byte.is_ascii_digit())
                    .map_or(input.len(), |p| p + start);
                let replacement: &[u8] = match rng.below(4) {
                    0 => b"18446744073709551616",
                    1 => b"-1",
                    2 => b"99999999999999999999999999999999",
                    _ => b"0",
                };
                input.splice(start..end, replacement.iter().copied());
            }
        }
        // Two bytes swapped.
        _ if length > 1 => {
            let a = rng.below(length);
            let b = rng.below(length);
            input.swap(a, b);
        }
        _ => input.push((rng.next_u64() & 0xff) as u8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_inputs() {
        let seeds = vec![b"GGUF\x03\x00\x00\x00".to_vec(), b"{\"a\": 12}".to_vec()];
        let walk = |seed| {
            let mut rng = Rng::new(seed);
            (0..200)
                .map(|_| mutate(&mut rng, &seeds[0], &seeds))
                .collect::<Vec<_>>()
        };
        assert_eq!(walk(7), walk(7));
        assert_ne!(walk(7), walk(8));
        assert!(walk(7).iter().all(|input| input.len() <= MAX_INPUT));
    }
}
