# Compiled knowledge-base indices, release `edge` 368: the card table, neutral references, the fill labels and a fixed cost per token

This fixture is derived from the fourteen indices compiled for the release below.
The source row added for the fixture is listed in the table. Thirteen indices are unchanged.
In `articles.json`, two passages were edited for clarity after compilation. The limits of
`brain.qwen3-5-4b` and the notes of `engine.mlx-lm` retain their original token counts.
The manifest digest describes the original compilation. This test data is not a signed bundle.

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `1a9c5563d389c4dcee785bc103340904583d24c2` (`develop`: the knowledge base's K14 — the card table, `source_refs`, `fill_labels`, the processor build of whisper.cpp beside a card — and K15's laptop rows) |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied and **one row added** to `results/priors.yaml` for this fixture only: `prior.token-overhead`, the fixed cost per token the knowledge base's D-K14-15 proposes (`token_overhead_ms` 2.2, 0.45 to 4.3, `reference_gb` 3.82, `max_share` 0.3), whose source is a neutral example address. The knowledge base adds the row itself only after Fire reads it. Compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 368 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same commit (368 is `git rev-list --count` of it) |
| Validated | 0 errors, 10 warnings |
| Manifest SHA-256 | `c3695e03ac91955898feb1be78bc36fc61df40c7abb52f52abf245f30b1eec27` |
| Copied from | `index/` of that release's bundle, `kb-1-edge-368.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/368/index/` |

It is the first release fixture that carries the estimate's data (specs F03 §12.2, §12.3 and F06 §18.1):

| File | Carries |
|---|---|
| `classes.json` | `cards`: 100 rows of rated memory bandwidth (26 of laptop parts), keyed by PCI ids, memory range and form |
| `results.json` | `prior.card.rated.fraction` first, `source_refs` on the derived rows (kind `open-community-data`, no address), and the added `prior.token-overhead` |
| `policy.json` | `thresholds.fill_labels` (`room`, `snug`, `tight`) |
| `recipes.json` | whisper.cpp's processor variants beside a card (the knowledge base's D-K14-23) |

**Which tests read it.** `fire-agent`'s `tests/rankings_unchanged.rs`, which ranks every release fixture for every
profile and intent: this release's rankings — on `windows-nvidia-12gb` the card's speed from its rated bandwidth,
the fixed cost on every model held whole on one device, every device's fill label — are recorded there with it, so
a later change that moves one says so. `fire-recipe`'s `tests/fixtures_unchanged.rs` resolves its recipes for every
profile the same way.
