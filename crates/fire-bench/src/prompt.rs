// SPDX-License-Identifier: Apache-2.0
//! How much of the profile's prompt file is sent (spec F06, D-F06-33 decision 1, D-F06-35).
//!
//! Fire counts no token. Where a profile asks for a prompt of a stated number of tokens,
//! the release's own estimator may choose **how much of the file to send** — and nothing
//! else: what a record states as a token count is what the engine reported.

/// The release's estimator of tokens: so many characters to a token. The figure is the
/// release's, read from the name it gives its estimator; there is none in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimator {
    chars_per_token: u64,
}

impl Estimator {
    /// The estimator a release names, when the name is of the one form this build reads:
    /// a prefix, then how many characters make a token. `None`: the release names another
    /// kind, and then nothing is estimated — the whole file is sent.
    pub fn named(name: &str) -> Option<Self> {
        let chars_per_token = name.strip_prefix(Self::PREFIX)?.parse().ok()?;
        (chars_per_token > 0).then_some(Self { chars_per_token })
    }

    /// What stands before the figure in the name of an estimator of this kind.
    const PREFIX: &'static str = "chars-div-";

    /// How many characters stand for `tokens` tokens.
    const fn chars_for(self, tokens: u64) -> u64 {
        tokens.saturating_mul(self.chars_per_token)
    }
}

/// The prompt file of a profile, and the release's estimator if it names one.
#[derive(Debug, Clone, Copy)]
pub struct Sizing<'a> {
    /// The text of the profile's prompt file. It is sent in requests and kept nowhere.
    pub prompt: &'a str,
    /// The release's estimator. `None`: the release names none this build reads.
    pub estimator: Option<Estimator>,
}

impl<'a> Sizing<'a> {
    /// The part of the file to send for a prompt of `tokens` tokens, and whether its length
    /// is an estimate. With no stated length, the file's first paragraph — a prompt that
    /// is short without a figure having chosen it; with a length and no estimator, the
    /// whole file.
    pub(crate) fn cut(&self, tokens: Option<u64>) -> (&'a str, bool) {
        let Some(tokens) = tokens else {
            let paragraph = self
                .prompt
                .trim_start()
                .split("\n\n")
                .next()
                .unwrap_or(self.prompt);
            return (paragraph.trim_end(), false);
        };
        let Some(estimator) = self.estimator else {
            return (self.prompt, false);
        };
        let wanted = usize::try_from(estimator.chars_for(tokens)).unwrap_or(usize::MAX);
        let end = self
            .prompt
            .char_indices()
            .nth(wanted)
            .map_or(self.prompt.len(), |(at, _)| at);
        (&self.prompt[..end], true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "The first paragraph of the file.\nIts second line.\n\nA second paragraph, \
                        longer than the first, with more words than anyone needs.\n";

    #[test]
    fn the_figure_is_the_releases_and_a_name_of_another_kind_estimates_nothing() {
        let estimator = Estimator::named("chars-div-4").expect("the form this build reads");
        assert_eq!(estimator.chars_for(8), 32);
        assert_eq!(Estimator::named("chars-div-0"), None);
        assert_eq!(Estimator::named("chars-div-"), None);
        assert_eq!(Estimator::named("words"), None);
        assert_eq!(Estimator::named(""), None);
    }

    #[test]
    fn a_stated_length_chooses_how_much_of_the_file_is_sent_and_says_it_is_an_estimate() {
        let sizing = Sizing {
            prompt: FILE,
            estimator: Estimator::named("chars-div-4"),
        };
        let (sent, estimated) = sizing.cut(Some(4));
        assert_eq!((sent, estimated), ("The first paragr", true));
        // More than the file holds: the whole file, and still an estimate.
        assert_eq!(sizing.cut(Some(10_000)), (FILE, true));

        // No estimator: nothing is estimated, and the whole file is sent.
        let plain = Sizing {
            prompt: FILE,
            estimator: None,
        };
        assert_eq!(plain.cut(Some(4)), (FILE, false));
    }

    #[test]
    fn with_no_stated_length_the_first_paragraph_is_sent() {
        let sizing = Sizing {
            prompt: FILE,
            estimator: Estimator::named("chars-div-4"),
        };
        assert_eq!(
            sizing.cut(None),
            ("The first paragraph of the file.\nIts second line.", false)
        );
        // A character that is more than one byte is never cut in half.
        let wide = Sizing {
            prompt: "żółć żółć żółć",
            estimator: Estimator::named("chars-div-1"),
        };
        assert_eq!(wide.cut(Some(3)).0, "żół");
    }
}
