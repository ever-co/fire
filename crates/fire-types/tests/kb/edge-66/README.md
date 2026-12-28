# Compiled knowledge-base indices, release `edge` 66: the first path

These files were **not written by hand**. They are the fourteen indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the signed release that
`crates/fire-eval/fixtures/release/edge-66/` carries:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `5cc93d032aa4f7e6ba0da84329b9b502a1e47da3` (`develop`: the merge of "the first path") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 66 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (66 is `git rev-list --count` of that commit, the compiler's own default) |
| Validated | 0 errors, 2 warnings |
| Manifest SHA-256 | `9b8364d5135cd77fcb4ac91d133c8c28d279639a1a4096dd89a54b11935ce1a8` |
| Signed with | `kb keygen`, then `kb sign --role dev`: a throw-away development key, whose secret half was deleted as soon as the manifest was signed and was never in a repository |
| Copied from | `index/` of that release's bundle, `kb-1-edge-66.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/66/index/` |

It is the first release that carries what the first path is carried out from, and the shared types of M3 are
tested against it:

| File | Carries |
|---|---|
| `recipes.json` | six recipes, among them the three of the first path's engine — install, serve, verify — with `fact` on every parameter that reads one |
| `services.json` | one service definition: a managed one, with its probes, its stop and restart policy, its hardening and what it speaks |
| `adapters.json` | that engine's adapter: the one statement of its routes Fire reads |
| `artifacts.json` | 39 pins; one archive states what it unpacks to (`unpacked_bytes`, `entries`) |
| `bench.json` | one benchmark profile, whose `require` reads the `load` facts |
| `articles.json` | the engine's article with its buffers, its `api` and its recipes |
| the other eight | the rest of the release, so that this folder is a whole `index/` and can be named by `FIRE_KB_INDEX_DIR` |

Four of the fourteen are byte for byte the files of an earlier fixture (compared with `cmp`): `models.json`,
`classes.json` and `results.json` are release 43's, and `policy.json` is release 53's. They are here a second time
on purpose: a test that reads a release reads one folder.

**Which tests read it.** `tests/kb_compiled_release.rs` reads this folder unless `FIRE_KB_INDEX_DIR` names
another: every model entry, family, policy block and prior row; every recipe through `Recipe`; every service
definition and adapter through `ServiceDefinition` and `AdapterDefinition`; every pin's archive facts.
`tests/discipline.rs` reads the names this release gives its engines, models, services and options, to prove that
none of them is in the sources of the modules the first path's types live in.

**Releases 43, 45 and 53 stay** in the folders beside this one. The catalog's, the planner's and the estimator's
tests read them, and each shows that a release without a later field means what it meant before.

Replace the folder with a newer release when one is needed: compile, sign with a fresh throw-away key, sync,
copy. Never edit a file here.
