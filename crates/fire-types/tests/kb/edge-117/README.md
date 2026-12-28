# Compiled knowledge-base indices, release `edge` 117: workloads, and Smartest ranked by quality for the task

These files were **not written by hand**. They are the fourteen indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the compiled release's bundle:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `3cf94f62213ff05dd96baa64461193e21efc05cb` (`develop`: the merge of "workloads, Smartest by quality for the task, offload margin", the knowledge base's spec K05) |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 117 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (117 is `git rev-list --count` of that commit) |
| Validated | 0 errors, 4 warnings |
| Manifest SHA-256 | `a9e758c285a68e608ed5eee69540cb8f67e1f5826177029b8663aaf5fb37142e` |
| Copied from | `index/` of that release's bundle, `kb-1-edge-117.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/117/index/` |

It is the first release that carries the knowledge base's K05 (Fire's spec F06 §13):

| File | Carries |
|---|---|
| `policy.json` | `intents.workloads` (`chat` the default, `coding` and `agent` at 64 Ki tokens on two sequences with tool calling), `intents.quality` (one metric per task, a factor per basis, the retention metric), and on `smartest` `quality_by_task`, `speed_cap_tps` and `offload_margin`, on `fastest` `offload_never_first` |
| `models.json` | a `basis` on every quality row |
| the other twelve | what the releases between 94 and this one hold, the device shapes and K04's recipe rules among them |

**Which tests read it.** `fire-agent`'s `tests/rankings_unchanged.rs`, which ranks every release fixture for every
profile and intent: this release's rankings are recorded there with it, so a later change that moves one says
so; and `tests/quality_for_the_task.rs`'s test over the release as published.

Replace the folder with a newer release when one is needed: compile it, then copy its bundle's `index/`.
Never edit a file here.
