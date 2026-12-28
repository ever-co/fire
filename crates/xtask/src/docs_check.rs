// SPDX-License-Identifier: Apache-2.0
//! What `release-check` reads in the docs (spec F20, RC-6 and D-F20-21): the links between pages,
//! the local API and model endpoint pages against the OpenAPI document, the reason-codes page
//! against the document's vocabularies of codes, the `fire` command page against a binary's
//! command tree, and the "to be defined" audit.
//!
//! The docs site's own build fails on a broken link too (`onBrokenLinks: throw`); this reads the
//! Markdown instead, so that the check needs no Node toolchain and builds nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use crate::checkout::Checkout;

/// The docs folder, the site's static folder, and the OpenAPI document.
const DOCS: &str = "docs/";
const STATIC: &str = "apps/docs/static";
const OPENAPI: &str = "crates/fire-server/openapi/fire-v1.json";

/// A docs page: its file, its text without front matter, and how many lines the front matter
/// took, so that a line of the text can be told as a line of the file.
#[derive(Debug)]
struct Page {
    file: String,
    text: String,
    offset: usize,
}

/// The pages, by route (`/cli`, `/` for the one whose slug is `/`).
fn pages(checkout: &Checkout) -> Result<BTreeMap<String, Page>, String> {
    let mut pages = BTreeMap::new();
    for file in checkout.tracked()? {
        let Some(name) = file.strip_prefix(DOCS) else {
            continue;
        };
        let Some(stem) = name
            .strip_suffix(".md")
            .or_else(|| name.strip_suffix(".mdx"))
        else {
            continue;
        };
        let Some(raw) = checkout.text(&file) else {
            continue;
        };
        let (front, text) = front_matter(&raw);
        let route = front
            .lines()
            .find_map(|line| line.strip_prefix("slug:"))
            .map_or_else(
                || format!("/{stem}"),
                |slug| slug.trim().trim_matches('"').to_owned(),
            );
        let offset = raw.lines().count() - text.lines().count();
        pages.insert(
            route,
            Page {
                file,
                text: text.to_owned(),
                offset,
            },
        );
    }
    Ok(pages)
}

/// `(front matter, the rest)`.
fn front_matter(text: &str) -> (&str, &str) {
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---\n")
    {
        return (&rest[..end], &rest[end + 5..]);
    }
    ("", text)
}

/// The lines of a page outside fenced code, each with its number, inline code removed.
fn prose(text: &str) -> Vec<(usize, String)> {
    let mut fenced = false;
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut kept = String::new();
        let mut in_code = false;
        for character in line.chars() {
            if character == '`' {
                in_code = !in_code;
            } else if !in_code {
                kept.push(character);
            }
        }
        lines.push((index + 1, kept));
    }
    lines
}

/// The anchor a heading gets: lower case, letters, digits, `-` and `_`, spaces as `-`; a
/// `{#id}` at its end is used as it is.
fn slug(heading: &str) -> String {
    if let Some(start) = heading.rfind("{#")
        && let Some(id) = heading[start + 2..].strip_suffix('}')
    {
        return id.to_owned();
    }
    let mut plain = String::new();
    // A link in a heading counts by its text.
    let mut rest = heading;
    while let Some(open) = rest.find('[') {
        plain.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find("](") {
            plain.push_str(&after[..close]);
            rest = after[close + 2..]
                .find(')')
                .map_or("", |end| &after[close + 2 + end + 1..]);
        } else {
            plain.push('[');
            rest = after;
        }
    }
    plain.push_str(rest);
    plain
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// The anchors of a page's headings, a repeated one with `-1`, `-2` after it.
fn anchors(text: &str) -> BTreeSet<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut anchors = BTreeSet::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // An anchor of HTML's own: `<a id="several-slots"></a>`.
        let mut rest = line;
        while let Some(at) = rest.find(" id=\"").or_else(|| rest.find(" name=\"")) {
            let value = &rest[at..];
            let value = &value[value.find('"').map_or(0, |q| q + 1)..];
            if let Some(end) = value.find('"') {
                anchors.insert(value[..end].to_owned());
            }
            rest = value;
        }
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if !(1..=6).contains(&hashes) || !line[hashes..].starts_with(' ') {
            continue;
        }
        let base = slug(line[hashes..].trim());
        let count = seen.entry(base.clone()).or_insert(0);
        let anchor = if *count == 0 {
            base.clone()
        } else {
            format!("{base}-{count}")
        };
        *count += 1;
        anchors.insert(anchor);
    }
    anchors
}

/// The targets of `[text](target)` links on a line.
fn link_targets(line: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("](") {
        let after = &rest[at + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        let target = after[..end].split_whitespace().next().unwrap_or("");
        targets.push(target.to_owned());
        rest = &after[end..];
    }
    targets
}

/// Every internal link that leads nowhere, as `file:line: target`.
pub(crate) fn broken_links(checkout: &Checkout) -> Result<Vec<String>, String> {
    let pages = pages(checkout)?;
    let by_file: BTreeMap<&str, &str> = pages
        .iter()
        .map(|(route, page)| (page.file.trim_start_matches(DOCS), route.as_str()))
        .collect();
    let mut anchor_cache: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut broken = Vec::new();
    for (own_route, page) in &pages {
        for (number, line) in prose(&page.text) {
            for target in link_targets(&line) {
                if target.is_empty()
                    || target.contains("://")
                    || target.starts_with("mailto:")
                    || target.starts_with("tel:")
                {
                    continue;
                }
                let (path, anchor) = target.split_once('#').unwrap_or((&target, ""));
                let route = if path.is_empty() {
                    Some(own_route.as_str())
                } else if let Some(file) = path.strip_prefix("./").or(Some(path)).filter(|p| {
                    Path::new(p)
                        .extension()
                        .is_some_and(|e| e == "md" || e == "mdx")
                }) {
                    by_file.get(file).copied()
                } else if let Some(file) = path.strip_prefix('/') {
                    let route = path.trim_end_matches('/');
                    let route = if route.is_empty() { "/" } else { route };
                    if pages.contains_key(route) {
                        Some(route)
                    } else if checkout.root().join(STATIC).join(file).is_file() {
                        continue;
                    } else {
                        None
                    }
                } else {
                    None
                };
                let number = number + page.offset;
                let Some(route) = route else {
                    broken.push(format!("{}:{number}: {target}", page.file));
                    continue;
                };
                if anchor.is_empty() {
                    continue;
                }
                let Some((key, target_page)) = pages.get_key_value(route) else {
                    continue;
                };
                let known = anchor_cache
                    .entry(key.as_str())
                    .or_insert_with(|| anchors(&target_page.text));
                if !known.contains(anchor) {
                    broken.push(format!("{}:{number}: {target}", page.file));
                }
            }
        }
    }
    Ok(broken)
}

/// `METHOD /path` with every `{parameter}` as `{}` and no query.
fn route_key(method: &str, path: &str) -> String {
    let path = path.split('?').next().unwrap_or(path);
    let mut key = String::new();
    let mut in_parameter = false;
    for character in path.chars() {
        match character {
            '{' => {
                in_parameter = true;
                key.push('{');
            }
            '}' => {
                in_parameter = false;
                key.push('}');
            }
            _ if in_parameter => {}
            _ => key.push(character),
        }
    }
    format!(
        "{} {}",
        method.to_uppercase(),
        key.trim_end_matches(['…', '.'])
    )
}

/// The routes a page writes as `` `METHOD /path` ``, and the `` `/sibling` `` shorthand after one
/// on the same line (`` `POST /a/{id}/start`, `/stop` ``).
fn page_routes(text: &str, prefix: &str) -> BTreeSet<String> {
    let mut routes = BTreeSet::new();
    for line in text.lines() {
        let spans: Vec<&str> = line.split('`').skip(1).step_by(2).collect();
        let mut last: Option<(String, String)> = None;
        for span in spans {
            let mut words = span.splitn(2, ' ');
            let first = words.next().unwrap_or_default();
            if matches!(first, "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
                let Some(path) = words.next().and_then(|p| p.split_whitespace().next()) else {
                    continue;
                };
                if path.starts_with(prefix) {
                    routes.insert(route_key(first, path));
                    last = Some((first.to_owned(), path.to_owned()));
                }
            } else if let (Some((method, path)), Some(sibling)) = (&last, span.strip_prefix('/'))
                && !sibling.contains('/')
                && !sibling.contains(' ')
                && let Some((parent, _)) = path.rsplit_once('/')
            {
                routes.insert(route_key(method, &format!("{parent}/{sibling}")));
            }
        }
    }
    routes
}

fn openapi(checkout: &Checkout) -> Result<serde_json::Value, String> {
    let text = checkout
        .text(OPENAPI)
        .ok_or_else(|| format!("{OPENAPI} cannot be read"))?;
    serde_json::from_str(&text).map_err(|error| format!("{OPENAPI} is not JSON: {error}"))
}

/// The OpenAPI document's routes under a prefix.
fn document_routes(document: &serde_json::Value, prefix: &str) -> BTreeSet<String> {
    let mut routes = BTreeSet::new();
    if let Some(paths) = document["paths"].as_object() {
        for (path, operations) in paths {
            if !path.starts_with(prefix) {
                continue;
            }
            for method in operations.as_object().into_iter().flat_map(|o| o.keys()) {
                if matches!(method.as_str(), "get" | "post" | "put" | "patch" | "delete") {
                    routes.insert(route_key(method, path));
                }
            }
        }
    }
    routes
}

/// Routes of the document a page does not name, and routes a page names that the document does
/// not have, for the local API page and the model endpoint page.
pub(crate) fn route_differences(checkout: &Checkout) -> Result<Vec<String>, String> {
    let document = openapi(checkout)?;
    let mut differences = Vec::new();
    for (page, prefix) in [
        ("docs/local-api.md", "/fire/v1/"),
        ("docs/model-endpoint.md", "/v1/"),
    ] {
        let text = checkout.text(page).unwrap_or_default();
        let documented = page_routes(&text, prefix);
        let served = document_routes(&document, prefix);
        for route in served.difference(&documented) {
            differences.push(format!("{page} does not name {route}"));
        }
        for route in documented.difference(&served) {
            differences.push(format!(
                "{page} names {route}, which the OpenAPI document does not have"
            ));
        }
    }
    Ok(differences)
}

/// Vocabularies of upper-case words that are states or classes, not reasons a person is told.
const NOT_REASONS: &[(&str, &str)] = &[
    (
        "RunState",
        "the states of a run, shown by the setup page as steps",
    ),
    (
        "SafetyClass",
        "a step's safety class, S0 … S4, on the approvals page",
    ),
    ("MaxClass", "the highest safety class a policy allows"),
];

/// The codes of the OpenAPI document's vocabularies of reasons that the reason-codes page does
/// not list. A vocabulary of reasons is a closed one whose words are all upper case.
pub(crate) fn missing_reason_codes(checkout: &Checkout) -> Result<Vec<String>, String> {
    let document = openapi(checkout)?;
    let page = checkout.text("docs/reason-codes.md").unwrap_or_default();
    let mut missing = Vec::new();
    let Some(schemas) = document["components"]["schemas"].as_object() else {
        return Ok(missing);
    };
    for (name, schema) in schemas {
        if NOT_REASONS.iter().any(|(not, _)| not == name) {
            continue;
        }
        let Some(choices) = schema["oneOf"].as_array() else {
            continue;
        };
        let words: Vec<&str> = choices.iter().filter_map(|c| c["const"].as_str()).collect();
        if words.len() != choices.len() || words.is_empty() {
            continue;
        }
        if !words.iter().all(|word| {
            word.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        }) {
            continue;
        }
        for word in words {
            if !page.contains(&format!("`{word}`")) {
                missing.push(format!("{word} ({name})"));
            }
        }
    }
    Ok(missing)
}

/// The command paths of a `fire` binary (`kb sync`, `keys create`), from its help, hidden
/// commands left out as its help leaves them out.
pub(crate) fn binary_commands(fire: &Path) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    let mut stack = vec![Vec::<String>::new()];
    while let Some(path) = stack.pop() {
        let output = Command::new(fire)
            .args(&path)
            .arg("--help")
            .output()
            .map_err(|error| format!("cannot run {}: {error}", fire.display()))?;
        let help = String::from_utf8_lossy(&output.stdout);
        let mut in_commands = false;
        for line in help.lines() {
            if line.trim_end() == "Commands:" {
                in_commands = true;
                continue;
            }
            if in_commands {
                if !line.starts_with("  ") {
                    in_commands = false;
                    continue;
                }
                let Some(name) = line.split_whitespace().next() else {
                    continue;
                };
                if name == "help" {
                    continue;
                }
                let mut child = path.clone();
                child.push(name.to_owned());
                found.insert(child.join(" "));
                stack.push(child);
            }
        }
    }
    Ok(found)
}

/// The command paths the `fire` command page names: `fire kb sync`, and each of
/// `fire keys create\|list\|revoke`.
fn page_commands(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some(at) = rest.find("fire ") {
            let before_ok = at == 0
                || !rest[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '/');
            let after = &rest[at + 5..];
            rest = after;
            if !before_ok {
                continue;
            }
            // The words up to the first character a command path cannot hold.
            let end = after
                .find(|c: char| {
                    !(c.is_ascii_lowercase() || matches!(c, ' ' | '-' | '|' | '\\' | '[' | ']'))
                })
                .unwrap_or(after.len());
            let mut paths: Vec<String> = vec![String::new()];
            for word in after[..end].split(' ') {
                // An optional word, `fire attachment [show]`: the path with it is named too.
                if let Some(optional) = word.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
                    if !optional.is_empty() && optional.chars().all(|c| c.is_ascii_lowercase()) {
                        found.extend(paths.iter().map(|path| format!("{path} {optional}")));
                    }
                    break;
                }
                let alternatives: Vec<&str> =
                    word.split("\\|").flat_map(|w| w.split('|')).collect();
                let plain = |w: &str| {
                    !w.is_empty()
                        && w.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                        && !w.starts_with('-')
                };
                if !alternatives.iter().all(|w| plain(w)) {
                    break;
                }
                paths = paths
                    .iter()
                    .flat_map(|path| {
                        alternatives.iter().map(move |w| {
                            if path.is_empty() {
                                (*w).to_owned()
                            } else {
                                format!("{path} {w}")
                            }
                        })
                    })
                    .collect();
                found.extend(paths.iter().cloned());
            }
        }
    }
    found
}

/// The binary's commands the `fire` command page does not name.
pub(crate) fn commands_not_on_page(
    checkout: &Checkout,
    fire: &Path,
) -> Result<Vec<String>, String> {
    let commands = binary_commands(fire)?;
    if commands.is_empty() {
        return Err(format!("{} printed no commands", fire.display()));
    }
    let page = page_commands(&checkout.text("docs/cli.md").unwrap_or_default());
    Ok(commands
        .into_iter()
        .filter(|command| !page.contains(command))
        .map(|command| format!("fire {command}"))
        .collect())
}

/// Every "to be defined" left on the site, as `page:line` (D-F20-21, A-F20-18).
pub(crate) fn to_be_defined(checkout: &Checkout) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for page in pages(checkout)?.values() {
        for (index, line) in page.text.lines().enumerate() {
            if line.to_lowercase().contains("to be defined") {
                found.push(format!("{}:{}", page.file, index + 1 + page.offset));
            }
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::fixture;

    #[test]
    fn slugs_as_the_site_makes_them() {
        assert_eq!(slug("fire serve"), "fire-serve");
        assert_eq!(slug("What it does *not* do yet"), "what-it-does-not-do-yet");
        assert_eq!(slug("`fire kb sync`"), "fire-kb-sync");
        assert_eq!(slug("Is this my Fire?"), "is-this-my-fire");
        assert_eq!(
            slug("Tokens for a [page](/setup-view)"),
            "tokens-for-a-page"
        );
        assert_eq!(slug("Custom {#here}"), "here");
        let anchors = anchors("# A\n## Same\n```\n## Not\n```\n### Same\n");
        assert!(anchors.contains("same") && anchors.contains("same-1"));
        assert!(!anchors.contains("not"));
    }

    #[test]
    fn a_broken_link_is_found_and_a_good_one_is_not() {
        let dir = fixture::repository();
        fixture::commit(
            dir.path(),
            &[
                (
                    "docs/index.md",
                    "---\nslug: /\ntitle: x\n---\n\nSee [cli](/cli#fire-serve) and [api](local-api.md).\n",
                ),
                (
                    "docs/cli.md",
                    "---\ntitle: c\n---\n\n## fire serve\n\nBack [home](/), [here](#fire-serve), [img](/img/a.svg).\n```\n[not a link](/nowhere)\n```\n`[nor this](/nowhere)`\n",
                ),
                (
                    "docs/local-api.md",
                    "# API\n\nGone: [x](/missing), [y](/cli#no-such), [z](https://example.com).\n",
                ),
                ("apps/docs/static/img/a.svg", "<svg/>"),
            ],
            "docs",
        );
        let broken = broken_links(&Checkout::new(dir.path())).unwrap();
        assert_eq!(
            broken,
            [
                "docs/local-api.md:3: /missing",
                "docs/local-api.md:3: /cli#no-such"
            ]
        );
    }

    #[test]
    fn routes_on_a_page_with_the_sibling_shorthand() {
        let routes = page_routes(
            "| `POST /fire/v1/services/{service_id}/start`, `/stop`, `/restart` | x |\n\
             `GET /fire/v1/status` and `GET /v1/realtime?model=<id>`\n",
            "/fire/v1/",
        );
        assert_eq!(
            routes.into_iter().collect::<Vec<_>>(),
            [
                "GET /fire/v1/status",
                "POST /fire/v1/services/{}/restart",
                "POST /fire/v1/services/{}/start",
                "POST /fire/v1/services/{}/stop",
            ]
        );
        assert_eq!(route_key("get", "/v1/videos/{job_id}"), "GET /v1/videos/{}");
        assert_eq!(route_key("GET", "/v1/realtime?model=…"), "GET /v1/realtime");
    }

    #[test]
    fn commands_named_on_the_page() {
        let page = page_commands(
            "## fire kb sync\n| `fire keys create\\|list\\|revoke` | x |\n\
             Run `fire serve --port 0`, then fire models load\\|unload <model>.\n\
             [`fire stop`](#fire-stop); the campfire tool; `fire attachment [show]`.\n",
        );
        for command in [
            "attachment",
            "attachment show",
            "kb",
            "kb sync",
            "keys",
            "keys create",
            "keys list",
            "keys revoke",
            "serve",
            "models load",
            "models unload",
            "stop",
        ] {
            assert!(page.contains(command), "{command}: {page:?}");
        }
        assert!(!page.contains("tool"));
    }
}
