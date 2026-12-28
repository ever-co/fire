# Compiled knowledge-base indices, release `edge` 75: one context checkpoint, counted

These files were **not written by hand**. They are the fourteen indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the compiled release's bundle:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `8ecd0e1e89072354ee8bc00c6c2ad622f33549bf` (`develop`: the merge of "keep one context checkpoint and count it as a buffer") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 75 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (75 is `git rev-list --count` of that commit, the compiler's own default) |
| Validated | 0 errors, 3 warnings |
| Manifest SHA-256 | `c80c7929d3b90c6151d1bccc58c68f9bfef64f950534ea9a5a467261d599aa1e` |
| Copied from | `index/` of that release's bundle, `kb-1-edge-75.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/75/index/` |

It is the first release whose engine states a buffer term in copies of what a sequence cannot cut back
(`snapshots_per_sequence`, the knowledge base's K-20), and whose `serve` recipe passes the engine the number of
those copies as a stated value:

| File | Carries |
|---|---|
| `articles.json` | the first path's engine with a third buffer term, `checkpoints`, one copy per sequence, `proposal`; and a second engine, installable and not served |
| `recipes.json` | the first path's `serve` with the parameter that number is passed as: a default, read from no fact |
| `services.json` | the definition that passes it to the engine |
| `adapters.json`, `artifacts.json`, `policy.json` | what the releases between 66 and this one added: the second engine's adapter and pins, the tuning time box |
| the other eight | byte for byte release 66's (compared with `cmp`), so that this folder is a whole `index/` |

**Which tests read it.** `fire-estimate`'s memory planner: a hybrid model's plan on that engine grows by exactly
the number of copies times its fixed state, a sliding-window model's by that many windows, and a model with full
attention only by nothing. `fire-recipe`'s tests, which read this folder unless `FIRE_KB_INDEX_DIR` names
another: every recipe reads and passes Fire's own check, and on the first path the new parameter reaches the
engine as its default.

**Releases 43, 45, 53 and 66 stay** beside this one, and the tests that read them read them unchanged: none of them
states a term in copies, and a plan made from any of them is byte for byte what it was.

Replace the folder with a newer release when one is needed: compile it, then copy its bundle's `index/`.
Never edit a file here.
