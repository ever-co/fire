# Compiled knowledge-base indices, release `edge` 53: the policy and the articles

These files were **not written by hand**. They are two of the indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the signed release that
`crates/fire-eval/fixtures/release/edge-53/` carries:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `2c425fe8decbeeb0027e6b4bdc5ad1e59f3bd839` (`develop`: the merge of "the engine's buffers are data", on top of the merge of "shared memory keeps its margin once") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --channel edge --release 53 --commit <that commit> --source-date-epoch <that commit's time> --root <the tree> --out <dir>`, by the `kb` tool built from that same tree |
| Signed with | `kb sign --role dev`, a throw-away development key |
| Copied from | `index/` of that release's bundle, `kb-1-edge-53.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/53/index/` |

| File | Carries |
|---|---|
| `policy.json` | the thresholds policy that states `headroom.unified_gib`: the memory left unused in memory a card shares with the system. With it the policy states one margin for each of the four places a model can sit |
| `articles.json` | the engine article that states `buffers`: what the pinned build of the engine holds in memory beyond a model's weights, its context cache and its fixed state. The memory planner adds those terms to every plan for that engine |

Release 45, in the folder beside this one, states three margins and not the fourth; release 43 states two, and its
`articles.json` is from before an engine could state its buffers. Both stay where they are: every test that reads
them shows that a release without a key, or an engine article without the field, means what it meant before.

Only these two indices are here because they are the only two of the six that differ from release 45 in what Fire
reads. `models.json`, `artifacts.json`, `classes.json` and `results.json` of release 53 are byte for byte the files
of release 43 (compared with `cmp`), so a test that needs the class rules or the catalog beside these reads them
from `../edge-43/index/`. `policy.json` differs from release 45's in one line, the key itself. Two articles differ
from release 45's: the engine's, which gains the field, and the guide on the memory planner, whose text no test
here reads.

Replace a file with a newer release's when one is needed: copy, never edit.
