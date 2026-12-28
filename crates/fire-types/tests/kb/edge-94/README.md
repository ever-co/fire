# Compiled knowledge-base indices, release `edge` 94: every family runs a whole plan

These files were **not written by hand**. They are the fourteen indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the compiled release's bundle:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `640580a56c54205f02ebad4c8e5330a88a1a3374` (`develop`: the merge of "every family runs a whole plan") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 94 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (94 is `git rev-list --count` of that commit, the compiler's own default) |
| Validated | 0 errors, 3 warnings |
| Manifest SHA-256 | `d7a7e9bffff3df5125f16047ecd69e6cbd27d745d425ac5acdeaf2b71ed7a1d4` |
| Copied from | `index/` of that release's bundle, `kb-1-edge-94.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/94/index/` |

It is the first release that uses the four shapes of the knowledge base's K01 (Fire's specs F04 §12, F06 §12,
F09 §11, F10 §10.1):

| File | Carries |
|---|---|
| `services.json` | the first engine's definition with a program per system (`exec.bin`), and the layer count passed only in a split |
| `recipes.json` | `install` variants that state their backend, two Windows CUDA variants that unpack two archives into one folder (`also`), and `serve` and `verify` variants for Linux x64 and arm64 (processor, Vulkan), macOS arm64 (Metal) and x64, Windows CUDA; `serve` reads `plan.layers_on_device` and `plan.split` |
| `artifacts.json` | the Windows CUDA 13.5 and 12.4 archives and their runtime archives, pinned by the release API's size and digest |
| `articles.json` | the engine article and the NVIDIA class articles saying what is installed now |
| the other ten | what the releases between 75 and this one hold |

**Which tests read it.** `fire-agent`'s `tests/families.rs` (spec F09, A-F09-41): on a profile of each family
(`crates/fire-agent/tests/profiles/`, written from this repository's recorded and written ones and never evidence
about hardware) the plan lists the install, the model, `serve` and `verify`, with the build, its backend, its
archive or archives and the program for that system; on an 8 GiB card a split hands the engine the plan's layer
count.

**The earlier releases stay** beside this one, and the tests that read them read them unchanged: every action
and every ranking recorded over them before the shapes is what it was (A-F04-47, A-F09-40). This release has no
outcome recorded there, and is not held to one.

Replace the folder with a newer release when one is needed: compile it, then copy its bundle's `index/`.
Never edit a file here.
