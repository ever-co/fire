# A small tier of model candidates

Four real candidates of the knowledge base's unverified tier (spec F03 §12.4, F09 D-F09-142), so that a test reads a
tier and not a 16 MB download. The knowledge base's own tools wrote both files, for its commit
`1a9c5563d389c4dcee785bc103340904583d24c2` (release 368 of that time), and they are copied here unchanged.

| File | What it is |
|---|---|
| `kb-1-edge-368-candidates.tar.zst` | the tier's archive: four candidates, 15 builds, read from the hub on 2026-11-20 |
| `candidates.json` | the `candidates` block of that release's manifest, which names the archive with its size and hash |

| Candidate | Why it is here |
|---|---|
| `unsloth/Qwen3.5-9B-GGUF` | planned like a curated model, permissive |
| `bullerwins/translategemma-4b-it-GGUF` | no curated model to plan it like, a class that asks an acceptance |
| `inception42/Jais-2-8B-Chat-GGUF` | gated, permissive |
| `neo-saket/vidya-kisan-2b` | the hub's tag `other`, a licence named on its card, research only |

Each line is what the knowledge base published, not an invented one: the tier of the published release beside this
folder (`fixtures/release/edge-176`) holds the same four lines, byte for byte.

**How a test uses it.** `fire_kb::test_support::write_with_tier` writes the published release to a scratch folder
with this block in place of its own: the bundle byte for byte, every other block of the manifest as it was
published, the archive under the name that release gives its tier, and the manifest signed by a test key made in
memory. The test then syncs that folder through Fire's
trust boundary and fetches the tier through it, as `fire kb sync --candidates` would.

**How the archive was made.** `kb candidates build` writes a tier only from a cache of the hub's answers. The cache
was written from the four repositories' own lines of the committed tier, and `build` over it gave the four lines
again, byte for byte and in the same shards.

Never edit a file here. `.gitattributes` keeps git from touching a line ending, which would break the hash.
