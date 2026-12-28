// SPDX-License-Identifier: Apache-2.0
//! Licence headers (spec F20, D-F20-18): every source file begins with
//! `SPDX-License-Identifier: Apache-2.0` in its language's comment form, after a first line
//! that must stay first.
//!
//! Which files are source files is decided by the extension (D-F20-28): Rust, TypeScript and
//! TSX, JavaScript, shell, PowerShell, Python and CSS. Generated files carry their generator's
//! notice instead and are listed in [`GENERATED`]. `cargo xtask headers` lists the files
//! without one; `--fix` gives them one; RC-8 of `release-check` and a test fail on any.

use crate::checkout::Checkout;

/// The identifier every header carries.
pub(crate) const SPDX: &str = "SPDX-License-Identifier: Apache-2.0";

/// Files that are made by a program and carry its notice instead, each with which program.
pub(crate) const GENERATED: &[(&str, &str)] = &[
    (
        ".gen.",
        "written by apps/web/scripts/generate-api.ts from the OpenAPI document",
    ),
    (
        "crates/fire-server/web/",
        "the page as built by apps/web (`pnpm embed`), compiled into fire",
    ),
];

/// How a language writes a one-line comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// `// …`
    Slash,
    /// `# …`
    Hash,
    /// `/* … */`
    Block,
}

impl Style {
    /// The header line in this style.
    pub(crate) fn line(self) -> String {
        match self {
            Self::Slash => format!("// {SPDX}"),
            Self::Hash => format!("# {SPDX}"),
            Self::Block => format!("/* {SPDX} */"),
        }
    }
}

/// The style of a file that needs a header, or `None` when it needs none.
pub(crate) fn style_of(path: &str) -> Option<Style> {
    if GENERATED.iter().any(|(part, _)| path.contains(part)) {
        return None;
    }
    let extension = path.rsplit_once('.').map(|(_, extension)| extension)?;
    match extension {
        "rs" | "ts" | "tsx" | "mts" | "cts" | "js" | "mjs" | "cjs" => Some(Style::Slash),
        "sh" | "ps1" | "psm1" | "py" => Some(Style::Hash),
        "css" => Some(Style::Block),
        _ => None,
    }
}

/// Whether a first line has to stay first: a `#!` line (not a Rust `#![…]` attribute), an
/// `<?xml` declaration or a CSS `@charset`.
fn stays_first(line: &str) -> bool {
    (line.starts_with("#!") && !line.starts_with("#!["))
        || line.starts_with("<?xml")
        || line.starts_with("@charset")
}

const BOM: char = '\u{feff}';

/// Whether `text` begins with its header: on the first line, or on the second after a line
/// that has to stay first. A byte-order mark is not a line.
pub(crate) fn has_header(text: &str, style: Style) -> bool {
    let header = style.line();
    let text = text.strip_prefix(BOM).unwrap_or(text);
    let mut lines = text.lines();
    match lines.next() {
        Some(first) if first.trim_end() == header => true,
        Some(first) if stays_first(first) => lines
            .next()
            .is_some_and(|second| second.trim_end() == header),
        _ => false,
    }
}

/// `text` with its header added where it belongs. Text that has it already is returned as it
/// is.
pub(crate) fn with_header(text: &str, style: Style) -> String {
    if has_header(text, style) {
        return text.to_owned();
    }
    let header = style.line();
    let (bom, body) = match text.strip_prefix(BOM) {
        Some(body) => (BOM.to_string(), body),
        None => (String::new(), text),
    };
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let first_end = body.find('\n').map_or(body.len(), |end| end + 1);
    let first = &body[..first_end];
    if stays_first(first.trim_end()) {
        let first = if first.ends_with('\n') {
            first.to_owned()
        } else {
            format!("{first}{newline}")
        };
        format!("{bom}{first}{header}{newline}{}", &body[first_end..])
    } else {
        format!("{bom}{header}{newline}{body}")
    }
}

/// The tracked source files without their header, sorted.
pub(crate) fn missing(checkout: &Checkout) -> Result<Vec<String>, String> {
    let mut missing = Vec::new();
    for path in checkout.tracked()? {
        let Some(style) = style_of(&path) else {
            continue;
        };
        // A file git tracks that is not on disk (deleted, not yet committed) has nothing to
        // check; a file that is not text is not a source file.
        let Some(text) = checkout.text(&path) else {
            continue;
        };
        if !has_header(&text, style) {
            missing.push(path);
        }
    }
    Ok(missing)
}

/// Gives every tracked source file without one its header; returns the files changed.
pub(crate) fn fix(checkout: &Checkout) -> Result<Vec<String>, String> {
    let missing = missing(checkout)?;
    for path in &missing {
        let Some(style) = style_of(path) else {
            continue;
        };
        let Some(text) = checkout.text(path) else {
            continue;
        };
        let file = checkout.path(path);
        std::fs::write(&file, with_header(&text, style))
            .map_err(|error| format!("cannot write {}: {error}", file.display()))?;
    }
    Ok(missing)
}

/// `cargo xtask headers [--fix]`.
pub(crate) fn command(args: &[String]) -> Result<String, String> {
    let fix_them = match args {
        [] => false,
        [flag] if flag == "--fix" => true,
        _ => return Err("usage: cargo xtask headers [--fix]".to_owned()),
    };
    let checkout = Checkout::new(crate::checkout::workspace());
    if fix_them {
        let fixed = fix(&checkout)?;
        return Ok(format!("gave {} files their licence header", fixed.len()));
    }
    let missing = missing(&checkout)?;
    if missing.is_empty() {
        return Ok("every source file carries its licence header".to_owned());
    }
    Err(format!(
        "{} source files have no licence header (run `cargo xtask headers --fix`):\n{}",
        missing.len(),
        missing.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::fixture;

    #[test]
    fn each_language_gets_its_comment_form() {
        assert_eq!(style_of("crates/a/src/lib.rs"), Some(Style::Slash));
        assert_eq!(style_of("apps/web/src/App.tsx"), Some(Style::Slash));
        assert_eq!(style_of("apps/docs/babel.config.js"), Some(Style::Slash));
        assert_eq!(style_of("scripts/demo-m8.sh"), Some(Style::Hash));
        assert_eq!(style_of("scripts/demo-m8.ps1"), Some(Style::Hash));
        assert_eq!(
            style_of("apps/web/src/shared/styles.css"),
            Some(Style::Block)
        );
        assert_eq!(style_of("README.md"), None);
        assert_eq!(style_of("Cargo.toml"), None);
        assert_eq!(style_of("Makefile"), None);
        // Generated files carry their generator's notice instead.
        assert_eq!(style_of("apps/web/src/shared/api/fire-v1.gen.ts"), None);
        assert_eq!(style_of("crates/fire-server/web/assets/index-abc.js"), None);
    }

    #[test]
    fn the_header_goes_first_or_after_the_line_that_stays_first() {
        let rust = "//! A module.\n\nfn main() {}\n";
        let fixed = with_header(rust, Style::Slash);
        assert_eq!(fixed, format!("// {SPDX}\n{rust}"));
        assert!(has_header(&fixed, Style::Slash));
        // Idempotent.
        assert_eq!(with_header(&fixed, Style::Slash), fixed);

        // A Rust inner attribute is not a `#!` line.
        let attribute = "#![allow(dead_code)]\nfn f() {}\n";
        assert_eq!(
            with_header(attribute, Style::Slash),
            format!("// {SPDX}\n{attribute}")
        );

        let shell = "#!/usr/bin/env bash\nset -eu\n";
        let fixed = with_header(shell, Style::Hash);
        assert_eq!(fixed, format!("#!/usr/bin/env bash\n# {SPDX}\nset -eu\n"));
        assert!(has_header(&fixed, Style::Hash));

        // A byte-order mark stays the first thing in the file.
        let bom = "\u{feff}Write-Host hi\r\n";
        let fixed = with_header(bom, Style::Hash);
        assert_eq!(fixed, format!("\u{feff}# {SPDX}\r\nWrite-Host hi\r\n"));
        assert!(has_header(&fixed, Style::Hash));

        let css = ":root { color: red; }\n";
        assert_eq!(
            with_header(css, Style::Block),
            format!("/* {SPDX} */\n{css}")
        );
        assert_eq!(with_header("", Style::Slash), format!("// {SPDX}\n"));
    }

    #[test]
    fn a_header_lower_down_or_in_another_form_is_not_the_header() {
        assert!(!has_header(
            &format!("fn a() {{}}\n// {SPDX}\n"),
            Style::Slash
        ));
        assert!(!has_header(&format!("# {SPDX}\n"), Style::Slash));
        assert!(!has_header(
            "// SPDX-License-Identifier: MIT\n",
            Style::Slash
        ));
    }

    #[test]
    fn a_fixture_file_without_it_fails_the_check_and_fix_gives_it_one() {
        // A-F20-15.
        let dir = fixture::repository();
        fixture::commit(
            dir.path(),
            &[
                ("src/with.rs", &format!("// {SPDX}\nfn a() {{}}\n")),
                ("src/without.rs", "fn b() {}\n"),
                ("run.sh", "#!/bin/sh\necho hi\n"),
                ("api/types.gen.ts", "export type A = 1;\n"),
                ("notes.md", "# Notes\n"),
            ],
            "fixture",
        );
        let checkout = Checkout::new(dir.path());
        assert_eq!(missing(&checkout).unwrap(), ["run.sh", "src/without.rs"]);
        assert_eq!(fix(&checkout).unwrap(), ["run.sh", "src/without.rs"]);
        assert_eq!(missing(&checkout).unwrap(), Vec::<String>::new());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("run.sh")).unwrap(),
            format!("#!/bin/sh\n# {SPDX}\necho hi\n")
        );
    }

    #[test]
    fn every_tracked_source_file_carries_its_header() {
        // RC-8 as a test (D-F20-18, D-F20-30): a file added without its header fails here, on
        // every change. `cargo xtask headers --fix` gives it one. A source archive has nothing
        // git tracks, and nothing to check.
        let checkout = Checkout::new(crate::checkout::workspace());
        if checkout.tracked().is_err() {
            return;
        }
        assert_eq!(
            missing(&checkout).unwrap(),
            Vec::<String>::new(),
            "run `cargo xtask headers --fix`"
        );
    }
}
