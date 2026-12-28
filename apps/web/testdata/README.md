# A review made of actions

`first-path.review.json` was **not typed**. It is the `review.json` that `fire plan --intent balanced --brain none
--profile <desktop-16gb>` wrote into a scratch state root, byte for byte: the release is the knowledge base's
`edge` 66 (the fixture `crates/fire-eval/fixtures/release/edge-66`), and the profile is the evaluation's
`desktop-16gb` (`crates/fire-eval/fixtures/eval/profiles/`).

It is here, outside `src/` — whose code names nothing of the knowledge base — and not among the recordings
in `apps/web/fixtures/`, because those are bodies recorded from a
running `fire serve`, and the server's recordings were made before a plan listed its actions. The server
serves a run's review as the stored document, so this file is what it would send for such a run. When the
recordings are made again over a release with recipes, this file goes and the test reads a recording.

To make it again: `fire state init`, `fire kb sync --channel edge --kb-source <that folder> --kb-keys <its
keys>`, `fire plan …` as above, and copy `runs/<run>/review.json`.

# A review a policy left to a person

`policy-refusal.review.json` was **not typed** either. It is the `review.json` that `fire serve` wrote for a run
it was asked for under a controller's `risky_steps: auto`, whose S4 step comes from a `derived` variant (spec F19,
D-F19-85, A-F19-48): the run's review with the `policy_refusal` the host laid into it. The test that makes it,
`through_the_server_a_derived_system_change_waits_with_the_policys_reason_in_its_review` in
`crates/fire-cli/tests/path.rs`, holds what the page draws of this file to what the host writes on every run: the
refusal, and each step's number, recipe, variant and class. A change there fails that test until the file is
written again. The rest is not compared, because it depends on the machine that ran the test: the engine's
archive the fixture packs holds the stand-in engine built for that platform, so a download's size and digest
differ between Windows and Linux, and so do the run's ids and times. This copy was written on Windows:

```text
FIRE_UPDATE_TESTDATA=1 cargo test -p fire-cli --test path through_the_server_a_derived
```

That test also refuses to write a file that holds a path of the machine it ran on. The page's
`src/setup/policy-refusal.test.tsx` draws it (spec F13, A-F13-39).

## `replay/sample/`

A small flow **written by hand for the test of the replay itself** (`src/test/replay.test.ts`, spec F13, D-F13-53):
two readings of status, a sync, a plan request with its body, and a stream of two events marked by the commands
sent. It is not a recording and no page test reads it; the recorded flows are under `fixtures/`.
