// SPDX-License-Identifier: Apache-2.0
//! The setup header of a Vorbis stream, measured before the decoder reads it (spec F11,
//! D-F11-121).
//!
//! The decoder makes room for what the header's code books state before it looks whether the
//! packet holds them. So each is held here to what is really in the packet, and all of them to a
//! size no encoder comes near. Nothing is decoded and nothing is kept.

/// The most entries of all code books of a stream together. The largest books in use hold a few
/// thousand.
const MOST_ENTRIES: u64 = 1 << 20;
/// The most numbers of all code books of a stream together, unpacked. The format's reference
/// decoder holds each single book to this.
const MOST_VALUES: u64 = 1 << 24;

/// What a setup header begins with: its type, then the format's name.
const SETUP: &[u8] = b"\x05vorbis";

/// Whether `packet` is a setup header the decoder may be given.
pub(crate) fn may_be_read(packet: &[u8]) -> bool {
    packet
        .strip_prefix(SETUP)
        .is_some_and(|content| code_books(content).is_some())
}

/// The setup header's code books, which come first in it. What follows them states no length
/// that is not a few bits wide.
fn code_books(content: &[u8]) -> Option<()> {
    let mut bits = Bits::new(content);
    let books = bits.take(8)? + 1;
    let mut entries_of_all = 0_u64;
    let mut values_of_all = 0_u64;
    for _ in 0..books {
        let (entries, values) = code_book(&mut bits)?;
        entries_of_all += entries;
        values_of_all += values;
        if entries_of_all > MOST_ENTRIES || values_of_all > MOST_VALUES {
            return None;
        }
    }
    Some(())
}

/// One code book: how many entries it has, and how many numbers they unpack to.
fn code_book(bits: &mut Bits<'_>) -> Option<(u64, u64)> {
    const SYNC: u64 = 0x56_43_42;
    if bits.take(24)? != SYNC {
        return None;
    }
    let dimensions = bits.take(16)?;
    let entries = bits.take(24)?;
    if entries > MOST_ENTRIES {
        return None;
    }
    skip_lengths(bits, entries)?;
    let values = match bits.take(4)? {
        0 => 0,
        kind @ (1 | 2) => {
            let values = entries * dimensions;
            if dimensions == 0 || values > MOST_VALUES {
                return None;
            }
            // The smallest value and the step.
            bits.skip(64)?;
            let width = bits.take(4)? + 1;
            // Whether each value is added to the one before.
            bits.skip(1)?;
            let stated = if kind == 1 {
                root(entries, dimensions)
            } else {
                values
            };
            bits.skip(stated * width)?;
            values
        }
        _ => return None,
    };
    Some((entries, values))
}

/// The length of each entry's code word, skipped.
fn skip_lengths(bits: &mut Bits<'_>, entries: u64) -> Option<()> {
    let ordered = bits.take(1)? == 1;
    if ordered {
        // Runs of entries of one length, the next run one bit longer.
        bits.skip(5)?;
        let mut left = entries;
        while left > 0 {
            let run = bits.take(u64::from(left.bit_width()))?;
            left = left.checked_sub(run)?;
        }
        return Some(());
    }
    let sparse = bits.take(1)? == 1;
    if !sparse {
        return bits.skip(entries * 5);
    }
    for _ in 0..entries {
        let used = bits.take(1)? == 1;
        if used {
            bits.skip(5)?;
        }
    }
    Some(())
}

/// The greatest whole number whose `power`-th power is no more than `of`.
fn root(of: u64, power: u64) -> u64 {
    let reaches = |base: u64| {
        let mut product = 1_u64;
        for _ in 0..power {
            product = product.saturating_mul(base);
            if product > of {
                return false;
            }
        }
        true
    };
    if of == 0 {
        return 0;
    }
    // Two to the 24th is past every count of entries: more factors than that leave only one.
    if power > 24 {
        return 1;
    }
    let (mut low, mut high) = (1, of);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if reaches(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

/// The bits of a packet, the lowest of each byte first, as the format packs them.
struct Bits<'a> {
    bytes: &'a [u8],
    at: u64,
}

impl<'a> Bits<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Passes over `count` bits, or `None` where the packet ends before.
    fn skip(&mut self, count: u64) -> Option<()> {
        let end = self.at.checked_add(count)?;
        if end > self.bytes.len() as u64 * 8 {
            return None;
        }
        self.at = end;
        Some(())
    }

    /// The next `count` bits as a number, 24 at most.
    fn take(&mut self, count: u64) -> Option<u64> {
        let from = self.at;
        self.skip(count)?;
        let mut number = 0;
        for place in 0..count {
            let at = from + place;
            let byte = self.bytes.get(usize::try_from(at / 8).ok()?)?;
            let bit = u64::from(byte >> (at % 8)) & 1;
            number |= bit << place;
        }
        Some(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers of a stated width, packed as the format packs them.
    #[derive(Default)]
    struct Packed {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Packed {
        fn put(mut self, number: u64, width: usize) -> Self {
            for place in 0..width {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let bit = u8::from((number >> place) & 1 == 1);
                let last = self.bytes.len() - 1;
                self.bytes[last] |= bit << (self.bits % 8);
                self.bits += 1;
            }
            self
        }

        /// A book whose entries all have one length, stated in a few bits.
        fn book(self, dimensions: u64, entries: u64) -> Self {
            let run_width = (64 - entries.leading_zeros()) as usize;
            self.put(0x56_43_42, 24)
                .put(dimensions, 16)
                .put(entries, 24)
                .put(1, 1)
                .put(15, 5)
                .put(entries, run_width)
        }

        fn setup(self) -> Vec<u8> {
            [SETUP, &self.bytes].concat()
        }
    }

    #[test]
    fn the_code_books_are_held_to_a_size_no_encoder_comes_near() {
        let one = |dimensions, entries| Packed::default().put(0, 8).book(dimensions, entries);
        // No table of values: the entries alone count.
        assert!(may_be_read(&one(8, 6_561).put(0, 4).setup()));
        assert!(may_be_read(&one(u64::from(u16::MAX), 2).put(0, 4).setup()));
        assert!(!may_be_read(&one(1, MOST_ENTRIES + 1).put(0, 4).setup()));
        // A lattice: the entries unpack to a number per dimension.
        let lattice = |dimensions, entries| {
            let sides = usize::try_from(root(entries, dimensions)).unwrap();
            one(dimensions, entries)
                .put(1, 4)
                .put(0, 64)
                .put(0, 4)
                .put(0, 1)
                .put(0, sides)
                .setup()
        };
        assert!(may_be_read(&lattice(8, 6_561)));
        assert!(!may_be_read(&lattice(u64::from(u16::MAX), 1 << 20)));
        // The bound is of all books together.
        let mut both = Packed::default().put(1, 8);
        for _ in 0..2 {
            both = both.book(1, MOST_ENTRIES / 2 + 1).put(0, 4);
        }
        assert!(!may_be_read(&both.setup()));
    }

    #[test]
    fn a_setup_header_cut_short_or_not_one_is_not_read() {
        let whole = Packed::default().put(0, 8).book(8, 6_561).put(0, 4);
        let packet = whole.setup();
        assert!(may_be_read(&packet));
        for length in SETUP.len()..packet.len() - 1 {
            assert!(!may_be_read(&packet[..length]), "{length} bytes");
        }
        let no_sync = [SETUP, &[0; 32]].concat();
        assert!(!may_be_read(&no_sync));
        // The other packets of a stream are none.
        for other in [
            b"".as_slice(),
            b"\x01vorbis",
            b"\x03vorbis",
            b"\x00\xFF\xFF",
        ] {
            assert!(!may_be_read(other));
        }
    }

    #[test]
    fn a_root_is_the_greatest_whole_one() {
        for (of, power, expected) in [
            (6_561, 8, 3),
            (6_560, 8, 2),
            (1_024, 10, 2),
            (1_023, 10, 1),
            (1 << 20, 1, 1 << 20),
            (1 << 20, 2, 1 << 10),
            (5, 60_000, 1),
            (0, 3, 0),
            (1, 1, 1),
        ] {
            assert_eq!(root(of, power), expected, "{of} by {power}");
        }
    }
}
