# Compiled knowledge-base indices, release `edge` 43

These files were **not written by hand**. They are six of the indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the signed release that
`crates/fire-eval/fixtures/release/edge-43/` carries:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `b7f42f14aa2b9e2574d7f4544631920248771c4d` (`develop`: the prior table and the quantisation ladder become data) |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 43 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree |
| Copied from | `index/` of that release's bundle, `kb-1-edge-43.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/43/index/` |

| File | Carries |
|---|---|
| `models.json` | the first ten text model entries and their five families |
| `artifacts.json` | their pins: size and SHA-256 of every file |
| `policy.json` | the intents (weights, floors, working contexts, **the quantisation ladder**), the thresholds and the licence classes |
| `classes.json` | the class rules that derive the best device, its memory budget and the hardware class |
| `results.json` | **the estimator's prior table**, nineteen rows in the order of their source file |
| `articles.json` | every article; the ranking reads the fix articles a model names as known issues |

The types of `fire_types::kb`, the catalog, the memory planner, the speed estimator and the ranking are tested
against these, so that what they read is what a real release carries and not what Fire's own code would write from
its reading of a schema.

Replace the folder with a newer release's indices when one is needed: copy, never edit. A test that needs a
broken entry takes a field away from this data in memory and says so.
