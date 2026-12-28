---
title: "Run the setup brain from live media"
description: "How the Live image selects and verifies local inference runtimes, recovers from GPU failures and checks an offline installation."
---

The setup brain is a short-lived client of Fire's signed knowledge base. It answers
constrained questions about the candidates the planner has already admitted. It has no
shell, package manager or authority to invent an installation step. Fire still checks
the answer against the action schema and the hardware constraints. Approved setup uses
the existing recipe executor and undo log.

## Image contract

| Location | Purpose |
| --- | --- |
| `$FIRE_LIVE_ROOT/kb/` | Signed compiled release with manifest, signature and release archive |
| `$FIRE_LIVE_ROOT/blobs/<sha256>` | Immutable GGUF and runtime archives named by lowercase digest |
| `$FIRE_LIVE_EXTRAS/<sha256>` | Optional preload directory, including models selected during creation |
| `$FIRE_STATE_DIR` | Per-installation writable state, KB, references, journals and downloads |
| `$TMPDIR` | Private scratch on an executable Linux filesystem, with space to unpack the runtime |

Set the two media variables to absolute paths. Leave `FIRE_LIVE_EXTRAS` unset for an
image without extras. The base image must be immutable for the whole session. The
launcher controls these roots and the scratch filesystem. Do not mount writable
untrusted data over binaries, libraries, KB trust keys or the base model.

The signed release supplies `files/brains/live.json`. Its version is
`ever-fire/live-brain@1`. Each entry in the ordered `brains` array binds an existing
local catalogue `id` to a signed `model` artifact, a `memory_reserve_bytes` allowance and
a `max_layers` bound. Each platform `variant` names a backend, Rust OS and architecture,
a signed archive, its relative binary and a tokenized argument vector. The supported
parameters are `{model}`, `{host}`, `{port}` and `{alias}`. A Vulkan variant also declares
a minimum Vulkan version such as `1.2`, a list-devices argument vector, a device prefix and the
`{device}` and `{layers}` parameters. The launcher passes arguments directly to the
child. The archive is verified during copying, then extracted with the bounded recipe
reader in a fresh scratch directory.

For a runtime that supports only some setup models, list its model artifact IDs in
`variants[].models`. Omit this field for a runtime reviewed for every listed model.
An empty list, `null`, an unknown ID or a duplicate ID is invalid. The same OS,
architecture, backend and artifact combination can appear only once. Every model needs
a CPU launcher. Sign a new release to change eligibility or priority. Copying an
executable to the stick cannot make it eligible.

The current CPU and Vulkan builds are two separate llama.cpp archives. A second
engine needs a reviewed local server and probe contract, a verified archive with all
required libraries, compatible weights and successful strict JSON-schema responses.
An engine offered by the installation catalog does not acquire these permissions.

The image creator includes the preferred model and CPU runtime. The Vulkan archive
allows acceleration without CUDA. A smaller brain can be preloaded for low-memory
machines. A Vulkan loader and a working vendor driver or Mesa ICD are still required.
The normal CPU path is independent of the Vulkan loader.

## Boot and diagnosis

Run as the normal live user. Set the state root and media paths before starting Fire.
For a release signed by a key built into this Fire, a typical local session is

```sh
export FIRE_LIVE_ROOT=/usr/lib/ever-fire-live
export FIRE_STATE_DIR=/run/fire-state
fire state init
fire kb sync --kb-source "$FIRE_LIVE_ROOT/kb"
fire brain test --brain local --json
fire plan --intent balanced --json
```

The diagnostic is optional. It asks for the first of two named test candidates and
requires a validated `propose_slot` for `check.first`. A valid JSON report contains the
model identity, the action and usage. Diagnostics and the chosen backend go to
standard error. Neither a device listing nor a successful health check counts as a
model answer. The first call may have to read several gigabytes over USB before
inference begins.

For a **development fixture only**, use the matching `--channel edge` and
`--kb-keys <development-public-key-directory>` on the local sync. This sets development
trust. Do not bundle a development key override in a release launcher. Release
freshness, trust and anti-rollback checks remain those of `fire kb sync`.

Start the regular desktop against `fire serve` after sync. Local planning is the live
default when no choice is stored. The desktop's plan worker, the CLI and the setup
executor call the same opener. An explicit `--brain none`, a stored `none`, or a chosen
provider takes priority. Use `fire brain set local` for a stored choice visible in the
brain list. `--brain-id` on that command pins the setup model instead of trying the
eligible entries in order.

## Selection and recovery

1. Probe the running host, even for a request using a recorded target profile. Require
   the signed catalogue minimums and enough available RAM for the weights plus their
   reserve. Try the next provisioned model if the first is absent or too large.
2. Verify immutable weights in place. Snapshot writable extras before use. Verify the
   selected engine archive, including its length, and unpack it privately.
3. Consider only physical AMD, Intel or NVIDIA devices with an enumerated Vulkan backend
   and sufficient API version. Match each physical name to exactly one runtime
   device, and each runtime device to exactly one physical name. A single device
   with a different name does not qualify. Use the matched runtime's own index.
   Prefer the largest safe layer count after the signed reserve. Shared heaps are capped at available
   system RAM. Missing or ambiguous evidence takes the CPU path.
4. Bind the child to loopback. Poll health for up to two minutes. Send only the local
   chat-completions request, with no credential or redirect. The default live inference
   budget is four minutes on cold CPUs. Generation is bounded to 192 tokens and
   requires the strict F07 action schema. The F07 validator checks the result.
5. On failure reap the child before retrying the same question. Try each compatible
   Vulkan archive in signed order, followed by each compatible CPU archive in signed
   order. Reuse a working child. If all fail, automatic planning uses the deterministic
   KB defaults. A diagnostic reports failure. The child and scratch files are owned by
   the planning operation.

## Installing a served model offline

Use the ordinary review and approval path. A setup fetch looks in the state store first,
then on the immutable medium and in optional preloads. On an empty writable store the
preloaded file is hashed as it is copied in. An image that exposes the immutable blobs
through a writable state overlay avoids a second copy of the weights. Keep download
staging and the destination store on the same filesystem for atomic publication.
References stay writable and private. Every existing blob is rechecked before a fetch
accepts it. A digest or size mismatch is an error. Missing blobs follow the normal
approved host and download policy. Optional preloads never silently grant consent.

The setup brain and the served model are separate choices. A planner may select a
different, larger model that needs a download. To exercise a fully offline path, select
a model and engine whose **entire** approved artifact set is present. A standalone USB
machine can still lack enough space, CPU features or memory to serve a chosen build.

## Acceptance checks

On Linux, `cargo test --locked -p fire-cli --bin fire live::` exercises the real child
supervisor, archive verification, startup, loopback HTTP and response validation with
test executables. These tests require Python 3 and use no external service. For a
real comparison with a development-signed KB and pinned weights, follow the
[setup model evaluation](https://github.com/ever-co/fire/blob/develop/specs/F22-live-brain/comparison.md).

The development fixture test in `specs/F22-live-brain/offline_smoke.py` runs
the diagnostic and the normal planner, then a separate setup using the same model with
an empty alternate download source. It creates a private state root, approves the
fixture's ordinary local installation and large-file consent, and requires the
requested one-word reply from the local chat API. It shuts down the service,
revokes the temporary key and discards the private state. Use only a development fixture whose
public key and provenance you have checked. Avoid concurrent inference jobs, since
setup also benchmarks and tunes the engine.

```sh
python3 specs/F22-live-brain/offline_smoke.py \
    --fire /path/to/fire --image /path/to/live-root \
    --test-keys /path/to/development-public-keys --channel edge \
    --model model.qwen3-5-4b
```

For diagnosis, after local sync with a development fixture, the equivalent
installation gate can be run with an empty directory as its only alternate source.
In an isolated test state only, after reviewing the plan, run

```sh
mkdir -p "$FIRE_STATE_DIR/empty-source"
fire plan --intent balanced --model model.qwen3-5-4b --json
fire setup --brain none --intent balanced --model model.qwen3-5-4b \
    --yes --consent large_download --artifact-source "$FIRE_STATE_DIR/empty-source" --json
```

The second command skips repeating the previous planning inference. Its journal
must show successful `fetch`, `unpack`, service start and HTTP generation checks.
A full setup also needs to finish benchmarking, tuning and activation before a
separately started `fire serve` can offer the configured model.

- Sync the same signed bundle into two fresh state roots. Run `brain test` and a plan
  in each. Check the backend message, a nonempty action, actual usage and the run log.
- Run a plan with `--brain none` and check that no child starts. Repeat without usable
  Vulkan devices and verify a measured CPU answer.
- Test an ambiguous or software-only GPU listing, a failed GPU start, unavailable
  weights, insufficient RAM, a truncated archive and a wrong digest. No corrupt input
  should be executable, and a failed diagnostic must not claim validated inference.
- Compare the files before and after approved setup. Confirm that the setup child is
  gone before measuring the served engine. On overlay media check that no multi-GB
  weight file was copied into the upper layer.
- Record GPU use and timing on physical hardware separately. A CPU result under WSL or
  an emulated firmware boot does not establish acceleration on a target PC.
