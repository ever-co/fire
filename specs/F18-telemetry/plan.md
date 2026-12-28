# F18 — plan

How [spec.md](spec.md) is built in M7.

## Where the code goes

| Where | What |
|---|---|
| `crates/fire-types/src/telemetry.rs` | `Sample`, `Minute`, `TelemetryEvent`, `SharingStatus`, `ShareEnvelope`, `ShareRow`, `ShareAnswer`, `Receipt`; their schemas; `ShareRow` follows the knowledge base's row schema field for field less the five fields of D-F18-12 step 2, closed, with a contract point in the cross-repository drift test (as D-F06-33 did for the row) |
| `crates/fire-telemetry/src/sample.rs` | the sampler: a thread, a tick, a budget; the readers behind traits (`DeviceReader` over F02, `SystemReader`, `ServiceReader` over F10) with fakes |
| `crates/fire-telemetry/src/usage.rs` | the `TimingSink` given to F11; per model and minute counters and fixed-bucket histograms |
| `crates/fire-telemetry/src/store.rs` | day files, the 64 MiB cap, pruning at the day's turn and at start, all through `fire-state` |
| `crates/fire-telemetry/src/events.rs` | append with `seq`, the cursor read, `gap` |
| `crates/fire-telemetry/src/metrics.rs` | the text format of D-F18-6, written by hand (a few dozen lines; no metrics library is needed for one exporter) |
| `crates/fire-telemetry/src/series.rs` | D-F18-7 over samples or minutes |
| `crates/fire-telemetry/src/share/eligible.rs` | D-F18-10 and D-F18-11 over `BenchRecord`, the config and the receipts |
| `crates/fire-telemetry/src/share/scrub.rs` | D-F18-12, a pure function; the coarse fingerprint |
| `crates/fire-telemetry/src/share/send.rs` | envelopes per release, the preview string, `ShareTransport` (`post(url, body) -> answer`) over `fire-net` with a recording fake, back-off |
| `crates/fire-telemetry/src/share/receipts.rs` | `receipts.jsonl`, `state.json` |
| `crates/fire-server` | starts the sampler and the sender with `fire serve`; mounts the routes of D-F18-16 |
| `crates/fire-cli` | `fire share`; exit 27 |
| `services/stats-ingest/src/contract.rs` | the envelope, the answer, the codes |
| `services/stats-ingest/src/validate.rs` | D-F18-17 steps 1–5, over releases synced with `fire-kb` |
| `services/stats-ingest/src/store.rs` | `incoming/`, `rejected/`, `published/` on the volume; retention (D-F18-19) |
| `services/stats-ingest/src/limit.rs` | the in-memory rate limit under a keyed hash |
| `services/stats-ingest/src/http.rs` | the listener: standard-library sockets and `httparse`, as `fire-server` is, with its limits; TLS ends at the ingress |
| `services/stats-ingest/src/publish.rs` | D-F18-18 steps 1–4 and the pull request's body as a file |
| `services/stats-ingest/src/main.rs` | `stats-ingest serve` and `stats-ingest publish` |
| `services/stats-ingest/deploy/` | the container file and the scheduled job's script that runs `git` and the code host's command-line tool for steps 5–6 (the deployment itself is kept outside this repository) |
| `docs/privacy.md`, new `docs/telemetry.md`, `docs/local-api.md`, `docs/cli.md` | what is kept, what is shared, the preview, the feeds |

`stats-ingest` is a workspace member that is never shipped, as `setup-brain` is. It depends on `fire-types`,
`fire-kb`, `serde_json`, `sha2`, `httparse`.

## Order of work

1. Types first, under F01 (`AR-F01-42`, with F17's `AR-F01-40`).
2. Local telemetry: sampler, usage sink, store, events, metrics, series; the routes. Needs `AR-F02-40`,
   `AR-F10-40`, `AR-F11-40` — each a small change in its own crate, made with this step or just before it.
3. Sharing: eligibility, scrub, preview, receipts, sender, `fire share`, the routes. Needs `AR-F03-42`,
   `AR-F03-41`, `AR-F06-41`.
4. `services/stats-ingest`: contract, validation, store, limit, listener; the loopback test A-F18-16.
5. The daily job and its deployment (the volume, the token, the scheduled job, the hosts once they are named).
6. Fire first: `PriorBasis` gains `measured` (`AR-F06-42`), because the knowledge base may not publish a word
   Fire does not read. Then in `ever-co/fire-kb`: `KR-80`, `KR-81`, `KR-82`. Then Fire's
   `AR-F06-40` (the row's coefficients) after the knowledge base reads them — Fire may not write a field the
   signed schema refuses. Both halves are the rule of the two repositories' order.

Steps 2 and 4 can run in parallel; 3 needs 1; 5 needs 4.

## Risks

| Risk | What is done about it |
|---|---|
| A leak through a field nobody thought of | the shared row is a closed type; a fixture test diffs the scrubbed row against the record field by field; the preview is the bytes; the docs list every field |
| Poisoned rows skewing priors | the release check, the conditions, the outlier rule, medians not means, a minimum row count before a measured prior, and the knowledge base's review of anything but rows |
| The ingest's host behind the password gate | sharing waits and says so; the demo uses a loopback ingest; the hosts are not decided here |
| Card readers unproven on real hardware | absent, never zero; fixtures; per-family proof on test machines |
| Disk growth on a busy machine | per-minute aggregation instead of per request; the daily cap; the retention windows |
| The sampler slowing inference | one tick in 200 ms every 10 s; readers opened once; skipped when over budget |
