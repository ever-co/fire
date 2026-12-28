# `m5-rerun` — what the Fire of milestone 5 answered the `setup-rerun` flow: an older Fire

This is the set `setup-rerun` as it was recorded on 2026-11-17, kept under a name of its own when that set was
recorded again on 2026-11-20 (spec F20, §9.11). Its files are the ones recorded then, byte for byte;
`recording.json` still names the set `setup-rerun`, and the note below is the note of that day. It is kept for what
only an older Fire can show:

- **a Fire that serves none of the dashboard's own parts.** Its status names no `alerts`, `capabilities`,
  `services_write`, `service_logs`, `models`, `residency`, `usage`, `benchmarks`, `telemetry_series`, `settings`,
  `update` or `sharing`: the dashboard over it must say so of each part and ask for none of them (spec F14,
  A-F14-5; `src/dashboard/dashboard.test.tsx`). Today's Fire serves them all;
- **a benchmark with no figure for generation.** The stand-in engine answered three tokens at once, and here they
  reached the client within one millisecond: the test of generation says `TOO_SHORT` (spec F13, D-F13-94;
  `src/setup/second-run.test.tsx`). The sets recorded since have the stand-in generating, and a figure.

Like `edge-*` and `beta-empty` it is the state of another build, and the recording-drift gate does not record it
again or compare it: no Fire of today answers like this, which is the point of keeping it.

## The note of 2026-11-17, as `setup-rerun`

| | |
|---|---|
| Fire | a server with F12 D-F12-90 … D-F12-96 and F09 D-F09-115, version 0.1.0, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`: the first path's release (`crates/fire-cli/tests/path.rs`), development trust |
| Recorded | 2026-11-17, on Windows 10, through the development forwarder, `fire serve` with its `Host` |
| The machine | the first path's recorded profile (`desktop-16gb`) with `--profile`, swapped during the flow for another recorded profile of the evaluation set (`profile-another.json`, F12 D-F12-82) |

*Recorded again* on 2026-11-17 from a server with F12 D-F12-92 and D-F12-93 — a new plan closes every older one nobody approved, and `setup.run_id` names the newest setup run — D-F12-96 — `brain.selected` is absent until a brain is chosen — and F09 D-F09-115 — a slot the brain with no model decided is on the rung `default`. Nothing in this folder was typed or trimmed.

How it was made:

```text
FIRE_RECORD_FIXTURE=<apps/web/.state/rerun> \
  cargo test -p fire-cli --test path the_recorders_fixture -- --ignored --nocapture
fire kb sync --kb-source <…>/bundle --kb-keys <…>/keys --state-dir <…>/state
fire setup --intent balanced --yes --consent large_download --brain none --profile <…>/profile.json \
  --artifact-source <…>/source --os-standin <…>/os --state-dir <…>/state
fire serve --port 0 --json <the fixture's arguments>
FIRE_STATE_DIR=<…>/state FIRE_WEB_API_PORT=<fire's port> pnpm --filter ever-fire-web dev
pnpm --filter ever-fire-web record --flow setup-rerun --through <the forwarder's port>
```

The root was set up from the command line before the server started (`DONE`), so the server serves its
configuration from the start. The one pause was answered by copying `profile-another.json` over the
`profile.json` the server was started with — the stand-in's machine changing (D-F12-82).

What it shows: the reads the page makes on a load of a root that is set up (`load.*`); `status-done` without
`rerun`; after the swap, `status-rerun` with `setup.rerun` — `reason: PROFILE_CHANGED`, `planned_for` (the
fingerprint the published run's `PROBE` line records) and `now` (the swapped profile's); the published run's
record, whose intent and workload the page copies; `plan-again` (`202`), for which the server saves the profile
first, so that the new run and the class (`machine-class-new`) are the swapped machine's; and the new run's
documents in review.
