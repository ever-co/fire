# A published knowledge-base release, `edge` 176

These files were **not written by hand**, and nothing here was compiled or signed for Fire. They are the assets of
one release as the knowledge base published it, copied byte for byte. The harness syncs them into a scratch state
root through Fire's real trust boundary (signature, roles, freshness, archive hash, every file hash) before it
plans anything, so what the gate plans against is what a machine that ran `fire kb sync` that day holds.

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Release | `kb-1-edge-176`, published 2026-12-13 |
| Commit | `dac73b44f30368092a2056d01927ff4e2ff2a9ce` (`develop`) |
| Compiled and signed by | the knowledge base's own build, with its `edge` key (id `405932B47B907F16`, role `dev`) |
| Manifest SHA-256 | `a2ea3b55ab46d42326a28e51ec4248dec964faba75c9014cd1de5ac49919ab65` |
| Inputs digest | `473616d1cbbf499a4f997055ebcd0e4fb1c9215499ef45db03181150ea8b0434` (the release's own `gate.md`) |

| File | What it is |
|---|---|
| `kb-1-edge-176.tar.zst` | the bundle: the compiled indices, and the files a recipe or a benchmark names (proofs, prompts, the recordings and the image of `bench/clips/`) |
| `manifest.json` | the manifest the signature covers |
| `manifest.json.minisig` | one signature block, role `dev` |
| `latest.json` | the channel pointer the compiler wrote beside them |
| `keys/dev-edge-ci.pub` | the public half of the key that signed it: the one Fire trusts on `edge` (`crates/fire-kb/keys/edge/`) |

**What is not here.** The release's archive of model candidates, `kb-1-edge-176-candidates.tar.zst`, is 16 MB and
is not carried, nor are its reports. The manifest names the archive, and a sync does not need it. The tests of the
unverified tier lay a tier of four candidates beside this release instead: `fixtures/tier/`.

**The trust.** A test names this folder's key explicitly, as `fire kb sync --kb-keys` does, so a release accepted
that way is marked as development trust.

**The clock.** The release expires fourteen days after it was compiled, as every `edge` release does. The harness
syncs it at a recorded time, one second after `created`, so nothing starts to fail on a calendar date.

**Who reads it.**

- The gate (`tests/gate.rs`, `tests/evaluated.rs`; spec F09, D-F09-132 and D-F09-168). The evaluation set of that
  commit is the copy in `fixtures/eval/`, and the gate file's expectations name this release.
- The tests of the unverified tier (`tests/tier.rs`, and `fire-cli`'s `tests/plan.rs`), with `fixtures/tier/`.
- The test of several slots through the built binary (`fire-cli`'s `tests/slots.rs`, D-F09-130). The release holds
  every model type that test serves on a Windows x64 processor: text, embeddings and speech by llama.cpp, speech to
  text by whisper.cpp, images by stable-diffusion.cpp, with a benchmark profile per slot and its clips.

**The recordings.** `bench/clips/speech-en.wav` and `speech-en-3s.wav` are the knowledge base's own: its text, read
by a synthetic voice, which its `NOTICE` names. `tests/recordings.rs` holds every release fixture to that.

**Replacing it.** Take a newer published release: `gh release download <tag> -R ever-co/fire-kb`, the four files and
the key above. Then record the gate file's expectations again (D-F09-35). Never edit a file here. `.gitattributes`
keeps git from touching a line ending, which would break the signature.
