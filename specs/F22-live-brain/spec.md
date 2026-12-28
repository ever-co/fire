# F22 · A local setup brain on live media

Status: implementation contract. Extends F03, F04, F05, F07 and F09.

See the [implementation and qualification plan](plan.md).

## User outcome

A PC can come up without networking, plan with a model built into its boot medium, and
install the same model for an ordinary request. The setup process stops before the served
model is benchmarked. A machine unable to run the setup model can still produce a plan.

## D-F22-1 · Authority and layout

The launcher initializes a private state root and syncs a signed KB bundle through the
normal trust checks. An absolute `FIRE_LIVE_ROOT` selects live mode. Its `blobs/` directory
and optional absolute `FIRE_LIVE_EXTRAS` directory contain regular files named by lowercase
SHA-256. The base image is immutable. A writable overlay can expose these files under
`store/blobs` with private per-state references. No USB path, untrusted filename, model
output or unsigned preference supplies an executable, address or argument vector.

The installed and verified KB release supplies `files/brains/live.json`, schema
`ever-fire/live-brain@1`, ordered local brain ids, model pins and platform variants. A
selected brain must be local, reference the same weight file as its compiled catalogue entry
and satisfy all known minimums. A missing or malformed policy cannot enable a process.
Explicit `none`, a provider choice and a persisted selection take precedence over the live
default. Outside live mode the command retains its previous selection semantics.

## D-F22-2 · Verified files

Before launch verify every model and archive against the active release's signed artifact
list using both size and SHA-256. Decline links and special files. Keep immutable model
weights in place. Copy the executable archive into private scratch, verify the copy and
unpack through the bounded recipe archive reader. Only the declared relative binary inside
the resulting tree can run. Never accept a pre-extracted program from writable media. Do
not execute through a shell. Normal installation fetches retain their existing license,
consent and trust checks. Missing files may use the approved download path. A corrupt file
is an error, never a successful cache hit.

## D-F22-3 · Selection, lifecycle and recovery

1. Probe the actual machine. Check RAM, catalogue minimums and the presence of the signed
   model. Prefer the ordered eligible brain, with a smaller provisioned model when needed.
2. Consider Vulkan only when both the hardware probe and the verified runtime enumerate
   a compatible physical device. Exclude software devices. Use the signed memory reserve,
   available memory and layer cap. Integrated memory is a shared budget. Never guess a
   device number on an ambiguous machine.
3. Start on a fresh loopback port with the signed argument vector. Restrict HTTP to that
   loopback port. Bound startup and calls. Perform the real F07 constrained question and
   require a schema-valid answer. A listed adapter or open socket alone proves nothing.
4. On process failure or an unavailable GPU retry with an independent CPU launch. On
   exhaustion report the reason and use the KB defaults. Report only public model ids,
   backend, layer count and outcome, never prompts, credentials or paths.
5. The planning operation owns the process and its scratch directory. On return or failure
   reap the process, releasing resources before benchmarking. No second process starts in a
   normal execution pass unless the agent asks another question.

## Tasks and evidence

- Implement verified direct reads and store fallback. Cover empty, valid, corrupt, symlink
  and wrong-size sources and preserve normal installations.
- Reuse the restricted loopback transport from the evaluation harness. Exercise address
  rejection, wrong ports, server failure and cleanup.
- Wire CLI and desktop planning, explicit choices, hardware eligibility and CPU retry.
  Test bounded offload and software-only enumeration.
- Run a real signed local release offline, retain evidence of a validated decision, then
  repeat with the GPU disabled and with too little memory. Verify the setup process is gone
  before the first served request and repeat setup with a second private state root.
  Physical acceleration and timing require measured results on supported hardware.

## D-F22-4 · Backend recovery and comparative evaluation

The ordered runtime list is a set of signed launch recipes. Keep only the host's OS
and architecture, a signed locally available archive, a model the recipe supports,
and compatible hardware. An ineligible alternative must not suppress the baseline
CPU runtime. For Vulkan, require an unambiguous one-to-one match between the physical
probe and the runtime device list. Do not select a GPU by ordinal alone, even on a
single-adapter host. A software adapter, an ambiguous name or an inadequate budget
leaves the CPU available.

Accept the signed device prefixes defined in the KB schema, including an internal
underscore or hyphen. The first byte is an ASCII letter, the prefix is at most 32
bytes and the device index that follows it is canonical decimal. Require a numeric
major and minor Vulkan API floor before considering a runtime.

Exercise the normal lifecycle with test-only local executables and a real loopback
socket. Include a child that exits before readiness and one that accepts a request
but fails inference. Require the previous child to have exited, the same question to
reach an independent CPU launch, a validated answer and no surviving child. Confirm
that a repeated question reuses the working CPU and never starts the failed GPU again.
This tests the supervisor and the fallback decision. It does not measure a GPU.

Compare deterministic KB planning with provisioned 2B and 4B brains. Use one signed
release, a common target profile, the same intent and candidate set, isolated user
state, explicit model choices and sequential execution. Report model identity, the
planner's proposed action, outcome, fallbacks, actual token usage, latency and any
contradiction with the computed hardware facts. A schema-valid abstention is not an
accurate selection. A larger control is optional only when an appropriate pinned
model and sufficient host memory are available. Keep development controls distinct
from the boot image and never weaken signed execution to fit an experiment.

## Optional CPU compatibility experiment

On a development build only, a builder can include an independently pinned
second engine in the offline chat test. It runs under the guest account
before the normal Fire lifecycle. Verify the archive and the existing 4B
GGUF separately, import by reference and check a real chat answer from the
second engine. Bind only to loopback, use an ephemeral credential and stop
the whole process group before Fire measures memory. A failed trial must
fail the requested check. Ordinary startup and production builds never
start the trial. A successful response proves compatibility with the weights.
It confers no permission to plan, install or replace a managed service.

For the normal approved run, record the recipe, variant, step identifier,
duration and outcome along with the run identifier, OS, date, hardware class,
Fire version and KB release. Emit these fields only in the isolated test.
Never export credentials, free text, machine identifiers or full journals.
Use the nightly run-log converter for coverage submissions. Keep failed
steps visible, including attempts followed by a successful retry.

## D-F22-5 · Runtime device inventory

Pass the unpack manifest to the same launcher that runs recipe steps. Verify
the device probe against the program entry immediately before starting it.
Use the private scratch root, a separate working directory, no additional
environment variables and step confinement. On Linux the probe alone also
receives Landlock write access to DRM render nodes for a read/write open.
Match the character device's major 226 and minor 128–191 on the same descriptor
given to Landlock. Never grant the directory, a symlink, a primary display node
or a control node. Keep the step's TCP restrictions and ten-second deadline.
Refuse failed, incomplete, truncated or over-64-KiB output before matching
device names. No device match still leads to the ordinary CPU fallback.
Build test archives in memory without starting another program.
