# Compiled knowledge-base indices, release `edge` 103: one card named, a check that reads the answer, Linux CUDA

These files were **not written by hand**. They are the fourteen indices of one release, exactly as the knowledge
base's own compiler wrote them, copied byte for byte out of the compiled release's bundle:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `1e44b1bec134caa436c9e6261edb0b987975b1de` (`develop`: the merge of "the plan's card named, a check that reads the answer, the Linux CUDA build") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <the tree> --channel edge --release 103 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (103 is `git rev-list --count` of that commit, the compiler's own default) |
| Validated | 0 errors, 3 warnings |
| Manifest SHA-256 | `fbc428d75076ed3ea62105e910b25df1b3dad313f718700abe16833b8e9c1c14` |
| Copied from | `index/` of that release's bundle, `kb-1-edge-103.tar.zst`: the files `fire kb sync` unpacks to `<state root>/kb/releases/103/index/` |

It is the first release that uses the device shapes (Fire's specs F04 §12a, F10 §10.2; the knowledge base's K03):

| File | Carries |
|---|---|
| `services.json` | the first engine's definition with `devices`: CUDA by UUID in `CUDA_VISIBLE_DEVICES`, Vulkan by the loader's position in `GGML_VK_VISIBLE_DEVICES`, Metal one device |
| `recipes.json` | `serve` variants that state their backend; `install`, `serve` and `verify` variants for Linux CUDA 13.5 (x86-64, 64-bit ARM) and 12.8 (x86-64), the install unpacking the runtime archive's folder beside the program (`also_into`); `verify` asking for a known one-word answer in the answer or the reasoning (`contains_any`, `or_paths`) |
| `artifacts.json` | the six Linux CUDA archives, pinned by the release API's size and digest |
| `articles.json` | the NVIDIA class articles and the device guide saying what is installed and named now |
| the other ten | what the releases between 94 and this one hold |

**Which tests read it.** `fire-agent`'s `tests/devices.rs` (spec F04, A-F04-55; F06, D-F06-43): on the written
servers with two NVIDIA cards the plan installs the CUDA 12.8 build from two archives and names its card by UUID
in `CUDA_VISIBLE_DEVICES`; on a derived machine with two cards on Vulkan, by the Vulkan UUID for
`GGML_VK_VISIBLE_DEVICES`; on one card, nothing. The profiles are never evidence about hardware.

**The earlier releases stay** beside this one, and the tests that read them read them unchanged: every action
and every ranking recorded over them is what it was (A-F04-47, A-F09-40). This release has no outcome recorded
there, and is not held to one.

Replace the folder with a newer release when one is needed: compile it, then copy its bundle's `index/`.
Never edit a file here.
