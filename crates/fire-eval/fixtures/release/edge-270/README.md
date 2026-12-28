# Published KB edge 270

The evaluation harness reads [the signed release](https://github.com/ever-co/fire-kb/releases/tag/kb-1-edge-270)
from `ever-co/fire-kb` commit `698fa53a215aa4d37033f9ae3dda2a445998cb3a`, published 2026-12-16.
The bundle, manifest, detached signature and channel pointer are exact release assets.
The public key in `keys/dev-edge-ci.pub` comes from the KB's edge trust store.

| Check | SHA-256 |
|---|---|
| Manifest | `2cf1b7552d3e63fbd521d951379a54f5dfc89c24a0ba7090929c7060ee47d67e` |
| Evaluation inputs | `c9c742983a3c9d808b829f32d284e92046017cecd93951b4c9deec3d654c4333` |

The harness uses development trust and a clock one second after creation. It checks the signature,
freshness, archive and each file before planning. The adjacent `fixtures/eval/` tree matches the
same KB commit. The seven recorded decisions are unchanged from edge 176.

The tier tests use the separate four-candidate fixture. The full candidate archive is omitted.
The recordings test checks each release fixture against the project's own speech samples.
Keep this directory byte-for-byte intact. To advance the gate, add a new signed release and
copy the matching evaluation folder. See D-F09-168 and D-F09-170.
