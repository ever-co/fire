# A compiled and signed knowledge-base release, `edge` 66: the first path

These files were **not written by hand**. They are what the knowledge base's own compiler wrote for one commit,
signed, and copied here byte for byte. The harness syncs them into a scratch state root through Fire's real trust
boundary — signature, roles, freshness, archive hash, every file hash — before it plans anything, so what the
gate plans against is what a machine that ran `fire kb sync` would hold.

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `5cc93d032aa4f7e6ba0da84329b9b502a1e47da3` (`develop`: the merge of "the first path") |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compiled again on 2026-12-12 |
| Compiled with | `kb compile --root <tree> --channel edge --release 66 --commit <that commit> --source-date-epoch <that commit's time> --out <dir>`, by the `kb` tool built from that same tree (66 is `git rev-list --count` of that commit, the compiler's own default) |
| Signed with | `kb keygen --out-dir <dir> --name eval`, then `kb sign --manifest <dir>/manifest.json --role dev --key-file <dir>/eval.key` |
| Manifest SHA-256 | `9b8364d5135cd77fcb4ac91d133c8c28d279639a1a4096dd89a54b11935ce1a8` |

| File | What it is |
|---|---|
| `kb-1-edge-66.tar.zst` | the bundle: the compiled indices, and the two files a recipe names |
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

**Why this release.** It is the first that carries recipes for an engine: the three of the first path —
install, serve, verify — with one variant, for one platform. A plan made against it is made of the actions
those recipes resolve to. On a machine the engine has no variant for, the plan is incomplete and says
`VARIANT_NONE`; the gate holds the ranking for such a machine and expects the plan incomplete.

**The same release as the shared fixtures.** Its manifest has the SHA-256 the shared fixture names
(`crates/fire-types/tests/kb/edge-66/README.md`), and its fourteen indices are, byte for byte, the files of
`crates/fire-types/tests/kb/edge-66/index/`. A test
(`the_release_is_the_one_the_shared_fixtures_were_copied_from`) unpacks this bundle through the trust boundary
and proves each of them equal to the index of the same name it unpacks to. Replace the folders together.

**Releases 43 and 53 stay** in the folders beside this one: the local API's tests read a run made over
release 43, and each of the two is the source of shared fixtures of its own.

**Rebuilding it.** In a throw-away worktree of the knowledge base, check the commit out, run the knowledge base's
rename script over it and commit the result locally: that commit is never pushed, and only gives `git archive` the
tree with the names the knowledge base uses now. Build `kb` from it, `git archive` it, compile it as above with
that release number, that commit and that commit's time (so `created` and `expires` stay what they were), sign it
with a fresh throw-away key, delete the secret half, and replace this folder's files and `keys/dev-eval.pub`. The
manifest comes out with the SHA-256 above; the key, and with it the signature, is new each time.

Replace the folder with a newer release when one is needed: compile, sign with a fresh throw-away key, copy.
Never edit a file here. `.gitattributes` keeps git from touching a line ending, which would break the
signature.
