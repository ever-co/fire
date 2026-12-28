// SPDX-License-Identifier: Apache-2.0
//! Tells the probe whether its measuring loops were compiled with the optimiser on.
//!
//! The quick measurements are ordinary Rust loops (spec F02, D-F02-24). With the optimiser off
//! they time the build and not the machine: on the build machine memory bandwidth read three to
//! four times low. The workspace therefore optimises this crate in every profile, and this script
//! is what lets the probe say so truthfully when somebody builds it another way: it sets one
//! flag from the optimisation level this very build was given, which is the only place that
//! knows it. Whether debug assertions are on says nothing about it.

#![allow(clippy::print_stdout)]

use std::env;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(fire_probe_unoptimised)");
    // Cargo gives a build script the level its package is compiled at: 0, 1, 2, 3, s or z.
    if env::var("OPT_LEVEL").as_deref() == Ok("0") {
        println!("cargo::rustc-cfg=fire_probe_unoptimised");
    }
}
