# Compare local setup models

This Linux x86-64 test measures the **setup planner**. It stops at REVIEW.
It neither applies the proposed installation nor measures the model the plan would
serve. For the latter, use the [offline installation check](../../docs/live-brain.md).

## Controls

Use a development-signed release and its independently verified public key. Keep the
same target profile, release, intent, candidate set and CPU engine for all four
measurements within a case. Leave the served model unspecified. Run one case at a time with
no competing inference, VM or build. The host must meet each brain's RAM and CPU
minimums independently of the target profile. The test probes the host, validates
the policy, filters to CPU and uses the ordinary model verifier, private engine
launcher, schema-constrained inference, planner and journal.

| Test selection | Input |
| --- | --- |
| `none` | Deterministic KB defaults, no inference |
| `brain.minicpm5-2b` | MiniCPM5 2B Q4_K_M catalogue choice |
| `brain.qwen3-5-4b` | Qwen3.5 4B Q4_K_M catalogue choice |
| `control.qwen3-5-9b` | Optional Qwen3.5 9B Q4_K_M development control |

The last case is compiled only into the ignored test. It starts with the 4B CPU
configuration and uses the signed 9B weight pin from the same development release.
It requires an unrestricted, non-gated model and checks available RAM for the
larger weights plus the 4B reserve. No production launch option, catalogue entry or
boot image is changed by this experiment. Skip the control when the host lacks
headroom or the release lacks the pin.

## Reproduction

Use an immutable live root containing `kb/` and `blobs/`. Provide additional
preloads under their verified SHA-256 filenames in a separate directory. Allow
scratch space for a private copy of the largest writable preload. Use the same
source checkout to build the CLI and the test. The supplied development keys
must match the signed release. From the Fire workspace root in Bash, run

```bash
set -eu
export FIRE_LIVE_ROOT=/absolute/path/to/live-root
export FIRE_LIVE_EXTRAS=/absolute/path/to/additional-blobs
export FIRE_COMPARE_PROFILE=/absolute/path/to/fire-kb/eval/profiles/desktop-16gb.json
export FIRE_COMPARE_INTENT=balanced
keys=/absolute/path/to/dev-public-keys
lab=$(mktemp -d)
echo "Results in $lab"
export CARGO_BUILD_JOBS=1
cargo build --locked --config 'profile.dev.package.sha2.opt-level=3' -p fire-cli --bin fire
fire=${CARGO_TARGET_DIR:-target}/debug/fire
for id in none brain.minicpm5-2b brain.qwen3-5-4b control.qwen3-5-9b
do
    export FIRE_COMPARE_BRAIN="$id" FIRE_STATE_DIR="$lab/$id"
    "$fire" state init --json
    "$fire" kb sync --channel edge --kb-source "$FIRE_LIVE_ROOT/kb" --kb-keys "$keys" --json
    cargo test --locked --config 'profile.dev.package.sha2.opt-level=3' -p fire-cli --bin fire \
        live::comparison::compare_local_planner -- --ignored --exact --nocapture
done
```

The test defaults to `balanced` and accepts the five `fire plan --intent` values.
Only the ignored measurement test reads this override. The test writes
`comparison.json` in each state root before checking the verdict.
The run folder named by `run_id` also contains `review.json` and `journal.jsonl`.
Inspect both when a case fails. Reusing the production four-minute inference
deadline preserves timeout evidence. The test requires a locally validated action
from each model for both the check and planning prompt. A timeout followed by a KB
default must not be scored as a successful model answer.

## Interpretation

- Check identical `kb_release`, `profile_hash`, `intent` and eligible candidates. Compare
  the chosen artifact, rank, `chosen_by`, `rung`, refusal or abstention, and the
  proposed `actions_sha256`. Agreement with rank one alone does not establish quality.
- Compare each reason with the chosen card's `memory.devices`, supported context,
  throughput evidence and constraints. A fitting plan can have an incorrect explanation.
- Inspect `calls[].purpose`, `kind`, `model`, `outcome`, `action`, `leaves_machine` and
  `usage`. Do not count estimates from the deterministic baseline as generated tokens.
  Wall time runs from planning through REVIEW, including verification and startup,
  excluding the preliminary host probe, sync and service shutdown. It can vary with
  storage, page cache, CPU load and the cost of snapshotting writable preloads.
- One profile and a single sample measure this case only. Use a larger
  suite before deciding which model best explains hardware trade-offs or tunes engines.

## What the comparison supports

Measured with recorded and derived machine profiles, on a CPU, one sample a case. These are results of the planning
test, not of a model's quality in use.

- The deterministic plan of the knowledge base is the quickest and needs no model. It stays available offline, and
  the plan falls back to it when a model gives no valid answer in time.
- With the current planning template the 2B, 4B and 9B models all answer the diagnostic and choose a candidate that
  fits. An explanation can still be wrong when the choice is right, so estimates, file names, the action list and the
  final fit check stay authoritative.
- The 9B control takes longer and uses more memory than the 4B for the same choice. Nothing measured here supports a
  larger model in the base image. The 4B stays the default, with the optional 2B for machines with less memory.
- Peak resident memory of the inference process, about 2.8 GiB for the 2B, 4.7 GiB for the 4B and 8.7 GiB for the
  9B, can exceed the signed minimum of weights plus reserve. The minimum is an admission check, not a promise of a
  comfortable run.
- Every eligible text candidate in these profiles uses one engine. The test does not show how the models compare on a
  choice between engines, on failures during an installation, or on tuning.

A general ranking of the models needs more profiles, engines, intents and samples.
