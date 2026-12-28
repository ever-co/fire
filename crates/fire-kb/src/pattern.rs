// SPDX-License-Identifier: Apache-2.0
//! A small, bounded pattern matcher (spec F03, D-F03-27 and Q-F03-10).
//!
//! Two places in the knowledge base carry an **anchored** regular expression: a predicate's
//! `matches`, over enumeration-like strings, and a download host's `immutable_paths`, over URL
//! paths. Both come from a signed file, and both are already restricted by the knowledge base's
//! own linter to the subset below.
//!
//! So Fire implements that subset itself rather than taking a regular-expression dependency: one
//! fewer crate, and a step budget that makes a catastrophic pattern impossible by construction
//! rather than by review. A pattern that does not compile is refused when the release is loaded,
//! not when a run reaches it.
//!
//! Supported: literals, `.`, character classes `[a-z0-9_]` with ranges and `^` negation, groups
//! `(…)`, alternation `|`, the repeats `*`, `+` and `?`, the anchors `^` (required, at the start)
//! and `$`, and `\` to escape any of them.
//!
//! A third place carries a pattern that is **not** anchored: a recipe's `capture`, which is
//! looked for inside what a program wrote (spec F04, D-F04-33). That is [`Search`]: the same
//! subset, read by the same parser and matched by the same matcher, with the same bound on
//! the work of one attempt and a bound on the work of the whole search.

/// A compiled pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    source: String,
    node: Node,
}

/// How many match steps a pattern may take before it gives up.
///
/// A pattern from a signed file over a short string never comes near this; a pattern built to
/// blow up stops here and simply does not match.
const STEP_BUDGET: u32 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    /// One of these alternatives.
    Alt(Vec<Node>),
    /// These in order.
    Seq(Vec<Node>),
    /// This, repeated.
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
    },
    /// One character from a class.
    Class { set: Vec<ClassItem>, negated: bool },
    /// Exactly this character.
    Literal(char),
    /// Any character.
    Any,
    /// The end of the text.
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassItem {
    One(char),
    Range(char, char),
}

impl ClassItem {
    fn holds(&self, candidate: char) -> bool {
        match self {
            Self::One(one) => *one == candidate,
            Self::Range(low, high) => *low <= candidate && candidate <= *high,
        }
    }
}

impl Pattern {
    /// Compiles an anchored pattern.
    ///
    /// The leading `^` is required, as both schemas state, so a pattern can never accidentally
    /// match in the middle of a value.
    pub fn compile(source: &str) -> Result<Self, String> {
        if !source.starts_with('^') {
            return Err("a pattern must be anchored: it starts with `^`".to_owned());
        }
        if source.len() > 300 {
            return Err("a pattern is at most 300 characters".to_owned());
        }
        let characters: Vec<char> = source.chars().skip(1).collect();
        Ok(Self {
            source: source.to_owned(),
            node: parse(&characters, 1)?,
        })
    }

    /// The pattern as it was written.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Whether `text` matches, from its start.
    pub fn is_match(&self, text: &str) -> bool {
        let characters: Vec<char> = text.chars().collect();
        let matcher = Matcher {
            text: &characters,
            steps: std::cell::Cell::new(0),
            budget: STEP_BUDGET,
            lines: false,
        };
        matcher.matches(&self.node, 0, &mut |_| true)
    }
}

/// Parses a pattern's `characters`. `skipped` is how many characters of the source came
/// before them, so that a message counts from the start of what was written.
fn parse(characters: &[char], skipped: usize) -> Result<Node, String> {
    let mut parser = Parser { characters, at: 0 };
    let node = parser.alternation()?;
    if parser.at != characters.len() {
        return Err(format!(
            "the pattern has an unexpected `{}` at character {}",
            characters[parser.at],
            parser.at + skipped + 1
        ));
    }
    Ok(node)
}

// ── a pattern looked for inside a text ───────────────────────────────────────

/// How many match steps a search may take for every character of the text it reads, on top
/// of one attempt's [`STEP_BUDGET`].
///
/// An ordinary pattern takes two or three steps at a place where it does not match, so a
/// search of a megabyte stays far below this; a pattern built to blow up stops here, and the
/// search says that it gave up.
const SEARCH_STEPS_PER_CHARACTER: u64 = 64;

/// A compiled pattern that is looked for inside a text (spec F04, D-F04-33).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    source: String,
    node: Node,
}

/// What a [`Search`] found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// How often the pattern matched: matches that do not overlap, read from the start. A
    /// match of nothing is not counted.
    pub count: u64,
    /// The first match, cut to the length the caller asked for. Absent: there was none.
    pub first: Option<String>,
    /// Whether the whole text was read within the bound on work. `false`: the search gave
    /// up, and `count` and `first` say what it had found until then, not what the text
    /// holds. A search that gave up is never a "no".
    pub complete: bool,
}

impl Search {
    /// Compiles a pattern that is looked for anywhere in a text.
    ///
    /// The subset is [`Pattern`]'s. It is not anchored, so it does not start with `^`. A text
    /// that is searched has lines: `$` is the end of a line or of the text, and neither `.`
    /// nor a negated class matches the end of a line, so that a match stays inside one.
    pub fn compile(source: &str) -> Result<Self, String> {
        if source.is_empty() {
            return Err("a pattern that is searched for is not empty".to_owned());
        }
        if source.starts_with('^') {
            return Err(
                "a pattern that is searched for is not anchored: it does not start with `^`"
                    .to_owned(),
            );
        }
        if source.len() > 300 {
            return Err("a pattern is at most 300 characters".to_owned());
        }
        let characters: Vec<char> = source.chars().collect();
        // A `\` escapes the character after it and has no other meaning here. A letter or a
        // digit after one is a class of some other dialect, and would be read as that letter
        // itself: refused, so that a pattern never means something its author did not write.
        let mut escaped = false;
        for character in &characters {
            if escaped {
                if character.is_ascii_alphanumeric() {
                    return Err(format!("`\\{character}` is not an escape this subset has"));
                }
                escaped = false;
            } else {
                escaped = *character == '\\';
            }
        }
        Ok(Self {
            source: source.to_owned(),
            node: parse(&characters, 0)?,
        })
    }

    /// The pattern as it was written.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Looks for the pattern in `text`, from its start to its end. The first match is cut to
    /// `cut` characters.
    ///
    /// One attempt, at one place, may take as many steps as [`Pattern::is_match`] may; the
    /// whole search may take those and a fixed number more for every character of the text.
    /// Past either bound the search stops and says so ([`Found::complete`]).
    pub fn find(&self, text: &str, cut: usize) -> Found {
        let characters: Vec<char> = text.chars().collect();
        let mut found = Found {
            count: 0,
            first: None,
            complete: true,
        };
        let mut left = u64::from(STEP_BUDGET)
            + SEARCH_STEPS_PER_CHARACTER.saturating_mul(characters.len() as u64);
        let mut at = 0;
        while at < characters.len() {
            let budget = u32::try_from(left.min(u64::from(STEP_BUDGET))).unwrap_or(STEP_BUDGET);
            let matcher = Matcher {
                text: &characters,
                steps: std::cell::Cell::new(0),
                budget,
                lines: true,
            };
            let mut end = None;
            let holds = matcher.matches(&self.node, at, &mut |reached| {
                end = Some(reached);
                true
            });
            let taken = matcher.steps.get();
            left = left.saturating_sub(u64::from(taken));
            if taken > budget {
                // This attempt was cut short: whether the pattern matches here is not known.
                found.complete = false;
                break;
            }
            match end.filter(|reached| holds && *reached > at) {
                Some(reached) => {
                    found.count += 1;
                    if found.first.is_none() {
                        found.first = Some(characters[at..reached].iter().take(cut).collect());
                    }
                    at = reached;
                }
                None => at += 1,
            }
        }
        found
    }
}

fn ends_a_line(character: char) -> bool {
    character == '\n' || character == '\r'
}

// ── parsing ──────────────────────────────────────────────────────────────────

struct Parser<'a> {
    characters: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.characters.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let found = self.peek();
        if found.is_some() {
            self.at += 1;
        }
        found
    }

    fn alternation(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.sequence()?];
        while self.peek() == Some('|') {
            self.at += 1;
            branches.push(self.sequence()?);
        }
        Ok(if branches.len() == 1 {
            branches.remove(0)
        } else {
            Node::Alt(branches)
        })
    }

    fn sequence(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(character) = self.peek() {
            if character == '|' || character == ')' {
                break;
            }
            items.push(self.repeat()?);
        }
        Ok(Node::Seq(items))
    }

    fn repeat(&mut self) -> Result<Node, String> {
        let atom = self.atom()?;
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => return self.counted(atom),
            _ => return Ok(atom),
        };
        self.at += 1;
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    /// `{n}` and `{n,m}`, which the knowledge base's hash and digest patterns use.
    fn counted(&mut self, atom: Node) -> Result<Node, String> {
        self.at += 1; // `{`
        let mut text = String::new();
        while let Some(character) = self.next() {
            if character == '}' {
                let (low, high) = match text.split_once(',') {
                    None => {
                        let count = number(&text)?;
                        (count, Some(count))
                    }
                    Some((low, "")) => (number(low)?, None),
                    Some((low, high)) => (number(low)?, Some(number(high)?)),
                };
                return Ok(Node::Repeat {
                    node: Box::new(atom),
                    min: low,
                    max: high,
                });
            }
            text.push(character);
        }
        Err("a `{` repeat has no `}`".to_owned())
    }

    fn atom(&mut self) -> Result<Node, String> {
        match self.next() {
            None => Err("the pattern ends where a character was expected".to_owned()),
            Some('(') => {
                // A group never captures: nothing here reads a capture.
                if self.peek() == Some('?') {
                    self.at += 1;
                    if self.next() != Some(':') {
                        return Err("only a plain `(…)` or `(?:…)` group is supported".to_owned());
                    }
                }
                let inner = self.alternation()?;
                if self.next() != Some(')') {
                    return Err("a group has no `)`".to_owned());
                }
                Ok(inner)
            }
            Some('[') => self.class(),
            Some('.') => Ok(Node::Any),
            Some('$') => Ok(Node::End),
            Some('\\') => self
                .next()
                .map(Node::Literal)
                .ok_or_else(|| "the pattern ends with a `\\`".to_owned()),
            Some(')' | '*' | '+' | '?') => Err("a repeat or `)` has nothing before it".to_owned()),
            Some(character) => Ok(Node::Literal(character)),
        }
    }

    fn class(&mut self) -> Result<Node, String> {
        let negated = self.peek() == Some('^');
        if negated {
            self.at += 1;
        }
        let mut set = Vec::new();
        let mut first = true;
        loop {
            let character = self
                .next()
                .ok_or_else(|| "a character class has no `]`".to_owned())?;
            if character == ']' && !first {
                break;
            }
            first = false;
            let low = if character == '\\' {
                self.next()
                    .ok_or_else(|| "a character class ends with a `\\`".to_owned())?
            } else {
                character
            };
            if self.peek() == Some('-')
                && self
                    .characters
                    .get(self.at + 1)
                    .is_some_and(|next| *next != ']')
            {
                self.at += 1;
                let high = self.next().ok_or_else(|| "a range has no end".to_owned())?;
                set.push(ClassItem::Range(low, high));
            } else {
                set.push(ClassItem::One(low));
            }
        }
        Ok(Node::Class { set, negated })
    }
}

fn number(text: &str) -> Result<u32, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("`{text}` is not a repeat count"))
}

// -- matching ---------------------------------------------------------------

/// One attempt, with the step budget shared across the whole of it.
struct Matcher<'a> {
    text: &'a [char],
    steps: std::cell::Cell<u32>,
    /// How many steps this attempt may take.
    budget: u32,
    /// Whether the text has lines: a search's text does, a predicate's value does not.
    lines: bool,
}

impl Matcher<'_> {
    /// Whether `node` matches from `at`, and then `rest` accepts where it got to.
    fn matches(&self, node: &Node, at: usize, rest: &mut dyn FnMut(usize) -> bool) -> bool {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        if steps > self.budget {
            return false;
        }
        let line_ends =
            |at: usize| self.lines && self.text.get(at).is_some_and(|c| ends_a_line(*c));
        match node {
            Node::Literal(expected) => self.text.get(at) == Some(expected) && rest(at + 1),
            Node::Any => at < self.text.len() && !line_ends(at) && rest(at + 1),
            Node::End => (at == self.text.len() || line_ends(at)) && rest(at),
            Node::Class { set, negated } => {
                let Some(found) = self.text.get(at) else {
                    return false;
                };
                let inside = set.iter().any(|item| item.holds(*found));
                inside != *negated && !(*negated && line_ends(at)) && rest(at + 1)
            }
            Node::Alt(branches) => branches.iter().any(|branch| self.matches(branch, at, rest)),
            Node::Seq(items) => self.sequence(items, at, rest),
            Node::Repeat { node, min, max } => self.repeat(node, *min, *max, at, rest),
        }
    }

    fn sequence(&self, items: &[Node], at: usize, rest: &mut dyn FnMut(usize) -> bool) -> bool {
        match items.split_first() {
            None => rest(at),
            Some((head, tail)) => {
                self.matches(head, at, &mut |next| self.sequence(tail, next, rest))
            }
        }
    }

    fn repeat(
        &self,
        node: &Node,
        min: u32,
        max: Option<u32>,
        at: usize,
        rest: &mut dyn FnMut(usize) -> bool,
    ) -> bool {
        if max == Some(0) {
            return min == 0 && rest(at);
        }
        // Greedy: take one more if it advances, then fall back to stopping here.
        let more = self.matches(node, at, &mut |next| {
            next != at
                && self.repeat(
                    node,
                    min.saturating_sub(1),
                    max.map(|count| count - 1),
                    next,
                    rest,
                )
        });
        more || (min == 0 && rest(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compiles(source: &str) -> Pattern {
        Pattern::compile(source).unwrap_or_else(|error| panic!("{source}: {error}"))
    }

    fn searches(source: &str) -> Search {
        Search::compile(source).unwrap_or_else(|error| panic!("{source}: {error}"))
    }

    #[test]
    fn a_search_counts_finds_the_first_and_cuts_it() {
        let text = "made-up tool\nbuild 4711-abc\nbuild 12-x and 9-y\n";
        let found = searches("[0-9]+-[a-z]+").find(text, 200);
        assert_eq!(
            found,
            Found {
                count: 3,
                first: Some("4711-abc".to_owned()),
                complete: true
            }
        );
        // The first match is cut to what the caller asked for, by characters.
        assert_eq!(
            searches("[0-9]+-[a-z]+").find(text, 3).first.as_deref(),
            Some("471")
        );
        assert_eq!(searches("é+").find("ééé", 2).first.as_deref(), Some("éé"));
        // Nothing found is a count of nought and no first match, and it is complete.
        assert_eq!(
            searches("nothing-like-this").find(text, 200),
            Found {
                count: 0,
                first: None,
                complete: true
            }
        );
        assert_eq!(searches("x").find("", 200).count, 0);
        // A match of nothing is not a match.
        assert_eq!(searches("z*").find("abc", 200).count, 0);
        // Matches do not overlap.
        assert_eq!(searches("aa").find("aaaaa", 200).count, 2);
    }

    #[test]
    fn a_search_reads_lines() {
        // `$` is the end of a line or of the text, whichever way the line ends.
        let ready = searches("ready$");
        assert_eq!(ready.find("not ready yet\nready\r\nready", 200).count, 2);
        // Neither `.` nor a negated class runs past the end of a line.
        assert_eq!(
            searches("a.*").find("a b\nc", 200).first.as_deref(),
            Some("a b")
        );
        assert_eq!(
            searches("[^ ]+")
                .find("one\ntwo three", 200)
                .first
                .as_deref(),
            Some("one")
        );
        assert_eq!(searches("one.two").find("one\ntwo", 200).count, 0);
    }

    #[test]
    fn a_search_is_not_anchored_and_refuses_what_a_pattern_refuses() {
        for refused in [
            "", "^build", "(", "[a-", "a{2", "*a", "(?=a)", "\\d+", "a\\sb",
        ] {
            assert!(Search::compile(refused).is_err(), "{refused:?} compiled");
        }
        assert!(Search::compile(&"a".repeat(301)).is_err());
        assert_eq!(searches("a|b").as_str(), "a|b");
    }

    #[test]
    fn a_search_that_gives_up_says_so_and_is_never_a_no() {
        // A pattern built to blow up, at its first place: the attempt is cut short.
        let found = searches("(a*)*b").find(&"a".repeat(40), 200);
        assert_eq!(
            found,
            Found {
                count: 0,
                first: None,
                complete: false
            }
        );
        // What it found before it gave up is still said.
        let found = searches("(a*)*b").find(&format!("ab {}", "a".repeat(40)), 200);
        assert_eq!((found.count, found.complete), (1, false));
        // A long text with nothing to find is read to its end, well inside the bound.
        let long = "a line of a program's output\n".repeat(20_000);
        assert_eq!(
            searches("needle").find(&long, 200),
            Found {
                count: 0,
                first: None,
                complete: true
            }
        );
        assert_eq!(searches("output$").find(&long, 200).count, 20_000);
    }

    #[test]
    fn matches_the_patterns_the_knowledge_base_actually_writes() {
        let class = compiles(r"^cpu\.");
        assert!(class.is_match("cpu.m"));
        assert!(class.is_match("cpu.xl"));
        assert!(!class.is_match("gpu.m"));
        assert!(!class.is_match("cpux"));

        let release = compiles("^/releases/download/[^/]+/[^/]+$");
        assert!(release.is_match("/releases/download/b100/example.tar.zst"));
        assert!(!release.is_match("/releases/latest/example.tar.zst"));
        assert!(
            !release.is_match("/releases/download/b100/nested/example.tar.zst"),
            "a class that excludes the separator stops at it"
        );

        let model = compiles("^/models/[^/]+/resolve/[0-9a-f]{40}/[^/]+$");
        assert!(model.is_match(&format!(
            "/models/org/resolve/{}/weights.gguf",
            "a".repeat(40)
        )));
        assert!(!model.is_match(&format!(
            "/models/org/resolve/{}/weights.gguf",
            "a".repeat(39)
        )));
        assert!(!model.is_match("/models/org/resolve/main/weights.gguf"));
    }

    #[test]
    fn handles_alternation_groups_and_repeats() {
        let pattern = compiles("^(cuda|rocm)1[23]$");
        assert!(pattern.is_match("cuda12"));
        assert!(pattern.is_match("rocm13"));
        assert!(!pattern.is_match("cuda14"));
        assert!(!pattern.is_match("vulkan12"));

        assert!(compiles("^a*b$").is_match("b"));
        assert!(compiles("^a*b$").is_match("aaab"));
        assert!(compiles("^a+b$").is_match("ab"));
        assert!(!compiles("^a+b$").is_match("b"));
        assert!(compiles("^ab?c$").is_match("ac"));
        assert!(compiles("^ab?c$").is_match("abc"));
        assert!(compiles("^[0-9]{2,4}$").is_match("123"));
        assert!(!compiles("^[0-9]{2,4}$").is_match("1"));
        assert!(!compiles("^[0-9]{2,4}$").is_match("12345"));
    }

    #[test]
    fn an_unanchored_or_broken_pattern_does_not_compile() {
        for bad in [
            "cpu",
            "^(unclosed",
            "^[unclosed",
            "^a{",
            "^*",
            r"^a\",
            "^(?=lookahead)",
        ] {
            assert!(Pattern::compile(bad).is_err(), "{bad}");
        }
        assert!(Pattern::compile(&format!("^{}", "a".repeat(400))).is_err());
    }

    #[test]
    fn an_exploding_pattern_stops_instead_of_running_for_ever() {
        // The classic catastrophic case. It must answer, and quickly.
        let pattern = compiles("^(a+)+b$");
        assert!(!pattern.is_match(&"a".repeat(40)));
        assert!(pattern.is_match("aaab"));
    }

    #[test]
    fn a_pattern_without_an_end_anchor_matches_a_prefix() {
        let pattern = compiles("^cuda");
        assert!(pattern.is_match("cuda13"));
        assert!(!pattern.is_match("rocm"));
        assert_eq!(pattern.as_str(), "^cuda");
    }
}
