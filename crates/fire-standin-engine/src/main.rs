// SPDX-License-Identifier: Apache-2.0
//! The stand-in engine's program. Everything it does is in the library, so that the tests of
//! the library and the program are the same code.

use std::process::ExitCode;

fn main() -> ExitCode {
    // An argument that is not text is still an argument: it is kept, with what cannot be
    // shown replaced, rather than stopping the program.
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    fire_standin_engine::run(&arguments)
}
