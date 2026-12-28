# Compiled knowledge-base index, release `edge` 45: the policy

This file was **not written by hand**. It is the policy index of one release, exactly as the knowledge base's own
compiler wrote it, copied byte for byte out of the compiled release's bundle:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `e33f79c8047a0ceb88bfafb58e5ade622fa0dc32` (`develop`: the merge of "the processor's margin is kept once") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --channel edge --release 45 --commit <that commit> --source-date-epoch <that commit's time> --root <the tree> --out <dir>`, by the `kb` tool built from that same tree |
| Copied from | `index/policy.json` of that release's bundle, `kb-1-edge-45.tar.zst`: the file `fire kb sync` unpacks to `<state root>/kb/releases/45/index/policy.json` |

It is the first release compiled from `develop` whose thresholds policy states `headroom.processor_gib`: the memory
left unused in system memory when the processor is the device the model runs on. Release 43, in the folder beside
this one, is the last that does not, and it stays where it is: every test that reads it shows that a release
without the key means what it meant before.

Only this one index is here because it is the only one of the six that differs in what Fire reads. `models.json`,
`artifacts.json`, `classes.json` and `results.json` of release 45 are byte for byte the files of release 43
(compared with `cmp`), so a test that needs the class rules or the catalog beside this policy reads them from
`../edge-43/index/`. `policy.json` differs from release 43's in one line, the key itself. `articles.json` differs in
the text of two guides, which no test here reads.

Replace the file with a newer release's when one is needed: copy, never edit.
