// SPDX-License-Identifier: Apache-2.0
//! Figures and names for a sentence a person reads.
//!
//! A reason's code is for a program; its sentence is for the user, and a user does not read
//! byte counts or device keys. Nothing here changes a number that is compared or planned with:
//! these are renderings only.

use fire_types::RAM_DEVICE;

/// The bytes in a gibibyte.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// A byte count as gibibytes, to two places.
pub(crate) fn gib(bytes: u64) -> String {
    // A rendering to two decimal places: the precision a double loses on a byte count is far
    // below what is shown.
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / BYTES_PER_GIB;
    format!("{gib:.2} GiB")
}

/// A device as a person would call it: main memory by its name, a card by its id.
pub(crate) fn place(device: &str) -> &str {
    if device == RAM_DEVICE {
        "main memory"
    } else {
        device
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_count_reads_as_gibibytes_and_main_memory_by_its_name() {
        assert_eq!(gib(0), "0.00 GiB");
        assert_eq!(gib(1_073_741_824), "1.00 GiB");
        assert_eq!(gib(1_610_612_736), "1.50 GiB");
        assert_eq!(place(RAM_DEVICE), "main memory");
        assert_eq!(place("gpu:pci:0000:01:00.0"), "gpu:pci:0000:01:00.0");
    }
}
