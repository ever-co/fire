# A compiled and signed knowledge-base release, `edge` 53

These files were **not written by hand**. They are what the knowledge base's own compiler wrote for one commit,
signed, and copied here byte for byte. The harness syncs them into a scratch state root through Fire's real trust
boundary — signature, roles, freshness, archive hash, every file hash — before it plans anything, so what the
gate plans against is what a machine that ran `fire kb sync` would hold.

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `2c425fe8decbeeb0027e6b4bdc5ad1e59f3bd839` (`develop`: the merge of "the engine's buffers are data", on top of "shared memory keeps its margin once") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <tree> --channel edge --release 53 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (53 is `git rev-list --count` of that commit, the compiler's own default) |
| Signed with | `kb keygen --out-dir <dir> --name eval`, then `kb sign --manifest <dir>/manifest.json --role dev --key-file <dir>/eval.key` |
| Manifest SHA-256 | `345ae79e6b7de9770ea5114b26e1ad9fb5d70c52978bb81d884c225c932b4cfc` |

| File | What it is |
|---|---|
| `kb-1-edge-53.tar.zst` | the bundle: the fourteen compiled indices |
| `manifest.json` | the manifest the signature covers |
| `manifest.json.minisig` | one signature block, role `dev` |
| `latest.json` | the channel pointer the compiler wrote beside them |
| `keys/dev-eval.pub` | the public half of the key that signed it |

**The key.** A throw-away development key, made for this fixture and for nothing else. Its secret half was
deleted as soon as the manifest was signed and was never in a repository. No build of Fire trusts the public
half: the harness names this folder explicitly, as `fire kb sync --kb-keys` does, and a release accepted that
way is marked as development trust.

**The clock.** The release expires fourteen days after it was compiled, as every `edge` release does. The
harness syncs it at a recorded time — one second after `created` — so the gate does not start failing on a
calendar date.

**What it holds.** 45 articles, 39 artifact pins, 10 text model entries in 5 families, one engine article, the
class rules, the intents, thresholds and licences policies, the three prompt templates with 13 prepared
questions and 21 prepared reasons, nineteen prior rows in the results index, the quantisation ladder in the
intents policy, and three recipes — all of them the setup brain's runtime's, none for the engine.

**The same release as the shared fixtures.** The catalog, the memory planner and the estimator are tested
against indices of this release kept in `crates/fire-types/tests/kb/`: the two that changed, in `edge-53/index/`,
and the four that release 53 has byte for byte in common with release 43, in `edge-43/index/`. The harness
cannot use those alone — it needs the signature, the retrieval index and the prompts, which only a whole bundle
has — so it carries this one. A test (`the_release_is_the_one_the_shared_fixtures_were_copied_from`) unpacks this
bundle through the trust boundary and proves each of the six equal, byte for byte, to the index of the same
name it unpacks to. Replace the folders together.

**Release 43 stays** in the folder beside this one: the local API's tests read a run made over it.

**Rebuilding it.** In a throw-away worktree of the knowledge base, check the commit out, run the knowledge base's
rename script over it and commit the result locally: that commit is never pushed, and only gives `git archive` the
tree with the names the knowledge base uses now. Build `kb` from it, `git archive` it, compile it as above with
that release number, that commit and that commit's time (so `created` and `expires` stay what they were), sign it
with a fresh throw-away key, delete the secret half, and replace this folder's files and `keys/dev-eval.pub`. The
manifest comes out with the SHA-256 above; the key, and with it the signature, is new each time.

Replace the folder with a newer release when one is needed: compile, sign with a fresh throw-away key, copy.
Never edit a file here. `.gitattributes` keeps git from touching a line ending, which would break the
signature.
