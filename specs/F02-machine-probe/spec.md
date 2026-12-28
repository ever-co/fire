# F02 — Machine probe

**Status:** written for M1. Built in M1: the document and its types, the fast and the full probe, the Windows
(x86-64) and Linux fact readers, the macOS readers that need no framework, NVIDIA through the management
library, the quick measurements, the generic model-file and model-store readers, and `fire probe`. The vendors
and edge cases listed as **M4** below report `null` plus an `unknown[]` entry until then. **M4 (§7), built:**
every hardware family — the cross-vendor graphics reader, AMD, Intel, Apple, the C library, several graphics
processors, the Windows facts left open in M1, the command-line fallbacks, Windows on ARM and the graphics
allocation test; the readings that need hardware other than a Windows x86-64 machine are not yet run on it
(§7's last table). §4 points each cell it changes at the decision in §7. **§10:** who uses a card for every
vendor, memory pressure on Windows and Linux, every Metal device, the allocation test's switch on `fire probe`,
and the view's recordings recorded again. **The known gaps (§14):** installed memory, a Windows driver's
packaging and provider, Windows' code-integrity policy, access to AMD's compute device and ROCm's version, an
AMD card's kind on Linux, and the Vulkan version proven wherever Vulkan is usable; the rest of the gaps
triaged.

**Owns:** `crates/fire-probe`, the machine-profile types in `crates/fire-types`, `schemas/machine-profile.*`,
`docs/machine-probe.md`.
**Depends on:** F01 (types, state root, atomic writes, the redactor).

## 1. Why

Every later decision in Fire is a function of one input: what this machine is. The agent plans from it, the
estimator does arithmetic with it, the knowledge base classifies it, recipes branch on it, a benchmark row is
only comparable because it carries it. If that input is wrong, nothing downstream can be right, and nothing
downstream can tell.

So the probe is built around three rules that are easy to state and easy to break:

1. **It reports facts, never conclusions.** "This GPU reports 4 294 967 296 bytes of memory and a driver that
   supports CUDA 12.2" is a fact. "This machine is too small for a 9B model" is a decision, and decisions live
   in the knowledge base (AGENTS.md rule 2, architecture §20). The probe holds no threshold and no class.
2. **A fact it could not read is visible.** A missing field is `null` with an entry in `unknown[]` that says
   why. Silence is the one failure mode that cannot be debugged from a recorded profile.
3. **It never changes the machine.** No administrator rights, no installs, no settings, one temporary file for
   the disk measurement and nothing else.

The second rule is what makes the recorded profiles under `crates/fire-probe/tests/profiles/` the fixture set
the rest of the product plans against: a contributor without an Apple laptop can still write a plan for one.

## 2. Scope

**In.** `MachineProfile` and its neighbours in `fire-types`, with their JSON Schemas. `fire-probe`: the `fast`
and `full` probes; the per-operating-system fact readers (operating system and virtualisation, processor, memory,
graphics processors, accelerators, storage, power, network); the quick measurements; stable device ids; coded
warnings; the privacy rules; `profile_hash`; the generic readers for model files (GGUF and safetensors headers)
and for model stores, driven by a scan specification the caller supplies; the engine inventory from the same
specification. `fire probe` in the CLI, and the documentation page that states what the probe reads and what it
never reads.

**Out.** The hardware class, the tags, usable model memory and the backend gates: all of that is knowledge-base
data (`classes/rules.yaml`, KB design §4.4) evaluated by F03's predicate evaluator over this document, and the
derived `summary` block is written there, not here. Memory planning and speed estimation (F06). Where engines
and model stores live — that list is knowledge-base data (KB design §4.11); this spec defines the type it
arrives in. Downloading, adopting or de-duplicating a model file (F05). Benchmarks through an installed engine
(F06). Sampling for the dashboard (F18). Sharing any of this (F18).

**Depends on.** F01. **Milestone.** M1 for Windows + NVIDIA, Linux and the macOS basics; every vendor and every
edge case by M4 (the table in §5).

## 3. Decisions

### The document

**D-F02-1 — One document, one producer.** `fire-probe` produces exactly one value, `MachineProfile`, and
nothing else. It is a pure read: the crate opens no socket, starts no process it does not wait for, and writes
only the one temporary file of D-F02-26. Nothing in the crate consumes the document, so the probe cannot take a
decision by accident.

**D-F02-2 — Two depths.** `ProbeDepth::Fast` reads facts only and is budgeted **under 1 s**; it is enough to
decide whether the machine can host the local brain. `ProbeDepth::Full` adds the quick measurements of D-F02-23
and is budgeted **about 15 s**. The depth is recorded in the document (`depth`), so a reader can tell a profile
with no measurements from one whose measurements failed. Nothing else differs: the two depths read the same
facts with the same readers.

**D-F02-3 — Every fact carries its source and confidence, next to the facts and not inside them.** Each block
of the document (`os`, `cpu`, `memory`, each entry of `gpus[]`, …) carries a `sources` map from a field path,
relative to that block, to `{ source, confidence }`:

| Enumeration | Values |
|---|---|
| `Source` | `api` · `sysfs` · `procfs` · `registry` · `firmware` · `cli` · `measured` · `derived` · `kb_table` · `guess` |
| `Confidence` | `high` · `medium` · `low` |

The provenance sits beside the value rather than wrapping it so that a knowledge-base predicate keeps reading
`memory.total_bytes` and not `memory.total_bytes.value` (KB design §3.3 fixes those fact roots). `derived` means
Fire computed the value from other facts in the same document — theoretical bandwidth from bus width and
transfer rate, for example — and the field's documentation says from what.

**D-F02-4 — A fact that could not be read is `null` and appears in `unknown[]`.** One entry per missing fact:
`{ fact, reason, detail? }`, where `fact` is the dotted path from the root of the document
(`gpus[0].compute.cuda_cc`) and `reason` is a closed enumeration, never a sentence:

`not_implemented_on_platform` · `not_applicable` · `needs_admin` · `api_absent` · `api_failed` ·
`library_absent` · `file_absent` · `permission_denied` · `parse_failed` · `timed_out` · `not_measured` ·
`measurement_failed` · `skipped_on_battery` · `skipped_metered` · `skipped_offline` · `vendor_not_supported_yet`

`detail` is free text for a person and is the only field of the entry a reader may not branch on. An empty
`unknown[]` therefore means "everything this build knows how to read, it read".

Three fields cannot be `null` and still say they were not read: a closed enumeration that has an `unknown`
member (`gpus[].kind`, `storage[].media`, `storage[].bus`, `gpus[].backends.*`), and a list that is simply
empty (`os.wsl.guests`, `accelerators[]`, and from M4 `gpus[].memory_heaps` and `gpus[].links`). Those carry
their `unknown` value or stay empty **and** get an entry in `unknown[]` saying why — the value says *what*,
the entry says *why*. The check in
`tests/schema_contract.rs` accepts exactly those three shapes and nothing else.

**D-F02-5 — Closed enumerations for everything a predicate branches on.** `OsFamily`, `Arch`, `CpuVendor`,
`GpuVendor`, `GpuKind`, `Backend`, `BackendStatus`, `DriverModel`, `StorageMedia`, `StorageBus`, `StorageRole`,
`FormFactor`, `ThermalState`, `PowerPlan`, `MemoryKind`, `AcceleratorKind`, `ModelFormat`, `ModelStoreKind`,
`EngineManagedBy`, `Source`, `Confidence`, `UnknownReason`, `WarningCode`, `MeasurementKind`. Each has an
`Other(String)` arm **only** where the outside world can produce a value we have not seen (`MemoryKind`,
`StorageBus`, `ModelStoreKind`, `EngineManagedBy` do not need one; `ModelArchitecture` is not an enumeration at
all, see below). Free text is allowed in exactly three places, all of them for display: the processor's model
string, a graphics adapter's marketing name, and `unknown[].detail`.

The architecture of a model file (`llama`, `qwen3`, …) is **not** an enumeration: it is whatever string the file
declares, carried as a `KbRef`-like opaque string, because the knowledge base is what gives it meaning and new
architectures appear weekly.

**D-F02-6 — Units in field names, integers where possible.** `_bytes`, `_mib`, `_gbps`, `_mbps`, `_mts`,
`_iops`, `_bits`, `_percent`, `_watts`, `_ms`, `_s`. Bytes are always `u64`. Rates that are not integral are
`f64` with the unit in the name. No field holds a string with a unit in it. Versions are strings, because
`537.13` and `31.0.15.3713` are not numbers, and the knowledge base compares them with `ver_gte`.

**D-F02-7 — "Now" and "nominal" for anything that swings.** Free memory, free graphics memory and free disk
space change with whatever the user has open, so the document carries both the value now and the total it is
measured against, never a single "usable" number: `memory.total_bytes` / `available_bytes`,
`gpus[].vram_total_bytes` / `vram_free_bytes`, `storage[].total_bytes` / `free_bytes`. Which one to plan with,
and what headroom to leave, is a knowledge-base rule (`classes/rules.yaml`), not ours. The capture time of the
swinging values is `captured_at`; a measurement block carries its own `taken_at`.

**D-F02-8 — Stable device ids.** A device id is `<kind>:<scheme>:<key>`, built in this order:

| Order | Id | When |
|---|---|---|
| 1 | `gpu:pci:0000:01:00.0` | the PCI address is known (the management library on Windows and Linux, `sysfs` on Linux) |
| 2 | `gpu:uuid:<uuid>` | the vendor reports a device UUID and no address |
| 3 | `gpu:pciid:10de:25ab` | only the PCI vendor and device identifiers are known (graphics adapters on Windows that are not NVIDIA, until M4) |
| 4 | `gpu:pciid:10de:25ab#2` | two adapters would otherwise collide; the suffix counts in enumeration order |
| — | `cpu` | the processor as a compute device; there is exactly one |
| — | `npu:<vendor>:<n>` | an accelerator |
| — | `storage:<mount>` | a volume, by its mount point in the form the operating system reports it |

Enumeration indices are never an id: the same device has different indices in different interfaces. Form 4 is
the only id that can move between captures, and it appears in `warnings` as `DEVICE_ID_NOT_STABLE` when it is
used, so a reader knows not to key history on it.

**D-F02-9 — Coded warnings, and not one of them is a judgement.** `warnings[]` holds
`{ code, device_id?, detail? }` with `code` from a closed enumeration. A warning states something the probe
observed that a knowledge-base article may want to key on; it never says a value is too small, too old or
insufficient, because that is the knowledge base's decision.

| Code | What was observed |
|---|---|
| `ON_BATTERY` | the machine is not on mains power |
| `BATTERY_SAVER_ON` | the operating system reports a battery-saver or low-power mode |
| `THERMAL_THROTTLING` | the operating system or the driver reports a thermal limit in effect |
| `DISPLAY_ADAPTER_IGNORED` | an adapter was left out of `gpus[]`; `ignored_adapters[]` says which and why |
| `GPU_DRIVES_DISPLAY` | a graphics processor is also driving a display, so its free memory is reduced |
| `PCIE_LINK_BELOW_MAX` | the current link generation or width is below the device's maximum |
| `DRIVER_LIBRARY_MISMATCH` | the management library reports user space and kernel module out of step |
| `DRIVER_NOT_LOADED` | the vendor's kernel module is not loaded |
| `HYPERVISOR_PRESENT` | a hypervisor is present (this is **not** "this is a virtual machine", D-F02-13) |
| `INSIDE_VM` | the firmware strings identify a virtual machine |
| `INSIDE_CONTAINER` | the process is inside a container |
| `INSIDE_WSL` | the process is inside a Windows Subsystem for Linux guest |
| `RUNNING_TRANSLATED` | the process is running under instruction translation, so processor facts describe the emulated processor |
| `MEMORY_LIMITED_BY_CGROUP` | a control-group limit is lower than the machine's memory |
| `MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL` | the measured memory bandwidth is below half the theoretical figure (architecture §5; the only ratio in the crate, Q-F02-4) |
| `MODEL_STORE_UNREADABLE` | a store in the scan specification exists but could not be read |
| `METERED_NETWORK` | the operating system reports the connection as metered |
| `OFFLINE` | no route to the network |
| `DEVICE_ID_NOT_STABLE` | a device id of form 4 above was used |
| `PROBE_READER_TIMED_OUT` | a fact reader hit its time budget; `detail` names it |
| `PROBE_BUDGET_EXCEEDED` | the whole probe went over its budget |

**D-F02-10 — Privacy is a property of the type, not of the writer.** The document has no field for a host name,
a user name, a serial number, a media-access-control address, an account or a network address, so no reader can
put one there. Paths are `~`-relative: the probe stores `~/.ollama/models`, never the expanded form, and a path
that is not under the home folder is stored as it is (`D:/models`). The firmware's product and vendor strings
are read **only** to answer "is this a virtual machine, and whose", and only the recognised answer is kept
(`os.hypervisor_vendor`, a closed enumeration); the raw strings are discarded. The laptop model string is not
collected at all: the probe does not read it. `machine_id` comes from the install record and is random, never derived from hardware. Everything written
through F01 also passes F01's redactor, which is a second net, not the first.

**D-F02-11 — `profile_hash` covers hardware identity and nothing that moves.** It is the lower-case
hexadecimal SHA-256 of a canonical JSON document built from, in this order: the operating-system family,
version, build, architecture and virtualisation flags; the processor vendor, model, socket and core counts and
instruction-set flags; memory total, kind, configured transfer rate, bus width and module count; for each
graphics processor in id order its id, vendor, name, kind, total memory, driver version and compute capability;
each accelerator; and for each volume its id, media and bus. Free memory, free disk space, power state,
measurements, timestamps, the engine and model inventory and `unknown[]` are **not** in it. So the hash changes
when the machine or a driver changes and not when the user opens a browser — which is what a plan, a benchmark
row and the estimator's calibration key need it for.

**D-F02-12 — The `summary` block is derived elsewhere.** The field exists in the type, because the knowledge
base's predicates read `summary.*` (KB design §3.3), and it is `Option<DerivedSummary>` with a name that says
so. `fire-probe` leaves it `None` always; a unit test asserts that for both depths. `DerivedSummary` carries
`derived_with { kb_release, rules_version }`, so a profile that has a summary says which knowledge-base release
computed it. No constant in `fire-probe` is a boundary, a tier, a margin or a minimum version; the one
comparison in the crate is the half-of-theoretical bandwidth flag the architecture asks for, and it is named,
documented and listed in Q-F02-4.

### Facts

**D-F02-13 — A hypervisor is not a virtual machine.** The processor's hypervisor bit and the operating system's
"hypervisor present" flag are both set on an ordinary Windows machine that runs a Windows Subsystem for Linux
guest, a container runtime or virtualisation-based security. So `os.hypervisor_present` and `os.is_vm` are two
different fields: the first comes from the processor leaf or the operating-system flag, the second only from the
firmware's product and vendor strings. `os.hypervisor_vendor` is a closed enumeration
(`microsoft` · `kvm` · `vmware` · `xen` · `hyperv` · `qemu` · `parallels` · `virtualbox` · `apple` · `other`).

**D-F02-14 — Graphics adapters are filtered, and what is filtered out is listed.** `gpus[]` holds adapters that
could run inference: a known compute vendor on a real bus. Everything else goes to `ignored_adapters[]` as
`{ name, reason }` with `reason` from `software_renderer` · `remote_display` · `usb_display_adapter` ·
`virtual_display` · `unknown_vendor`, and raises `DISPLAY_ADAPTER_IGNORED`. The agent can then explain why the
user's four "graphics cards" became one.

**D-F02-15 — Graphics memory is never read from the 32-bit adapter-memory field.** On Windows,
`Win32_VideoController.AdapterRAM` is a 32-bit value that is wrong at and above 4 GiB and inexact below it; the
probe never reads it, and a test asserts the string does not appear in the crate. Total memory comes from the
management library for NVIDIA, from the 64-bit registry value for other adapters, and from the graphics
interface's dedicated-memory field as a cross-check; free memory comes from the management library or the
graphics interface's per-process budget, and the document says which through `sources`.

**D-F02-16 — Backend availability is "the library loads", not "the engine works".** Each entry of
`gpus[].backends` is `ok` · `blocked` · `not_applicable` · `unknown` for `cuda` · `rocm` · `vulkan` · `sycl` ·
`metal` · `directml`. `ok` means the vendor's loader library is present and enumerated the device; `blocked`
means it is present and refused, with the reason in `warnings`. Whether a given engine build can use it is a
knowledge-base gate over these facts and the driver version — never a conclusion of the probe. In M1 only the
NVIDIA management library is probed by loading; every other backend reports `unknown` with an `unknown[]`
entry, because claiming `not_applicable` for a backend nobody looked for would be a conclusion.

**D-F02-17 — Memory type and speed come from the firmware table, not from a management query.** On Windows the
probe calls the system firmware-table interface and parses SMBIOS type 17 records itself: memory kind,
configured and rated transfer rate, data width per module and the module count. It is admin-free, it costs
about a millisecond, and it avoids a management-query dependency altogether. Theoretical bandwidth is `derived`
from the sum of the modules' data widths and the configured transfer rate — the sum, not "channels × 64 bits",
because low-power memory reports many narrow modules and the simple formula overstates it fourfold. On Linux
the same table is root-only, so memory kind, rate and width are `null` with reason `needs_admin` (§5).

The sum is right for soldered memory and for a single module, and it is only a
**ceiling** for several modules in sockets: the table lists modules, not channels, and two modules in one
channel share its data lines. A desktop with four modules on two channels read as 51.2 GB/s where its bus
carries 25.6, and nothing in the table distinguishes that board from one with four channels — the device and
bank locators are free text, and on such a board they may say `DIMM1` to `DIMM4` and nothing
else. So the parser counts the modules whose form factor is a socketed one, and with more than one of them
the figure is still reported but at **low confidence**, and it never raises
`MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL`: a machine is not slow for being under a ceiling, and that warning
would tell everyone with a fully populated four-socket board that their memory was misconfigured.
Guessing the channel count from the module count would be a threshold in the probe; saying what is not known
is a fact. *Carried over:* one module's width times the rate is a floor that is certain, and a warning
against half of that floor would still be sound; and a recorded profile taken before this rule keeps `high`
until it is next recorded on purpose.

**D-F02-18 — Processor core types are read per core, not guessed from a model string.** Windows: the logical
processor relationship interface gives one entry per core with its efficiency class and its
simultaneous-multithreading flag; the highest efficiency class is counted as performance cores. Linux: the
per-core topology and capacity files. macOS: the performance-level counters. Where the operating system does
not separate them, `cores.performance` is the physical core count and `cores.efficiency` is `0`, with
`sources` saying `derived` — not `null`, because "all cores are the same kind" is a fact, and an
`unknown[]` entry is added only where the split genuinely could not be read.

**D-F02-19 — Instruction sets come from the processor itself and from the operating system's view of it.**
x86-64: the processor identification leaves plus the standard library's feature detection, which also checks
that the operating system saved the register state. ARM64: the standard library's feature detection, which uses
the platform's own query. Where the platform's query is known to under-report (ARM64 on Windows), the missing
features are `null` with reason `api_absent` rather than `false` — a false "no" would make the knowledge base
install a slower build.

**D-F02-20 — Storage is reported per volume, with the roles Fire cares about.** `storage[]` holds one entry per
volume that holds something Fire cares about, with `holds[]` from `system` · `state_root` · `model_store` ·
`temp`. The caller passes the state root and the model-store folder; the probe maps each to its volume. Media
and bus are read from the operating system (`ssd` · `hdd` · `unknown`; `nvme` · `sata` · `usb` · `sd` ·
`virtual` · `network` · `unknown`), because a 4 KiB random read on a network share and on a local
non-volatile-memory device are different worlds.

**D-F02-21 — Network facts, and no outbound request in `fast`.** `network.online`, `metered` and `proxy` are
read from the operating system and the environment. `download_mbps` is a measurement (D-F02-23), only in `full`,
only when the caller passes a host to measure against, and skipped with reason `skipped_metered` on a metered
link. The probe never calls a cloud metadata service, and never a speed-test service of its own choosing.

**D-F02-22 — The engine and model-store inventory is driven by a scan specification the caller supplies.**
`fire-probe` holds no path and no engine name. The caller passes `ScanSpec { stores[], engines[] }`:

```text
StoreScanSpec   { kind, label, paths[], env_overrides[], layout, max_files, max_depth }
EngineScanSpec  { id, label, executables[], endpoints[] }
```

`layout` is a closed enumeration of the shapes the probe can read — `flat_files` (model files in a folder tree),
`publisher_tree` (publisher/model/file), `content_addressed` (a manifest tree pointing at digest-named blobs),
`hub_cache` (the snapshot-and-blob layout of a model hub) — because reading a shape is code, while *where* the
shape lives is knowledge (KB design §4.11). The knowledge-base client (F03) will supply this value from the
signed bundle; until it exists, `ScanSpec::builtin_fallback()` returns a short, documented list so `fire probe`
is useful on a developer's machine, and the document records which specification was used
(`model_stores[].kind`, `scan_spec_source: kb | fallback | caller`). A store that exists but cannot be read is
`exists: true, readable: false` with `MODEL_STORE_UNREADABLE` — never "absent", because a service account's
store is a real store the user owns.

`endpoints[]` is carried for F03 and F10 and is **not** contacted in M1: `engines[].running` is `null` with
reason `not_implemented_on_platform`. Asking an endpoint needs a network client, and this crate having none is
worth more than the fact (Q-F02-9).

**D-F02-23 — Model files are identified by their header, and never by running them.** Two readers, both
written here, both reading a bounded prefix of the file and never the weights:

- **GGUF:** the magic, the version, the tensor and metadata counts, then the typed key-value block. The probe
  keeps the architecture, the name, the file type, the context length, the block count, the embedding length and
  the attention head counts, and the tensor types with their sizes. The declared file type is kept as the file
  declares it and is **not** translated into a quantisation name by a table in code; bits per weight are
  `derived` from the tensor types and the file size. Reading stops after the metadata block and the tensor
  index; a key-value block larger than a documented cap is `parse_failed`, not a 4 GiB allocation.
- **safetensors:** the 8-byte header length, then the JSON header only — tensor names, data types, shapes and
  offsets — plus the sibling `config.json` when it is there, for the declared quantisation.

Any other weight format is identified by name, size and its siblings. A pickle-based file is **never** opened
for inspection: `format: pickle` with `inspected: false`, because inspecting one means executing it
(architecture §16.2).

**D-F02-24 — The quick measurements.** `full` only, each recorded as `source: measured` with the power state at
the time, in `measurements { taken_at, on_ac, battery_percent?, entries[] }`:

| Kind | What it does | Budget |
|---|---|---|
| `memory_bandwidth` | a read-dominated sum and a copy over buffers several times the last-level cache, single-threaded and then on all cores, best of three passes | 2–4 s |
| `disk_sequential_read` | 1 MiB blocks from a large file on the model-store volume with the page cache bypassed where the operating system allows it | 3–5 s |
| `disk_random_read` | 4 KiB and 64 KiB reads at random aligned offsets in the same file | 2–3 s |
| `gpu_memory_budget` | reads the reported memory budget of each graphics processor twice, a moment apart, and checks it is a plausible, moving number | < 1 s |
| `download_speed` | a ranged request against a host the caller names | 3–10 s, **M3** |

Each entry is `{ kind, device_id?, value, unit, on_ac, duration_ms, note? }`. The disk measurement prefers an
existing large file on the volume; only if there is none does it write **one** temporary file under the state
root's `tmp/` folder, and it removes it before returning. Cache bypass: the unbuffered flag on Windows with
sector-aligned offsets and buffers, `O_DIRECT` on Linux, `F_NOCACHE` on macOS; where it cannot be had, the
entry carries `note: "page cache not bypassed"` and confidence `low`, because a cached read measures memory.
Allocation of a graphics processor's memory to prove the budget is real is **M4**: it needs a compute stack
this crate will not carry (Q-F02-5). `download_speed` is **not measured in M1**: the measurement kind and its
field exist, and the probe records `not_measured`, because measuring it means carrying a network client and
this crate carries none (D-F02-22). It arrives with F05's download client in M3, which also knows which host
the file would really come from — which is the only host worth timing. **No probe of any depth makes an
outbound request.**

**D-F02-25 — A reader never fails the probe.** Every reader returns its facts or records `unknown[]` and
carries on. `Probe::run` returns `Result<MachineProfile, ProbeError>`, and `ProbeError` has exactly three
cases: the scan specification is invalid, the caller's output path cannot be written, and the process is running
under instruction translation and refused to describe the emulated processor (D-F02-27). Nothing a device does
can produce an error. Each reader has its own time budget; over it, the reader is abandoned, the facts it would
have produced are `unknown` with reason `timed_out`, and `PROBE_READER_TIMED_OUT` names it.

**D-F02-26 — No administrator rights, and one temporary file.** No reader asks for elevation, loads a kernel
module, changes a setting or starts a vendor installer. The disk measurement's temporary file is the only write
outside the caller's own output path, it is created under `tmp/` through F01, and it is removed in all paths
including a panic-free early return. A reader that would need elevation (the firmware memory table on Linux,
power and thermal detail on macOS) reports `needs_admin` instead of asking.

**D-F02-27 — Under instruction translation the probe refuses rather than lies.** An x86-64 build running on
ARM64 silicon sees the translated processor's features, so every instruction-set fact would be wrong in the one
direction that matters. The probe detects translation (the process-translation flag on macOS, the
process-machine query on Windows), raises `RUNNING_TRANSLATED`, and `Probe::run` returns `ProbeError::Translated`
telling the caller to run the native build. `fire probe --json` prints that as a typed error with exit code 7.

**D-F02-28 — Libraries: always on, lazily loaded, never linked to a vendor kit.** The repository cross-builds
all six targets from Linux with no vendor development kit and no system library (F17, D-F17-4), so a dependency
that must link against a vendor library or a platform framework **at build time** cannot be used here at all,
however good it is. A dependency that loads a vendor library at **run time** is fine.

| Layer | What | Why it is allowed |
|---|---|---|
| Always on, Windows and Linux targets | `sysinfo` (memory, volumes) | permissive, no system library at link time **on those two systems**; not a dependency on macOS (D-F02-34) |
| Always on, x86 targets | `raw-cpuid` and the standard library's feature detection | processor instructions only |
| Always on, Windows targets | the official Windows bindings: graphics-adapter enumeration and memory budget, the logical-processor relationship, power status, the firmware table, the registry, unbuffered file reads | import libraries ship with the binding; no kit needed |
| Always on, Unix targets | `libc`, for the volume's free space and the cache-bypass flags (`O_DIRECT`, `F_NOCACHE`) | declarations only |
| Always on, Windows and Linux | the NVIDIA management library through `nvml-wrapper` | loaded at run time; initialisation simply fails on a machine without it |
| Lazy, by name at run time | the Vulkan loader for the cross-vendor memory budget; the ROCm and Level Zero management libraries (M4) | loaded by name, absent is a fact |
| Fallback only | a vendor command-line tool, parsed from its machine-readable output, when the library route failed | recorded as `source: cli`, confidence `medium` |
| Never | any crate under a copyleft licence (GPL, LGPL, AGPL); any crate that needs a vendor kit, a platform framework or a C library at link time; a graphics abstraction layer pulled in just to enumerate adapters; the 32-bit adapter-memory field | the licence policy (`deny.toml`), D-F17-4, binary size and D-F02-15 |

One more is worth stating, because it is a deviation from the rule above: **on macOS the system's
key-value facts are read through its own command-line tool**, not through the system call behind it. The tool
is part of the system, its output is machine-readable, and a reader of a few dozen keys through it costs
milliseconds — while the direct call would be a module of unsafe code that cannot be compiled, let alone run,
without a Mac. Those facts therefore carry `source: cli` in M1; D-F02-49 reads them directly.

Two consequences are stated here so they are not read as oversights. **The Apple frameworks are not linked**:
the graphics-device interface and the input-output registry would give the Apple graphics core count, the
recommended working-set size and the Metal family, and all three need a framework at link time that the
cross-build does not have. So on macOS those facts are `null` with reason `not_implemented_on_platform`, and
what `sysctl` can give — unified memory, total memory, the graphics wired-memory limit, the chip's brand string,
performance levels, instruction sets, translation — is read. The cross-vendor route to a graphics memory budget
is the Vulkan loader, which is loaded by name. **Management queries are not used on Windows**: the firmware
table and the registry give the same facts for free.

**D-F02-29 — Direct system calls live in one named module per operating system.** The workspace denies unsafe
code; `fire-probe` allows it in `os::windows::ffi` and `os::unix::ffi` only, each with a reason at every use
(F01, Q-F01-9). Every other module of the crate is safe Rust. A test asserts that no other file in the crate
contains the word.

**D-F02-30 — Writing the profile is F01's job.** `fire probe --save` writes `machine/profile.json` through
`fire-state`, and copies the previous one to `machine/profiles/<captured_at>.json` first, keeping the **last
20** and deleting the oldest beyond that (architecture §12). The timestamp in the file name has its colons
replaced by hyphens, because a colon is not allowed in a Windows path and F01's path type refuses it. Writing
takes the single-writer lock. `fire probe` without `--save` writes nothing.

**D-F02-31 — The command line.** `fire probe [--fast|--full] [--json] [--out <file>] [--save]`. The default
depth is `fast`; `--fast` and `--full` are mutually exclusive. Without `--json` the command prints a short,
readable summary (§6 of [plan.md](plan.md) fixes the lines). `--out <file>` writes the document to that path,
pretty-printed, and may be combined with `--json`. `--save` writes it into the state root as D-F02-30 and needs
an initialised root (exit code 3 when there is none, 4 when it is locked). Exit codes are F15's:
0 ok, 1 failed, 2 usage, 3 state not initialised, 4 state locked, 5 state unsupported, 6 permission denied,
7 unsupported platform — the last of which is what instruction translation returns. A probe that produced a
document with `unknown[]` entries exits **0**: unknown facts are the normal case, not a failure.

**D-F02-32 — The facts the knowledge base's first class rules need.** F03's rules could not be written over
the document as it first stood. Seven facts were missing; each is added as a **fact**, and the three that are
derived are modelled in `summary` and left for F03 to fill:

| Fact | Where | Read from |
|---|---|---|
| How many graphics processors there are | `summary.gpu_count` | derived from `gpus[]`, because a predicate cannot count an array |
| Whether their vendors are mixed | `summary.gpu_vendors[]` | derived from `gpus[]`, as the vendor enumeration |
| Whether this is a rented machine, and whose | `os.is_cloud`, `os.cloud_provider` | the firmware's system strings, matched against a closed provider list and then discarded (D-F02-10). **Never** a metadata service: those endpoints hand out credentials |
| Whether a device entry is a partition rather than a whole device | `gpus[].partitioned` | the vendor's management library; `null` where it cannot say |
| Memory now against memory nominally | `summary.usable_model_memory_gib.{best_gpu,cpu_ram,unified}.{now,nominal}` | derived per placement, never one scalar (architecture §5, rule 7) |
| Why a backend is blocked, and what fixes it | `summary.blocked_backends[] { backend, reason, fix }` | kept structured, so a predicate can reach all three |
| Whether the user may open a compute device | `os.user_in_render_group` | the current user's groups on Linux; `null` where the system has no such group |

Two bindings follow from it. `summary.best_device_id` is derived **before** the family rules run, from facts
the probe already carries per device: vendor, kind, total and free memory, shared memory, compute capability
and which backends enumerated it. And `gpus[].shared_memory_bytes` is what a shared-memory machine's rules
work from, so it is filled on Apple silicon (from the memory the device may address) and on a shared-memory
adapter on Windows (from the adapter's shared-memory field); on a Linux shared-memory processor it is **M4**,
and the rules see `null` with an `unknown[]` entry until then.

**What the probe does not emit, on purpose.** F03 asked for the codes `DRIVER_TOO_OLD`,
`DRIVER_TOO_OLD_FOR_CUDA13` and `DRIVER_BELOW_OLLAMA_MIN` in `warnings[]`. Each of them needs a minimum
version — the branch a compute release needs, the capability a release dropped, an engine's own floor — and a
minimum version is exactly the knowledge the knowledge base owns (`drivers/*.md`, `classes/rules.yaml`;
AGENTS.md rule 2, architecture §20). Putting them here would freeze three numbers in a binary that ships
quarterly against a table that changes monthly. So they belong to `summary.warnings[]`, with those exact
spellings, written by F03's rules; the probe reports the facts they are decided from — `gpus[].driver.version`,
`gpus[].driver.max_cuda`, `gpus[].driver.date`, `gpus[].compute.cuda_cc` and `gpus[].backends` — and the list
of codes the probe itself emits is D-F02-9, complete, for the knowledge base to key on.

**D-F02-34 — The portable system-information library is not used on macOS, and cannot be by accident.** On
macOS that library is built on Apple's frameworks, and a program that reaches any of its code must link them.
Fire is cross-built from Linux, where they cannot be linked (F17, D-F17-4). The probe never uses it on macOS —
it reads the system's key-value facts through the system's own command (D-F02-28) — and the link holds only
while nothing reachable in a macOS build names it. *Only a cross-build shows a break, because a lint does not
link:* one function compiled for macOS that names it (`system_memory`, for F10's `AR-F02-1`) makes the link of
`fire` for `aarch64-apple-darwin` ask for the dynamic library `objc` and the frameworks `IOKit` and
`CoreFoundation`.

So the rule is in the manifest and not only in a habit: **the library is a dependency of `fire-probe` for
Windows and Linux only**, so a use of it in code compiled for macOS does not compile, and the cross-target
lint — which every development machine can run — fails on it. A test holds the manifest to that and reads the
sources for the same rule: every name of the library is in a module that is compiled for Windows alone, or in
an item whose condition is Windows, Linux or both (A-F02-23). The one reading the rule displaces is the
installed memory of `system_memory` on macOS, which is the key `hw.memsize` read by the call in the system's
base library — the same key the probe asks the system's command for, so the figures are one figure. It is the
first key read by the direct call; D-F02-49 reads the others the same way.

**D-F02-33 — A measurement must not depend on how Fire was built.** The quick measurements are ordinary
loops, and with the optimiser off a loop times itself. On one machine the same bandwidth kernel reads
**2.8 GB/s** compiled without the optimiser and **8.5 to 12.2 GB/s** with it, a moment apart and under the same
load. A development build would measure the first figure, every plan's speed is a fraction of it, and so every
speed — and every candidate kept out for being below the speed floor — would be three to four times too
pessimistic before the machine's own load is counted. A note on the measurement ("taken by an unoptimised
build") would tell a reader and stop no consumer. Three things hold instead:

- **The probe is optimised in every profile.** The workspace manifest carries
  `[profile.dev.package.fire-probe] opt-level = 3`, so a profile taken by a development build is a profile of
  the machine. A test reads the manifest and fails if the section goes or the level drops (A-F02-22).
- **The build says the truth about itself.** The crate's build script is told the optimisation level and sets
  one flag when it is zero. Only then does a measurement carry the note, and only then is its source
  `confidence: low` instead of `medium`. Whether debug assertions are on says nothing about the optimiser, and
  is not asked.
- **A reading far under the stated bandwidth is flagged again, also where the stated figure is a ceiling.**
  The amendment to D-F02-17 keeps a low-confidence figure from raising
  `MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL` on its own grounds, and that silence would let 1.3 GB/s stand
  beside a stated 51.2. A figure summed over several socketed modules stands for at least one
  channel — the stated figure divided by the number of modules — so the reading is held against half of
  **that**: 6.4 GB/s for a stated 51.2 over four modules. A healthy two-channel board is far above it; a reading that is mostly
  loop overhead, or a machine doing something else with all its memory, is below it and says so. With no
  module count there is nothing to compare with, and nothing is raised.

**What this does not fix.** The optimised kernel can still read 6.5 to 12.2 GB/s on one machine within
minutes while other programs use it. Best-of-three removes a short disturbance and not a busy machine. A
measurement has to record how busy the machine was, so that a consumer can discount it; that is the
`LoadSample` of F10 (D-F10-24), its request to this spec (`AR-F02-1`), and D-F02-35 below. Without it, **a
speed estimate is read as a floor.**

## 4. Per operating system

What is read where. "—" means the fact does not exist on that platform; a cell saying **M4** is a stated
decision to leave it for M4, not an omission.

| Fact | Windows (x86-64) | Windows (ARM64) | Linux (x86-64, ARM64) | macOS (ARM64) | macOS (x86-64) |
|---|---|---|---|---|---|
| OS family, version, build | registry current-version keys | same (D-F02-47) | `/etc/os-release`, `uname` | `kern.osproductversion`, `kern.osversion`, read directly (D-F02-49) | same |
| C library family and version (`os.libc`, `os.libc_version`) | — | — | the library's own version call; the loader file for musl (D-F02-43) | — | — |
| Architecture, translation | process-machine query | same (D-F02-47) | compile target | `sysctl.proc_translated` | same |
| Virtual machine, hypervisor | processor leaf + firmware strings | firmware strings (D-F02-47) | processor leaf, `/sys/class/dmi/id`, `/proc/cpuinfo` flags | `sysctl kern.hv_vmm_present` | same |
| Cloud provider | firmware system strings | same (D-F02-47) | `/sys/class/dmi/id/sys_vendor`, `product_name` | `null`, `api_absent` — a rented Mac carries Apple's own strings (D-F02-45) | same |
| User in the compute-device group | — | — | the current user's groups | — | — |
| Subsystem guest, container | the guest list from the current user's registry (D-F02-45); inside-guest never applies | same | `/proc/version`, `/run/.containerenv`, `/.dockerenv`, control-group paths; inside a guest, the paravirtual graphics device (D-F02-45) | — | — |
| Secure boot | the registry's secure-boot state | same | `/sys/firmware/efi/efivars` | — | — |
| Processor model, vendor | processor brand string | brand from the registry (D-F02-47) | `/proc/cpuinfo`, `midr` register file | `machdep.cpu.brand_string` | same |
| Cores: performance / efficiency / logical / SMT | logical-processor relationship | same | `/sys/devices/system/cpu/**` | `hw.perflevel*` | `hw.physicalcpu` |
| Sockets, NUMA nodes | the processor-package relationship and the highest node number (D-F02-45) | same | `/proc/cpuinfo`, `/sys/devices/system/node` | `1` | `1` |
| Instruction sets | processor leaves + standard library | standard library; a feature Windows does not report is `null`, never `false` (D-F02-47) | both | `hw.optional.arm.*` through the standard library | processor leaves |
| Caches | processor leaves | `null`, `api_absent` (D-F02-47) | `/sys/devices/system/cpu/cpu0/cache` | `hw.*cachesize` | same |
| Memory total, available, swap | the portable volume and memory reader | same | `/proc/meminfo` | `hw.memsize` and `vm.swapusage`, read directly (D-F02-49); **available** memory from the kernel's page statistics: free (with the speculative pages it counts among them) plus inactive pages, times the page size (D-F02-49) | same |
| Memory kind, rate, width, modules | firmware table (SMBIOS type 17) | same | `needs_admin` — the table is root-only and the probe does not ask | `null`, `not_implemented_on_platform` (a chip table is knowledge-base data, not code) | firmware table: open |
| Unified memory | shared-memory field of the adapter | same | APU: the graphics translation table's size, and the heaps the cross-vendor reader lists (D-F02-39, D-F02-40); `true` for an NVIDIA device that has no memory of its own (D-F02-85) | `true`, plus the graphics wired-memory limit | `false` |
| Control-group limit (`memory.cgroup_limit_bytes`) | — | — | the control group's own limit file | — | — |
| Adapter enumeration | graphics-interface adapters, filtered (D-F02-14), each with its bus address from the device-setup interface when that is unambiguous (D-F02-44) | same | `/sys/class/drm/card*` | one unified device | open (discrete Apple-era adapters) |
| Every adapter's name, ids, type, heaps, budget | the Vulkan loader, by name (D-F02-39) | same | same | — (Metal, D-F02-42) | — |
| NVIDIA memory, driver, compute capability, link, max CUDA, NVLink peers | management library; `nvidia-smi` when it fails (D-F02-46) | — | same, plus `/proc/driver/nvidia/version` | — | — |
| AMD memory and `gfx` target | memory from the adapter list; `gfx` `null` for the knowledge base to map from the PCI id (D-F02-40) | — | `mem_info_*` and the compute driver's topology files; ROCm SMI by name; `rocminfo` when the files cannot be read (D-F02-40, D-F02-46) | — | — |
| Intel graphics memory, Xe cores | registry 64-bit value; Level Zero by name (D-F02-41) | same | Level Zero by name (D-F02-41) | — | — |
| Apple graphics cores, generation, working-set size, Metal family | — | — | — | Metal loaded at run time; the accelerator's registry entry through `ioreg` (D-F02-42) | — |
| Graphics memory budget, cross-vendor | the Vulkan loader, by name (D-F02-39) | same | same | — | — |
| Graphics peer links | NVLink from the management library (D-F02-44) | — | NVLink; AMD links from the compute driver's topology (D-F02-44) | — | — |
| Kernel module of a graphics device | — | — | the `driver` link of the device (D-F02-39) | — | — |
| Accelerators (NPU) | present devices of the compute-accelerator class; Intel's through Level Zero (D-F02-41, D-F02-45) | same | `/sys/class/accel` | open (always present on Apple silicon; the knowledge base can say so from the chip) | `false` |
| Volumes: mount, filesystem, free, total | the portable volume reader | same | the portable volume reader | the volumes of the roles only, through the system's own free-space call; the file system stays open | same |
| Volume media and bus | `sysinfo` kind; bus open | same | `/sys/block/*/queue/rotational`, the device path | `sysinfo` kind | same |
| Power: mains, battery, saver | system power status | same | `/sys/class/power_supply/*` | the system's battery tool, parsed; the saver flag needs a framework and stays open | same |
| Power plan, thermal state | plan from the registry's active scheme and overlay (D-F02-45); throttling from the management library | same | `scaling_governor`, `thermal_throttle` counters | `needs_admin` | `needs_admin` |
| Form factor | firmware table (SMBIOS type 3) | same | `/sys/class/dmi/id/chassis_type` | `derived` from the model identifier | same |
| Online, metered, proxy | proxy from the environment; online and metered from the network-list interface (D-F02-45) | same | the routing table and the environment | proxy from the environment; online and metered stay open | same |
| Memory bandwidth, disk read | measured, portable code | same | measured | measured | measured |
| Cache bypass for the disk read | unbuffered flag | same | `O_DIRECT` | `F_NOCACHE` | same |
| Model stores, model headers | portable code over the scan specification | same | same | same | same |

**Minimum operating systems:** Windows 10 22H2 and Windows 11; macOS 14 or newer; Linux
with a C library of version 2.35 or newer. Below those the probe still runs and still reports what it can — it
is a read-only tool and refusing to describe an old machine helps nobody — but a fact it cannot read there is an
ordinary `unknown[]` entry, and the knowledge base is what declines to install on it.

**Intel Macs** are supported as a processor-only machine: everything in the macOS x86-64
column is read, `gpus[]` is empty with an `unknown[]` entry for the discrete adapter, and the probe draws no
conclusion from that — the knowledge base's `cpu` family rule does.

**M1 against M4.** M1 ships the whole document, the whole type set, both depths, every measurement except the
graphics allocation test, both model-file readers, every store layout, and these facts: the complete operating
system, processor, memory, storage, power and network blocks on Windows x86-64 and Linux; the `sysctl`-reachable
blocks on macOS; NVIDIA graphics processors in full; other adapters enumerated with name, vendor, kind and
total memory on Windows and Linux. M4 adds: AMD and Intel graphics detail, the Apple framework facts, Windows
on ARM, hybrid-graphics behaviour under battery, multiple graphics processors with their peer links, the
Windows Subsystem for Linux guest list and inside-guest facts, container and virtual-machine facts beyond
detection, accelerators on Windows and macOS, volume bus detection on Windows and macOS, the power plan, the
metered-connection flag on Windows, secure boot, NUMA topology, and the graphics allocation test. §7 is that
part, decision by decision; the cells it leaves **open** are named there with the reason.

**D-F02-35 — A measurement carries the load it was taken under.** Each entry of
`measurements.entries[]` gains `load`: F10's `LoadSample` (D-F10-24) over the measurement's own window —
`window_ms`, `logical_processors`, `cpu_busy_percent` (every program, per cent of all logical processors),
`cpu_other_percent` (the same less the measuring program's own share, which is what makes a measurement that
keeps every processor busy readable), `memory_total_bytes` and `memory_available_bytes`. There is no field
that says "busy" and no threshold in code: whether a reading taken under that load may be planned from is
the knowledge base's. **Absent means the load was not sampled; it is never a statement that the machine was
idle**, and a percentage that is absent inside a sample means the counter could not be read.

The probe does not read the load itself. The one reading of it is F10's, in the crate that also samples an
engine, and that crate depends on this one; a second reading here would be a second definition of the same
figure. So the caller hands the probe a `LoadSampler` (`ProbeOptions::with_load`), and the probe begins a
window before each measuring step and ends it after; the two disk entries come from one step and carry one
sample. The sampler the product uses is `fire_engines::MachineLoad`. A measurement that is over sooner than
the shortest window that gives a percentage (500 ms, D-F10-24) has its window lengthened to that — the rest
is the probe doing nothing, which is not in what other programs used — so every measurement has processor
figures where the system gives them. With no sampler the probe behaves as before and the field is absent.

**D-F02-36 — The free space of a volume is one function (`AR-F02-2`).** `fire_probe::free_space(path)` is
what a new file at `path` could take, in bytes: of the volume that holds the nearest folder above `path` that
exists, so that it can be asked for a folder a run is about to make. `None` when no such folder exists or the
system does not say; never nought for "unknown". The probe's own volume reader states a volume's
`free_bytes` through the same reading, so the profile and a run that asks before a fetch cannot disagree
about what "free" is.

**D-F02-37 — A step that was not done for one device names no field.** A full probe on a machine whose
graphics memory budget cannot be read a second time lists `measurements[<device id>]` in `unknown[]`. That
names a step for one device; `measurements` is an object and has no such member. A resolver
that dropped the part in brackets would find the whole `measurements` block — present, and not null — and fail
with "is listed as unknown and is not null" on every full-depth recording of such a machine. So the crate's
resolver gives nothing for an index that is not a position, as the discipline test's resolver does; the name
the probe writes stays as it is.

## 5. Acceptance criteria

- **A-F02-1** `MachineProfile` round-trips through JSON; the checked-in schema matches the types (F01's drift
  test covers `machine-profile.schema.json` and `scan-spec.schema.json`); an unknown value of any closed
  enumeration is refused on read; an unknown *field* is ignored. "Validates against the schema" in this spec
  means the check `tests/schema_contract.rs` performs and nothing more: the document deserialises into the
  generated types (which enforces every closed enumeration and every type), re-serialises to the same JSON
  (which proves no field was dropped), and carries every field the generated schema lists as `required`,
  walked recursively. A full JSON-Schema validator is not a dependency of this crate's product code; the
  knowledge-base tooling that consumes the schema file is where one belongs. Its tests alone use one — the
  validator the knowledge base's tools use — to check the probe's whole profile and every recorded one, as a
  predicate reads them, against the knowledge base's own copy of `machine-profile.schema.json` (spec F05);
  no binary Fire ships links it. **That schema describes the facts a predicate may name, not the
  file the probe writes** (its title is "Machine profile facts"): the document it validates is what
  `fire_kb::profile_facts` hands the rules, under the roots it names (`os`, `cpu`, `memory`, `gpus`,
  `storage`, `power`, `network`, `summary`, `plan`, `measurements`, `load`, `installed`, `found`), with a
  fact the probe could not read absent rather than `null` and no per-fact `sources`. Validated as the raw
  file, every profile fails — on the document's own fields, every `null`, every `sources` and `cpu.isa`'s
  object — and says nothing about the contract, so the raw file is never what is checked. `storage` is the
  adapter's object keyed by role in both (`KR-S5-4`), and is checked as such.
- **A-F02-2** `fire probe --fast` on the development machine finishes in under 1 s and produces a document
  that passes the check of A-F02-1; `--full` finishes within 20 s and adds at least the memory bandwidth and
  the two disk measurements.
- **A-F02-3** Every field that is `null` in a produced document has exactly one `unknown[]` entry whose `fact`
  path resolves to it, and every `unknown[]` entry's path resolves to a field that is `null` or absent. A test
  walks the document and the list and asserts both directions on this machine and on every golden file.
- **A-F02-4** `summary` is `None` for both depths, on every platform, with no way to set it from this crate's
  public interface.
- **A-F02-5** `profile_hash` is stable across two consecutive probes of the same machine, and changes when any
  field listed in D-F02-11 is changed in a recorded profile; it does **not** change when free memory, free disk
  space, the battery level, a measurement, a timestamp or the inventory changes.
- **A-F02-6** The document contains no host name, no user name, no serial number, no media-access-control
  address and no absolute path under the home folder: a test searches a real captured document for the
  machine's own host name, user name and home-folder prefix and finds none, and the type has no field for them.
- **A-F02-7** Device ids are of the forms in D-F02-8; two probes of this machine produce the same ids; a
  profile that needed form 4 carries `DEVICE_ID_NOT_STABLE`.
- **A-F02-8** No reader can fail the probe: a fact reader that panics or returns an error leaves the profile
  valid with an `unknown[]` entry (tested with injected failures through the reader interface), and
  `Probe::run` returns an error only for the three cases of D-F02-25.
- **A-F02-9** The crate contains no threshold: a test asserts that `WarningCode` has exactly the variants of
  D-F02-9; the single ratio is the one Q-F02-4 names.
- **A-F02-10** `AdapterRAM` does not appear anywhere in the crate (a test greps the crate's own sources).
- **A-F02-11** The GGUF reader reads the architecture, name, file type, context length, block count, embedding
  length and head counts from a hand-built fixture file; refuses a file whose magic, version or counts are
  wrong; stops at the documented cap instead of allocating; and never reads past the tensor index (asserted by
  counting bytes read).
- **A-F02-12** The safetensors reader reads the tensor index from a hand-built fixture, refuses a header length
  larger than the file, and refuses a header that is not an object.
- **A-F02-13** A file with a pickle-based extension is reported with `inspected: false` and is never opened
  (asserted by a reader that fails the test if the file is opened).
- **A-F02-14** Each store layout of D-F02-22 is read from a fixture tree: the flat tree, the publisher tree, a
  content-addressed manifest tree whose blobs are GGUF files, and a hub cache with both the symbolic-link and
  the copied form. A store folder with no read permission is `exists: true, readable: false` with
  `MODEL_STORE_UNREADABLE`.
- **A-F02-15** `max_files` and `max_depth` of the scan specification are honoured; a store with more files than
  the cap is truncated and carries an `unknown[]` entry.
- **A-F02-16** Each measurement records `source: measured`, its own duration and the power state; the memory
  bandwidth figure is within a factor of three of the theoretical figure on this machine; a bandwidth below half
  of theoretical raises the coded warning; a run on battery still produces measurements and `ON_BATTERY`.
- **A-F02-17** The full probe writes at most one file outside the caller's output path, under `tmp/`, and the
  file is gone when the call returns (asserted by listing `tmp/` before and after); a `fast` probe writes
  nothing at all.
- **A-F02-18** `fire probe --save` writes `machine/profile.json`, moves the previous document into
  `machine/profiles/`, and keeps exactly 20 of them when run 25 times; without an initialised state root it
  exits 3, and while the lock is held it exits 4.
- **A-F02-19** `fire probe --json` prints exactly one JSON document; `fire probe` prints the readable summary;
  `--out` writes the same document to a file; `--fast --full` together is a usage error (exit 2).
- **A-F02-20** The three written golden profiles and the recorded one parse, pass the check of A-F02-1,
  satisfy A-F02-3, and a re-probe of this machine equals the recorded golden file on every field except the ones
  the comparison tolerates (free memory and disk, battery, thermal state, measurements, timestamps, process-
  specific graphics budget, and the inventory's file lists).
- **A-F02-21** `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass on
  Windows; `cargo deny check` passes with no new licence exception; the crate builds for all six targets in CI.

- **A-F02-22** The workspace manifest optimises `fire-probe` in the development profile at level 3; the build
  with that level forced to zero sets `fire_probe_unoptimised`, and the build as committed does not; under the
  flag a measurement carries the note and `confidence: low`. A stated bandwidth of 51.2 GB/s at low confidence
  with four modules is held against 6.4 GB/s: a reading of 1.3 raises the warning and a reading of 12 does not.
- **A-F02-23** The portable system-information library is a dependency of `fire-probe` for Windows and Linux
  only, and every name of it in the sources is in a module compiled for Windows alone or in an item whose
  condition is Windows, Linux or both. Asserted by a test that reads the manifest and the sources; and
  `cargo clippy -p fire-probe --target aarch64-apple-darwin` fails on a use that breaks it, because the use
  does not compile (D-F02-34).

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F02-1** | The architecture's outline shows `source` and `confidence` "on every fact". Does every scalar become an object? | No. Provenance sits beside the facts in a per-block `sources` map, so a knowledge-base predicate still reads `memory.total_bytes`. Every fact still has both, and the map's keys are checked against the block's fields by a test. |
| **Q-F02-2** | Should the probe compute usable model memory, the class and the tags, as was first proposed? | No — architecture §5 decides it: they are knowledge-base data in `classes/rules.yaml`. The probe leaves `summary` empty (D-F02-12). |
| **Q-F02-3** | `profile_hash`: how long, and over exactly what? | The full 64-character hexadecimal SHA-256 over the canonical document of D-F02-11. Truncating saves bytes in a file that is read by machines; the field is never shown to a user in full. |
| **Q-F02-4** | The architecture asks the probe to flag a bandwidth below half of the theoretical value, which is a threshold in code. | Applied as written, as the single exception, named `HALF_OF_THEORETICAL` with a comment pointing here. It is an observation about the probe's own measurement, not a statement about what the machine can run. If the knowledge base ever wants to move the ratio, it becomes a scan-specification-style input and the constant goes. |
| **Q-F02-5** | Should the probe prove a graphics memory budget by allocating about 80% of it? | Not in M1. It needs a compute stack (a Vulkan compute path) and it allocates most of the user's graphics memory for a second while their desktop is running. **M4:** built behind an option that is off by default, with the share supplied by the caller rather than held here (D-F02-48); not yet run on real hardware: it waits for a test machine. |
| **Q-F02-6** | Where do the engine and model-store locations come from before F03 exists? | `ScanSpec::builtin_fallback()`, a short list in one file with a comment saying it is a bridge, and the document records `scan_spec_source: fallback`. With F03, the fallback stays only for `--kb-source`-less development runs. |
| **Q-F02-7** | Does the probe read the firmware's product and vendor strings, which can identify a machine? | It reads them, matches them against a closed list of virtualisation vendors, keeps only the match, and discards the strings (D-F02-10). The laptop model string is not read at all. |
| **Q-F02-8** | Does querying a sleeping discrete graphics processor wake it, and should the probe avoid that on battery? | Unknown and unmeasured. The probe queries it anyway and records `ON_BATTERY`; deferring the query would make the fast probe's output depend on the power state, which is worse. **M4:** still open — it waits for a laptop with two graphics processors to measure on. The M4 readers add no new wake: the cross-vendor reader opens no logical device (D-F02-39). |
| **Q-F02-9** | Should the probe ask a running engine's endpoint whether it is alive? | Not in M1. It would give `fire-probe` a network client; the fact is worth less than the dependency. The scan specification already carries the endpoints, and F10 asks them. |
| **Q-F02-10** | Is `nvidia-smi`-style command-line fallback worth it when the management library fails to load? | Yes, as a last resort, with `source: cli` and confidence `medium`, because a machine whose library path is broken is exactly the machine that needs setting up. Not built in M1. **M4:** built (D-F02-46). |
| **Q-F02-11** | Memory kind and transfer rate on Linux need root. Ask, or leave the fact out? | Leave it out: `needs_admin`. The probe asking for a password to read a memory type would spend the user's trust on nothing. Theoretical bandwidth is then `null` and the measured figure carries the weight. |
| **Q-F02-12** | Apple's graphics facts need a framework at link time, which the cross-build cannot do. | They are `not_implemented_on_platform` in M1, and the decision of how to get them (link on a Mac builder, load at run time, or read the `sysctl` wired limit and stop there) is Q-F17-3's to settle. What `sysctl` gives is read. **M4, settled for the probe:** load at run time (D-F02-42). |
| **Q-F02-13** | How many models may a store scan report? | 2 000 files per store and 8 levels deep by default, from the scan specification so the knowledge base can change it. A truncated scan says so in `unknown[]`. A hub cache with tens of thousands of blobs must not turn a 1 s probe into a minute. |
| **Q-F02-14** | Should the full probe be allowed to take longer than 15 s on a slow machine? | The budget is a target, not a kill switch: a measurement that is still running at its own budget is abandoned, but the probe never reports a figure it did not finish measuring. Going over the whole budget raises `PROBE_BUDGET_EXCEEDED`. |
| **Q-F02-15** | Does the probe need the state root at all? | Only for `--save` and for the disk measurement's temporary file. Given neither, it runs with no state root, which is what the installer's first run and a bare `fire probe` on a stranger's machine need. |
| **Q-F02-16** | Test machines: only one Windows + NVIDIA laptop is at hand. | The three profiles for machines not at hand are **written** by hand from published figures, are marked `"recorded": false` in a sidecar note, and are fixtures for planning — never evidence about hardware. Each is replaced by a recorded capture once a test machine of that family is at hand. |
| **Q-F02-17** | Accelerators: the probe reports every NPU from the start. | On Linux it does (the accelerator class in `sysfs`). On Windows and macOS the enumeration needs interfaces that are M4, so `accelerators[]` is empty with an `unknown[]` entry there — the fact is declared missing rather than declared absent. **M4:** Windows enumerates them (D-F02-45); macOS stays open. |

## 7. M4 — every hardware family

M4's milestone is that the same path runs on every hardware family. For the probe that means one thing: the
document describes an AMD, an Intel, an Apple and a mixed machine as completely as it described an NVIDIA one
in M1, so that the knowledge base can choose an engine build for each from facts. Every rule of §1 holds
unchanged — facts, never conclusions; a fact not read is `null` with a reason; nothing changes the machine — and
two of them get sharper: **a library that is absent is a fact, not an error**, and **a table of devices is
knowledge-base data, not Rust**. Where a vendor's identifier has to become a name a recipe can key on (a PCI id
to an AMD `gfx` target on Windows, an Apple graphics generation to a chip), the probe reports the identifier and
the knowledge base keeps the table.

### What the document gains

```text
os.libc                    LibcFamily?  glibc | musl | other                     Linux
os.libc_version            string?      "2.39"                                   Linux
gpus[].memory_heaps[]      { size_bytes, device_local, budget_bytes?, usage_bytes? }   Windows, Linux
gpus[].links[]             { peer: DeviceId, kind: nvlink | xgmi, count }          Windows, Linux
gpus[].recommended_working_set_bytes   u64?                                      macOS (Apple silicon)
gpus[].driver.vulkan_api   string?      "1.3.280", the device's own Vulkan version  Windows, Linux
gpus[].driver.kernel_module string?     "amdgpu", "i915", "xe", "nvidia", "nouveau"  Linux
gpus[].compute.core_count  u32?         the vendor's own compute units (D-F02-42, D-F02-40, D-F02-41)
gpus[].compute.apple_generation string? "g14x", the graphics core's generation token  macOS
measurements.entries[].kind  + gpu_allocation                                     Windows, Linux (off by default)
```

Facts that existed and are now filled where M1 left them `null`: `gpus[].compute.amd_gfx` (Linux),
`gpus[].compute.metal_family` (macOS), `gpus[].backends.{vulkan,rocm,sycl,metal}`, `gpus[].kind`, `name`,
`vram_free_bytes` and `drives_display` for adapters no vendor library describes, `gpus[].pci.address` on Windows,
`gpus[].removable` on Linux, `cpu.sockets`, `cpu.numa_nodes`, `power.plan`, `network.online`,
`network.metered`, `os.wsl.guests` and `accelerators[]` on Windows, the processor's name on Windows on ARM.
`LibcFamily` and `GpuLinkKind` join the closed enumerations of D-F02-5; neither has an `Other(String)` arm.
No new warning code and no new missing-fact reason is needed: `library_absent`, `api_absent` and `api_failed`
already say everything a loaded library can say.

### Decisions

**D-F02-38 — Vendor libraries are opened by name at run time, from places a user cannot plant a file in, and
are never unloaded.** The Vulkan loader, the Level Zero loader, the ROCm management library, the Objective-C
runtime and Metal are opened through `libloading` (ISC, already in the tree beneath the NVIDIA wrapper, so no
new licence) and their functions are looked up by name. On Windows a library is opened from the system folder
only — never from the program's own folder or the search path — so a file dropped beside `fire.exe` cannot be
loaded in a vendor's name. On Linux the dynamic loader's own search is used with the library's versioned name
(`libvulkan.so.1`), plus one fixed vendor folder for ROCm (`/opt/rocm/lib`). On macOS by absolute system path.
The NVIDIA management library, which its wrapper opens, is given to the wrapper by its whole path on Windows: the
system folder's `nvml.dll`, then the one in `NVIDIA Corporation\NVSMI` below the programs' folder, where the drivers
of a few years ago put it. `gpu::nvml::open` is the one place that opens it.
A library once opened stays open for the life of the process: a graphics driver can leave threads of its own
behind, and unloading the code under them is how a probe crashes a program it was meant to describe.
Absent library: `library_absent`. A function the library does not export: `api_absent`. A call that fails:
`api_failed`. All vendor readers run at the same time on helper threads, each under the device budget
(2.5 s, D-F02-25), so the fast probe's budget is the slowest reader's and not their sum.

This is a third module allowed to call outside Rust (amends D-F02-29): `gpu::ffi`, the only place a loaded
library's function is called, with a `// SAFETY:` line at every call. Every structure it hands to a library is
declared with the layout the vendor's header gives, and a unit test asserts each one's size and the offset of
every field the probe reads, against the figures that header implies for a 64-bit target.

**D-F02-39 — The cross-vendor reader is the Vulkan loader, and it never opens a device.** The probe creates an
instance — at version 1.1 when the loader offers it, else 1.0 — with no layer and no extension of its own,
lists the physical devices, reads each one, and destroys the instance. It creates no logical device, allocates
nothing and submits nothing, so it wakes nothing the operating system's own adapter list does not already wake
(Q-F02-8). Per device it reads: the name, the vendor and device identifiers, the device type, the device's
Vulkan version, and the device's extension list; then, where the device offers them, the identifier properties
(the adapter's locally unique id, version 1.1), the driver properties (the driver's own version string, version
1.2 or its extension), the bus address (`VK_EXT_pci_bus_info`) and the memory heaps with the budget chained
(`VK_EXT_memory_budget`). A structure the device did not announce is never chained: that is invalid use, and
some drivers crash on it.

Each Vulkan device is matched to an adapter the platform listed — on Windows by the locally unique id, which the
graphics interface reports for the same adapter; on Linux by bus address; otherwise by vendor and device
identifier when exactly one adapter has them — and then only **fills what is still empty**: a vendor's
management library and the platform's own reading win over it. What it fills:

- `memory_heaps[]`, one entry per heap: size, whether it is device-local, and the budget and use the driver
  reports for this process. Always from Vulkan, because nothing else lists heaps.
- `vram_free_bytes`: the device-local heaps' budget minus their use, when no management library answered.
  This is the cross-vendor graphics memory budget, `source: api`, confidence `medium` (the budget is
  the driver's estimate for this process).
- `vram_total_bytes` for a discrete device with no better reading: the device-local heaps' sizes summed.
- `kind` from the device type when the platform could not tell (`discrete`, `integrated`, `virtual`).
- `name` when the platform gave none (Linux's `sysfs` gives none).
- `driver.vulkan_api`, and `driver.version` from the driver's own version string when the platform had none.
  The packed `driverVersion` number is **not** decoded: its layout differs per vendor, so decoding it is a
  table, and the string the driver writes itself says the same thing.
- `backends.vulkan`: `ok` when the loader listed the device. Loader present and device not listed: `unknown`
  with `api_failed` ("the loader lists no device for this adapter"). Loader absent: **`missing`** — a fact,
  which installing the loader changes, and not a gap, so it carries no `unknown[]` entry. `blocked` stays
  reserved for a refusal a warning can explain.

  *Amended at the knowledge base's request (R-K01-5, R-K01-6):* `BackendStatus` gains `missing` for
  every backend — the loader was looked for where the probe looks and is not installed (the NVIDIA management
  library, ROCm's, the Vulkan loader, Level Zero, Metal). This amends D-F02-16: `unknown` means only that
  the backend could not be asked, or was not asked on this platform, and still says why in `unknown[]`. A
  recipe that installs a loader keys on `missing`; a build that needs the loader keys on `ok`.

A Vulkan device that matches no adapter is added as one of its own — inside a container the graphics device can
be passed through with no `sysfs` entry — unless its type is "processor", which goes to `ignored_adapters[]` as
`software_renderer`. On Windows the Vulkan bus address is **not** used for the id: the id must not depend on
whether a loader answered in time (D-F02-8); D-F02-44 gives Windows its addresses from the platform. On Linux
`driver.kernel_module` is the name of the module the device's `driver` link points at, which tells the
open-source NVIDIA module from the vendor's, and `removable` is the bus's own `removable` attribute.

**D-F02-40 — AMD: the kernel says the target, the management library says the stack is there.** On Linux:

- Memory from `mem_info_vram_total` and `mem_info_vram_used` as in M1, and `shared_memory_bytes` from
  `mem_info_gtt_total`, which on an APU is the share of main memory the device may map (§4's APU cell).
- The `gfx` target and the compute-unit count from the compute driver's topology,
  `/sys/class/kfd/kfd/topology/nodes/*/properties`: `gfx_target_version` is the target's three numbers packed
  as `major·10000 + minor·100 + stepping`, and the name is `gfx` followed by the major, the minor and the
  stepping as one hexadecimal digit — `110000` is `gfx1100`, `90010` is `gfx90a`. That is the runtime's own
  naming rule, not a device table. `core_count` is `simd_count / simd_per_cu`. A node is matched to its card by
  `domain` and `location_id` (the bus, device and function packed as the bus number shifted by eight, the
  device by three, and the function), which is the card's bus address. These files belong to the kernel, so the
  target is known on a machine with no ROCm installed at all — which is the machine the knowledge base most
  needs to choose a ROCm build for. `source: sysfs`, `high`.
- ROCm's management library (`librocm_smi64.so`, by name, then from `/opt/rocm/lib`): initialised, its device
  count and each device's bus id read, then shut down. A card it lists gets `backends.rocm = ok` — the user
  space of the compute stack is installed and sees it. Absent: `unknown`, `library_absent`.
- Only when the topology files cannot be read, `rocminfo` is asked for the target (D-F02-46).

On Windows memory comes from the adapter list (the registry's 64-bit value and the graphics interface) as in
M1, and `amd_gfx` stays `null` with `not_implemented_on_platform` and a detail saying the knowledge base maps it
from the PCI id. That table is the knowledge base's (`source: kb_table` when F03 fills it), not the probe's.
`backends.rocm` on Windows: `unknown`, `not_implemented_on_platform`.

**D-F02-41 — Intel: Level Zero, for the graphics processor and the NPU alike.** The Level Zero loader
(`ze_loader.dll` from the system folder, `libze_loader.so.1`) is opened by name, initialised for every device
type, and each driver's devices are listed with their properties and memory properties:

- A graphics device: matched to its adapter by vendor and device identifier; `vram_total_bytes` from the sum of
  its memory properties for a discrete device (`shared_memory_bytes` for an integrated one, whose "device
  memory" is main memory), `kind` from the integrated flag, `core_count` as slices × sub-slices per slice —
  Intel's Xe cores — and `backends.sycl = ok`, because Level Zero is the layer Intel's compute runtime runs on.
  A sub-device is not a second card: only root devices are listed.
- A device of the NPU type: an entry of `accelerators[]` (`npu:intel:<n>`), with its name.

Absent loader: `backends.sycl` stays `unknown` with `library_absent`.

**D-F02-42 — Apple: Metal is loaded at run time, and the graphics core count comes from the registry tool.**
This settles Q-F02-12 and, for the probe, Q-F17-3: a framework is **loaded at run time**, never linked, so the
macOS builds keep cross-building from Linux. The Objective-C runtime (`/usr/lib/libobjc.A.dylib`) and Metal
(`/System/Library/Frameworks/Metal.framework/Metal`) are opened by absolute path; the system's default device is
created inside an autorelease pool, asked for its name, `recommendedMaxWorkingSetSize` and
`hasUnifiedMemory`, and asked `supportsFamily:` for each Apple family from the highest down — the first it
supports is `compute.metal_family` (`apple9`) — and then released. A device that answered gives
`backends.metal = ok`. Every message is sent through the runtime's dispatch function cast to the exact
signature of that message, which is what the ARM64 calling convention requires. **Core Graphics is opened
first** (`/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics`, by absolute path, never called):
Apple documents that on macOS the system provides a default Metal device only to a process that has Core
Graphics loaded, which a command-line program does not by default. Its absence is not
a failure. Only the default device is read; a Mac with two graphics processors (an Intel Mac with a discrete
card, or one with an external card) is D-F02-62's.

The graphics core count and generation are not in Metal's interface. They are properties of the accelerator's
entry in the I/O registry, read through the system's own `ioreg` (`-r -c AGXAccelerator -d 1`), parsed from its
documented text form: `"gpu-core-count" = N` is `compute.core_count`, and the entry's class name
(`AGXAcceleratorG14X`) gives `compute.apple_generation` as the token after the prefix, lower-cased (`g14x`).
Which chip a token is, is knowledge-base data. `source: cli`, `medium`, like `sysctl` before D-F02-49 — the
direct call is the IOKit framework, which would be a second framework loaded for two numbers.

**D-F02-43 — The C library on Linux.** Fire's Linux builds are linked against the system's glibc (D-F17-1,
D-F17-2), so the library itself is asked its version (`gnu_get_libc_version`, `source: api`, `high`):
`os.libc = glibc`, `os.libc_version = "2.39"`. A musl system is recognised by its dynamic loader's file
(`/lib/ld-musl-*.so.1`) with the version `null` (`not_implemented_on_platform`): a glibc build of Fire does not
start there without a compatibility layer, so that branch is a fact for the record and not a supported path.
Elsewhere both fields are `null` with `not_applicable`. The macOS version an engine's minimum is checked against
is the existing `os.version` (`14.6`, cut to a major and a minor); TensorFold's "macOS 13 or newer" is
`{ fact: os.version, ver_gte: "13" }` and its "glibc 2.28 or newer" is `{ fact: os.libc_version, ver_gte: "2.28" }`.

**D-F02-44 — Several graphics processors: stable ids, peers, displays.** On Windows each adapter gets its bus
address from the device-setup interface's location of the present display devices, matched by vendor and
device identifier and used **only when exactly one present device and exactly one listed adapter carry that
pair** — two identical cards keep form 3 and 4 ids rather than risk swapping them. So a Windows id moves from
form 3 to form 1 once, on the first M4 probe; the recorded Windows profile is recorded again for it.
Peer links: NVIDIA's management library lists each active NVLink and the bus address at its far end, which
becomes `links[] { peer, kind: nvlink, count }` (count = active links to that peer); on Linux the compute
driver's topology lists AMD's links (`io_links/*/properties`, type 11 is XGMI). A PCIe peer-to-peer path is
not listed: whether it works is a property of the platform's bridges that only a transfer can show.
`drives_display`: on Windows whether the adapter has an output attached (the graphics interface's first
output); on Linux whether any of the card's connectors reports `connected`. Hybrid laptops need no new field:
`kind`, `drives_display` and `power.ac_online` are the facts a rule keys on, and Q-F02-8 stays open.

**D-F02-45 — The Windows facts M1 left open.** All read-only, all without elevation:

- `cpu.sockets`: the number of processor-package entries of the logical-processor relationship.
  `cpu.numa_nodes`: the highest node number plus one.
- `power.plan`: the registry's active scheme (`Control\Power\User\PowerSchemes`, `ActivePowerScheme`), and on
  Windows 10 and 11 the power-mode overlay for the current power source where one is set — the overlay is what
  the user's slider moves. Both are mapped from the identifiers the operating system defines for them to
  `power_saver` · `balanced` · `performance`, anything else `other`. That is the operating system's own
  vocabulary, like a PCI vendor id, not a table of devices.
- `network.online` and `network.metered`: the network-list interface's connectivity and the cost of the
  connection (a fixed or a variable cost is metered; no cost flags at all is `null`), asked on a helper thread
  with its own apartment, so the caller's threading model is untouched. The probe sends nothing. `online` means
  what it means on Linux — **a route out**: traffic on a subnet, a local network or the internet over either
  IP version. It is not the system's own "internet reached" flag: that flag is the result of a check the system
  makes against a host of its own choosing, and on a network that blocks that check it says "no internet"
  while the machine downloads. `OFFLINE` and `METERED_NETWORK` are raised from these.
- `os.wsl.guests`: the names of the registered distributions, from the current user's registry. Read from the
  registry and not from `wsl.exe`, because running the tool can start the subsystem's virtual machine. The
  names are the distributions' own (`Ubuntu-24.04`) or names the user chose; they are not host or user names
  (D-F02-10), and nothing else of the entries is kept.
- `accelerators[]`: the **present** devices of the compute-accelerator device class, from the device-setup
  interface, with the description and driver version their driver key holds and the vendor from the hardware
  id. An empty class is now a fact (no entry in `unknown[]`). Intel's NPU is also listed by Level Zero; the two
  readings are one entry.
- Inside a subsystem guest on Linux (the other side): `/dev/dxg` is the paravirtual graphics device, so an
  adapter the management library reports there has `kind: virtual`.
- `os.is_cloud` and `os.cloud_provider` on macOS: `null` with `api_absent` — a rented Mac carries Apple's own
  firmware strings and the probe calls no metadata service (D-F02-32).

**D-F02-46 — The command-line fallbacks (Q-F02-10).** Only when the library route failed and the
platform lists a device of that vendor: NVIDIA's `nvidia-smi` with a CSV query of bus id, name, total and free
memory, driver version and compute capability; AMD's `rocminfo` for the `gfx` target when the topology files
cannot be read. Each tool is run from its fixed system location (the system folder on Windows, `/usr/bin` and
`/opt/rocm/bin` on Linux), never through the search path; its standard output only is read; it runs under the
device budget and is killed by its own handle when late; its facts are `source: cli`, confidence `medium`, and
lose to every library reading. Its parsers are tested on text fixtures written from the tools' documented
output formats, marked as written.

**D-F02-47 — Windows on ARM.** The same Windows readers, with three differences: the processor's name comes from
the registry's description of processor 0, because an ARM processor carries no brand string; the caches are
`null` with `api_absent`; and an instruction-set feature Windows' feature query does not cover is `null` with
`api_absent`, never `false` — only `neon` and `dotprod` are answered both ways, and a feature the query reports
present is `true` (D-F02-19). The 8-bit matrix instructions (`i8mm`), which an engine's Windows-on-ARM build
needs, are also asked of the query by their number (66, answered from Windows 11 24H2): a yes is `true`, and a
no is `null` with `api_absent`, because an older Windows says no to a number it does not know. The hypervisor
leaf does not exist on ARM, so `hypervisor_present` is `null`
there and `is_vm` still comes from the firmware strings. Compiled here for `aarch64-pc-windows-gnullvm`;
never run.

**D-F02-48 — The graphics allocation test, off by default (Q-F02-5).** `ProbeOptions` gains
`gpu_allocation: Option<GpuAllocation { share_percent }>`, `None` by default, honoured only at `full` depth. The
share is the caller's — the knowledge base's — because how much of a budget to prove is a threshold, and the
probe holds none (D-F02-12). The work is behind a trait, `GpuAllocator`, so a test hands in a recording
stand-in and the real allocator is never reached by the test suite. The real one, through Vulkan: for each
device with a budget, a logical device with one queue, device-local memory allocated in 256 MiB blocks until
the share of the budget is reached or an allocation fails, every block freed, the device destroyed. The entry is
`kind: gpu_allocation`, the bytes that were allocated, unit `bytes`, with a note when it stopped early. It
allocates most of the user's graphics memory for about a second, which is why it is off, why `fire probe` asks
for it only by an explicit switch (D-F02-63), and why it is **not yet run on real hardware**.

**D-F02-49 — macOS reads its key-value facts directly, and states its free memory.** The keys `sysctl` answered in M1 are read
through `sysctlbyname` in the system's base library, so the probe starts no process for them; their `sources`
become `api`. The parsers do not change: the direct read formats each key's value as the command printed it,
including `vm.swapusage`, which is a structure and is written in the command's own `total = …M` form. Compiled
here for both macOS targets; never run. *At the knowledge base's request:* `memory.available_bytes`
on macOS, from the kernel's 64-bit page statistics (the first revision of the structure, which every macOS
answers): the free pages, which include the speculative ones, plus the inactive pages, times `hw.pagesize` —
what a new program could have without pushing anything out. It is the one reading of free memory every start
is checked against (`memory_now`, AR-F02-1), so the probe and a start agree, at confidence `medium`.

### Acceptance criteria (M4)

- **A-F02-24** Each loaded-library structure has the size and field offsets its vendor's header gives for a
  64-bit target (unit tests in `gpu::ffi`); `gpu/ffi.rs` is the third and last module the discipline test
  allows to be unsafe.
- **A-F02-25** With no Vulkan loader on the machine — the development machine — the probe succeeds, every
  device's `backends.vulkan` is `missing` (D-F02-16 as amended above), and `memory_heaps` is empty with an
  entry saying `library_absent`.
  With a recorded Vulkan reading (a stand-in for the loader), heaps, budget, kind, name, the Vulkan version and
  `backends.vulkan = ok` land on the adapter it matches by id, by address and by identifiers, a vendor library's
  memory is never overwritten, and a processor-type device lands in `ignored_adapters[]`.
- **A-F02-26** The topology parser turns `gfx_target_version` into the target name for every packing in its
  fixture set (`gfx900`, `gfx90a`, `gfx942`, `gfx1030`, `gfx1100`, `gfx1151`, `gfx1201`), counts compute units,
  and matches a node to its card by bus address; a missing or malformed file is `parse_failed`, never a panic.
- **A-F02-27** A recorded Level Zero reading puts a discrete card's memory, an integrated device's shared
  memory, the Xe-core count and `backends.sycl = ok` on the matching adapter, and an NPU into `accelerators[]`.
- **A-F02-28** The `ioreg` parser reads the core count and the generation token from a written fixture; the
  Metal family is the highest family a recorded reading answers yes to.
- **A-F02-29** `os.libc` and `os.libc_version` are filled on the pipeline's Linux test run; their parsers
  recognise a musl loader file and a glibc version string.
- **A-F02-30** On the development machine: `cpu.sockets` and `cpu.numa_nodes` are filled, `power.plan` is
  filled, `network.online` and `network.metered` are filled, `accelerators[]` is a fact (empty, no entry),
  `os.wsl.guests` is read, and the integrated adapter has a bus address and therefore a form-1 id; the recorded
  profile is re-recorded once for it and the hash test still holds across two probes.
- **A-F02-31** The `nvidia-smi` and `rocminfo` parsers read their written fixtures; a tool that is late is
  killed and its facts are missing with `timed_out`; a tool is never looked up on the search path (a test
  reads the sources for the fixed locations).
- **A-F02-32** The allocation test runs only at `full` depth with the option set, calls the allocator it was
  handed with the caller's share, records `gpu_allocation` in bytes, and with the option unset the allocator is
  never called (recording stand-in).
- **A-F02-33** On Windows on ARM a feature the platform's query does not cover is `null` with `api_absent`
  (a unit test over the mapping); `cargo clippy -p fire-probe` is clean for `aarch64-pc-windows-gnullvm`,
  `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin` and `x86_64-apple-darwin` on the development machine,
  and the six cross-builds are green in the pipeline.
- **A-F02-34** The schemas, the local API's description and the view's generated types carry the new fields;
  the written golden profiles carry them as `null` or empty with an entry, and every A-F02-3 walk still holds.

### Who is using the machine, and how an engine is told which device

A plan needs four more facts: who holds a graphics processor now, whether an NVIDIA card may be used at all,
how far memory can spill, and how a device the plan chose is named to an engine. Each is a field below; what
is not read here is said with each.

```text
gpus[].processes            [ { pid, name?, used_memory_bytes? } ]?   null = could not be seen, [] = none
gpus[].compute_mode         default | exclusive_thread | exclusive_process | prohibited     NVIDIA
gpus[].mig_enabled          bool?                                                          NVIDIA
gpus[].mig_pending          bool?                                                          NVIDIA
gpus[].luid                 string? (16 hexadecimal characters)                            Windows
gpus[].vulkan_uuid          string? (8-4-4-4-12)                                           Windows, Linux
memory.pressure             normal | warning | critical                                    macOS
memory.commit_limit_bytes   u64?                                                           Windows, Linux
memory.commit_used_bytes    u64?                                                           Windows, Linux
```

**D-F02-50 — Who uses each graphics processor: "unknown" is never "none".** `gpus[].processes` is the one
list in the document that is `null` rather than empty when it could not be read, because here the two answers
lead to opposite plans: an empty list lets a plan say the card is free, `null` makes it say it does not know,
and only a non-empty list lets it say "close these programs" instead of "too small". Each entry is the process
id, the name of its program file — never a folder, a path or an argument (D-F02-10) — and the device memory it
holds where the driver reports it. NVIDIA: the management library's compute and graphics lists together, one
entry per process with the most memory either gives it; either list failing makes the whole `null`, since a
partial list would read as "these and no others". On Windows the driver model reports no per-process memory,
so `used_memory_bytes` is `null` there. Inside a subsystem guest or a container the driver's lists are empty
whatever runs (they hold the host's processes, which the guest cannot see), so an empty list there becomes
`null` with `api_absent`. Other vendors: `null` with `not_implemented_on_platform` here; D-F02-60
reads them. The names come from the system (`/proc/<pid>/comm`; the process-image query on Windows), and a
process the system will not open for a query keeps its id with a `null` name.

**D-F02-51 — Whether an NVIDIA card may be used at all.** `compute_mode` from the management library — a card in
`prohibited` runs no compute, one in `exclusive_process` holds one process at a time — and `mig_enabled` /
`mig_pending`: a card split into partitions cannot be used whole, and the pending value says what the next
reset brings. A card that cannot be split answers "not supported", which is written `false` (a fact). Other
vendors: `not_applicable`.

**D-F02-52 — How hard memory is pressed, and how far it can spill.** `memory.pressure` is macOS's own level
(`kern.memorystatus_vm_pressure_level`: 1 normal, 2 warning, 4 critical), read beside `available_bytes`.
`memory.commit_limit_bytes` and `commit_used_bytes` are the commit limit and the memory committed now — on
Windows from the system's memory status (main memory plus the page file), on Linux from `CommitLimit` and
`Committed_AS` (enforced only under strict accounting, reported as the kernel states them) — which bound how
far memory-mapped weights can spill before the system refuses. All three move and the golden comparison
tolerates them. Pressure on Windows and Linux is D-F02-61's; commit on macOS is nobody's (it has no commit
limit, `not_applicable`).

**D-F02-53 — An engine's device index is mapped from a stable id, never assumed.** Runtimes number devices in
orders of their own: the CUDA runtime by speed unless told to use the bus order, AMD's runtime on Windows with
the integrated device first, a Vulkan engine in the loader's order, which can change with a driver. So Fire
never passes "device 0" because the plan's device came first in `gpus[]`. The probe reports, per device, every
identifier a runtime enumerates by: the bus address (`pci.address`, which the CUDA and HIP runtimes order by
when asked to), the vendor's UUID (`uuid`, the CUDA runtime's `GPU-…` id), the locally unique id on Windows
(`luid`, by which the graphics interface, DirectML and the Vulkan loader list adapters) and the Vulkan device
UUID (`vulkan_uuid`). Which order each engine uses, and which identifier selects a device in it, is
knowledge-base data stated per engine; the run maps the plan's stable id to that engine's index or
selector at start, and refuses rather than guesses when no identifier matches. `luid` changes when the machine
starts again, so it maps and is never an id (D-F02-8), and the golden comparison tolerates it.

- **A-F02-35** A device whose processes could not be listed is `null` with an entry; one with none is `[]`
  with no entry; inside a guest or a container an empty list becomes `null` (unit tests over `assemble` and
  the merge of the two NVIDIA lists).
- **A-F02-36** The NVIDIA compute mode and the multi-instance flags are filled from a recorded reading, and
  "not supported" is `false`.
- **A-F02-37** On the development machine `commit_limit_bytes` and `commit_used_bytes` are filled and the
  second is not above the first; the Linux and macOS parsers read their fixtures.
- **A-F02-38** On the development machine the adapter carries its `luid`; the `vulkan_uuid` is `null` with
  `library_absent` (no loader here).

### What stays unproven, and where it needs proving

These wait for a test machine of each family. Each reading half below is compiled by the
cross-builds and has its parsers or a recorded stand-in tested; none has spoken to the hardware.

| Reader | Needs |
|---|---|
| Vulkan: instance, heaps, budget, matching by locally unique id and by address | any Windows or Linux machine with a Vulkan driver (an NVIDIA laptop is enough for the budget and the LUID match; AMD or Intel for the `kind`/name fill) |
| AMD topology, ROCm SMI, `rocminfo` | Linux with an AMD card or APU, with and without ROCm installed |
| Level Zero, Intel NPU on Windows and Linux | an Intel Arc card or a Core Ultra laptop |
| Metal and `ioreg` | any Apple-silicon Mac |
| `sysctlbyname` reads (D-F02-49) | any Mac |
| NVLink and XGMI peers | a two-card server |
| `nvidia-smi` fallback | an NVIDIA machine whose management library is broken |
| The allocation test | a machine with a discrete card, run on purpose by a person |
| Windows on ARM | a Snapdragon laptop |
| The C library reading | runs in the pipeline's Linux test job; a musl system is not a supported path |
| Q-F02-8, hybrid graphics on battery | a laptop with two graphics processors |
| NVIDIA processes, compute mode, multi-instance flags (D-F02-50, D-F02-51) | any NVIDIA machine; a datacentre card for the multi-instance mode |
| macOS memory pressure (D-F02-52) | any Mac |
| Linux commit figures (D-F02-52) | runs in the pipeline's Linux test job |

## 8. M4 — what a run that installs and restarts needs to know (F04's `AR-F02-10` … `AR-F02-12`)

A recipe that installs a system package, runs an installer or waits for a restart needs three facts the document
did not carry: which boot this is, what the system can install and run with, and whether the shared runtimes an
engine build loads are there. Every rule of §1 and §7 holds: facts, never conclusions; read without elevation and
without changing anything; a reader behind a trait with recorded readings for the tests; a fact not read is
`null` with a reason, and **a list that could not be read is `null`, never `[]`** (D-F02-50's rule).

```text
os.boot                         string?    the identity of this boot                      all
os.package_managers             [PkgManager]?  apt | dnf | zypper | pacman | winget | brew   all
os.container.installed          [ContainerRuntime]?  docker | podman                     all
os.runtimes.vc_runtime          SharedRuntime?  { status: present | missing, version? }  Windows
os.runtimes.vulkan_loader       SharedRuntime?  { status: present | missing, version? }  Windows, Linux
```

**D-F02-54 — The boot's identity** (`AR-F02-10`; F04 D-F04-84). Linux: `/proc/sys/kernel/random/boot_id`, the
kernel's random identifier of this boot (`source: file`, `high`). macOS: `kern.boottime`, read through
`sysctlbyname` as D-F02-49 reads every key, written as the boot's time in RFC 3339 to the second (`api`, `high`).
Windows: the time since the system started (`GetTickCount64`) taken from the time now, written the same way
(`api`, `medium`: two readings of one boot can differ by a second). `fire_types::facts::same_boot(a, b)` is the one
comparison: two RFC 3339 times within ten seconds are the same boot, anything else is compared as text — so
Windows' jitter never reads as a restart and a restart is never within ten seconds of the boot before it. The
fact moves at every boot: it is not in the profile hash, and the golden comparison tolerates it. `fire setup`
reads the boot it waits on through `fire_probe::boot()`, the same reader, so a run that waits and the document
that describes the machine agree (amends F04 D-F04-84's "until the probe reports it").

**D-F02-55 — What the system can install with, and which container runtimes it has** (`AR-F02-11`). A package
manager is present when its program is at the system's own location: `/usr/bin/apt-get` with
`/usr/bin/dpkg-query`, `/usr/bin/dnf` with `/usr/bin/rpm`, `/usr/bin/zypper`, `/usr/bin/pacman` (Linux);
`winget.exe` under the person's `%LOCALAPPDATA%\Microsoft\WindowsApps` (Windows, where the system places its
alias); `/opt/homebrew/bin/brew` or `/usr/local/bin/brew` (macOS). A container runtime is installed when
`docker` or `podman` is at `/usr/bin`, `/usr/local/bin` (Linux, macOS) or under `%ProgramFiles%` in the folder
its maker installs to (Windows). The search path is never read, nothing is started, and the document holds the
**kinds only**, never a path (D-F02-10): the executor, when `container` is built, takes the program from the same
table (`fire_probe::installed::program`), never from the document. `[]` is a fact — none at any of those places —
and needs no entry. On a system where a manager cannot exist (`winget` on Linux) it is not looked for.

**D-F02-56 — The shared runtimes an engine build loads** (`AR-F02-12`; the knowledge base's R-K01-6).

- *The Visual C++ runtime, on Windows.* Every Windows archive of the first engine imports `VCRUNTIME140.dll` and
  `MSVCP140.dll` from the system folder (the knowledge base's K01). `present` when both are in the system folder
  (`%SystemRoot%\System32`, the native one, which is where a 64-bit process looks), `missing` when either is not;
  `version` is the file version of `vcruntime140.dll` from its version resource (`14.50.35719.0`) — the file that
  is loaded, which is not always what the redistributable's registry key says (on the development machine the
  two registry views say 14.50 and 14.44, and the file says 14.50). Not on Windows: `null`, `not_applicable`.
- *The Vulkan loader, on Linux and Windows.* The probe already opens the loader by name (D-F02-38): `present` when
  it opened, `missing` when it is absent (`libvulkan.so.1`; `vulkan-1.dll` in the system folder); `version` is
  the instance version the loader reports (`vkEnumerateInstanceVersion`, packed as the interface's header says:
  major, minor, patch), `null` with `api_absent` for a 1.0 loader that has no such call. macOS: `null`,
  `not_applicable` (a Vulkan layer over Metal is no system loader). A loader that opened and failed later is still
  `present`: whether the cards are listed is `gpus[].backends.vulkan`.
- A recipe asks `{ fact: os.runtimes.vc_runtime.status, eq: missing }` to install it and `{ fact:
  os.runtimes.vc_runtime.version, ver_gte: "14.40" }` to skip it; which minimum an engine needs is the knowledge
  base's (KR-57).

- **A-F02-39** `os.boot`: the Linux parser reads a recorded `boot_id`; the macOS and Windows writers give RFC 3339
  to the second; `same_boot` holds within ten seconds and not past them, and compares other text exactly; on the
  development machine two probes give the same boot, and the hash test still holds.
- **A-F02-40** Over a recorded file system (a reader behind a trait), each manager and runtime is found at its
  place and not elsewhere; none found is `[]` with no entry; a place that could not be read makes the list `null`
  with an entry; a test reads the sources for the search path and finds none.
- **A-F02-41** On the development machine `vc_runtime` is `present` with the version of the file; with a recorded
  reading it is `missing` when either file is absent; `vulkan_loader` is `missing` (no loader here) and, with a
  recorded Vulkan reading, `present` with the loader's version; on macOS both are `not_applicable`.
- **A-F02-42** The schemas, the local API's description and the view's generated types carry the new fields;
  the recorded profile of the development machine carries them as it reads them, and every A-F02-3 walk still
  holds. The three written profiles are left as they are — a profile written before these facts reads them as
  absent — because each is also the knowledge base's evaluation copy, byte for byte, and the base every derived
  profile is written from (F09): writing them again is the knowledge base's, with its
  copy (`KR-57`). So that such a profile reads back byte for byte, the four fields are left out of a
  document when they hold nothing (`boot`, `package_managers`, `container.installed` absent; `runtimes` absent when
  neither runtime is stated): an absent field reads as `null`, and one the probe could not read is still listed
  in `unknown[]`. The local API's description has them as optional for the same reason.

| Reader | Its runtime proof needs |
|---|---|
| `os.boot` after a restart, on all three systems | a test machine of each system (the development machine is never restarted) |
| Package managers and container runtimes found | a Debian-family and a Fedora-family Linux machine; a Mac with Homebrew; a Windows machine with Docker Desktop |
| The Vulkan loader's version | a Linux or Windows machine with a Vulkan driver |
| The Visual C++ runtime `missing` | a fresh Windows install (the development machine has it) |

## 9. M4 — the Vulkan and Level Zero readings in a child process

Creating a Vulkan instance loads every implicit layer installed on the machine — overlays, capture and recording
tools, device-selection layers — and every driver. The helper thread's deadline of D-F02-38 covers a hang; it
does not cover a crash, which takes down whatever program probed: `fire probe`, `fire setup`, and `fire serve`,
which reads the same list again at every start of an engine (F10, D-F10-63).

**D-F02-57 — The Vulkan and Level Zero readers run in a child process, Fire's own executable, with a deadline.**

- *Which program.* A host that can answer a reader's request says so once, at the start of its `main`:
  `fire_probe::isolate::answer_if_asked()` answers a request and ends the process (the hidden first argument
  `--fire-probe-reader vulkan|level-zero`, read before the argument parser), and `fire_probe::isolate::enable()`
  then marks the executable as one the probe may start for a reader. `fire` does both. A host that did not
  enable — a test binary, another program that links the crate — reads in its own process as before: a test
  binary started with an argument it does not know would run its tests instead.
- *What the child is given.* The parent's own environment, so the loader finds the same drivers; for Vulkan
  also `VK_LOADER_LAYERS_DISABLE=~implicit~`, the loader's documented way to switch every implicit layer off
  for one process (loader 1.3.234 and newer; an older loader ignores it and loads them, and a crash then still
  ends only the child). Level Zero has no implicit layers — its loader enables a layer only when a variable
  asks — so its child is given the parent's environment without `ZE_ENABLE_VALIDATION_LAYER` and
  `ZE_ENABLE_TRACING_LAYER`. Nothing on standard input; standard error is discarded; standard output carries one
  JSON document, read up to 1 MiB.
- *What it answers.* The reading as the in-process reader returns it — absent, failed with the step, or listed
  with every device in the loader's order — and, for Vulkan, the loader's version (`os.runtimes.vulkan_loader`),
  which the parent records as if it had read it.
- *The deadline.* The vendor readers' budget (D-F02-38), the same deadline as in-process. At the deadline the
  child is ended through its own handle and waited for, and the reading is the one a late in-process reader has
  (`timed_out`, `probe_reader_timed_out`). A child that ends without a document — a driver, an overlay or a
  layer crashed it — or with one that does not read is `Reading::Failed` naming how it ended, which the merge
  turns into `api_failed` as it does any failed call; the probe goes on.
- *What does not change.* Both readings are merged exactly as in-process readings are; the readers still run at the same time;
  the parent opens no Vulkan or Level Zero library at all when the child is used. The allocation test of
  D-F02-48 stays in the probing process: it is off by default, asked for by name, and allocates through a
  logical device a child could not hand back.

The same Vulkan reading is what F10 maps a plan's device through (D-F10-63): the device's position in that list
is the index the first engine's `GGML_VK_VISIBLE_DEVICES` takes, found by `vulkan_uuid`, and the engine is
started with the same loader variable, so both list the devices in one order. This is the probe's half of
D-F02-53: the probe reports the identifiers; the mapping is F10's.

- **A-F02-43** A reading round-trips through the child's document for every shape (absent, failed, listed with
  heaps, identifiers and the loader's version). Over a recording stand-in for the child: a document is merged as
  the in-process reading was; a child that ends without one is `api_failed`; one that does not answer by the
  deadline is ended and the facts are `timed_out`; the Vulkan child's environment holds the loader variable and
  the Level Zero child's does not hold its two. On the development machine `fire --fire-probe-reader vulkan`
  answers `absent`, a `fire probe` reads as before (the hash test holds), and a host that did not enable reads in
  its own process.

| Reader | Its runtime proof needs |
|---|---|
| A driver or an overlay that crashes the child, and the probe going on | a Windows machine with a capture overlay installed, and a Linux machine with a Mesa driver |
| The loader variable honoured, and the order the engine sees equal to the child's | a Linux machine with a card beside processor graphics and a device-selection layer installed |
| Level Zero in a child | an Intel Arc card or a Core Ultra laptop |

## 10. M4 — the probe's remaining readings

Three readings §7 leaves out, the allocation test's switch on the command, and the view's recordings taken
again with §7's facts. The Vulkan reading in a child process (§9) and the device selection are not touched
here. Every rule of §1 and §7 holds:
read-only, no elevation, a reader behind a seam with recorded readings for the tests, "unknown" never "none".

```text
gpus[].processes            now read for every vendor on Windows, and for AMD and Intel on Linux
memory.pressure             now read on Windows too
memory.stall                { some_avg10, some_avg60, full_avg10, full_avg60 }?      Linux
```

**D-F02-60 — Who uses a graphics processor, every vendor** (extends D-F02-50).

- *Windows, every vendor:* the system's graphics performance counters, `GPU Process Memory`, read once through
  the performance-data interface (the language-neutral counter paths `\GPU Process Memory(*)\Dedicated Usage`
  and `\…\Shared Usage`). Each instance is named `pid_<pid>_luid_<high>_<low>_phys_<n>`: the process, and the
  adapter by the locally unique id the probe already reads (D-F02-53). A process is listed on an adapter when
  the memory it holds there is above zero — the dedicated usage on a discrete adapter; dedicated and shared
  together on any other (an integrated one, whose memory is the shared memory, or one whose kind is not known:
  the development machine's integrated adapter reports a little dedicated memory and stays `unknown`) — and
  `used_memory_bytes` is that figure.
  The counters hold every account's processes and need no administrator (`source: api`, `high`). NVIDIA's own
  list (D-F02-50) stays the reading of an NVIDIA card; a process it lists without memory — the management
  library reports none under the Windows driver model — takes the counters' figure for the same process and
  adapter. Counters that cannot be opened leave every list as the vendor readers left it, with `api_failed` for
  the others. Names come from the process-image query, as D-F02-50's do.
- *Linux, every card a kernel graphics driver serves* (AMD, Intel; the NVIDIA proprietary driver keeps its
  library): the kernel's per-client statistics, `/proc/<pid>/fdinfo/<fd>` of each open device file, in the
  kernel's documented format (`drm-driver`, `drm-pdev`, `drm-client-id`, `drm-resident-<region>`, else
  `drm-total-<region>`, else the older `drm-memory-<region>`). A client is matched to its card by `drm-pdev`,
  the card's bus address; two descriptors of one client (`drm-client-id`) count once; `used_memory_bytes` is the
  sum over the client's regions. AMD's compute driver also lists every process that holds compute memory, of
  every account: `/sys/class/kfd/kfd/proc/<pid>/vram_<gpu_id>`, matched by the topology's `gpu_id`, which the
  probe already reads (D-F02-40). A process whose descriptor folder the person's account cannot read (another
  account's) is not seen through the statistics: when any such folder was met, an empty list is `null` with
  `permission_denied` — empty would read as free — and a list that is not empty is kept, at confidence `medium`,
  because the programs it names do hold the card and others may too.
- *Apple:* `null` with `api_absent`: no reading of it needs no framework (D-F02-50).
- The text of the counters' instance names, of an `fdinfo` file and of the compute driver's folder are parsed by
  functions tested on written fixtures, on every system.

**D-F02-61 — Memory pressure on Windows and Linux** (extends D-F02-52).

- *Windows:* the system's own two memory notifications, asked once and closed: the high-memory one signalled is
  `normal`; the low-memory one signalled is `critical`; neither is `warning`. Like macOS's level, it is the
  system's own judgement, so the enumeration is kept (`source: api`, `high`).
- *Linux:* the kernel's pressure-stall figures (`/proc/pressure/memory`) mean something else — the share of
  recent time in which some, or all, runnable tasks waited for memory — so they are not mapped onto the
  enumeration: they are a field of their own, `memory.stall { some_avg10, some_avg60, full_avg10, full_avg60 }`,
  in percent as the kernel writes them. `memory.pressure` stays `null` on Linux with `not_applicable`. A kernel
  without the file (older than 4.20, or built without it) is `null` with `api_absent`. The figures a rule keys
  on are the knowledge base's; its copy of the profile's schema carries the field.
- `memory.stall` is left out of the document when it holds nothing (`null` on Windows and macOS with
  `not_applicable`, listed in `unknown[]`), as D-F02-56's fields are, so a written profile reads back byte for
  byte. All of it moves, and the golden comparison tolerates it.

**D-F02-62 — Every Metal device** (extends D-F02-42). On macOS the probe asks Metal for every device
(`MTLCopyAllDevices`, which returns a retained array) instead of the default one. Inside the same autorelease
pool it reads the array's `count`, each device by `objectAtIndex:`, describes each as D-F02-42 does and also
asks `isLowPower`, `isRemovable` and `hasUnifiedMemory`, each message through the dispatch function cast to its
exact signature; then releases the array once — the devices are the array's, and are not released one by one.
Apple silicon has one device, merged on the one adapter as before. A Mac on x86-64 — which before this had no
adapter at all — gets one adapter per device: `kind` integrated when its memory is unified, discrete otherwise;
`removable` from `isRemovable` (an external card); the vendor from the leading word of the name the system gives
the device, among the three whose cards Macs have carried (`AMD`, `Intel`, `NVIDIA`; anything else `other`), at
`derived`, `medium`; its working set as `recommended_working_set_bytes`. Such a device has no bus address and no
vendor id here, so its id is the counted form, with `DEVICE_ID_NOT_STABLE` when two collide (D-F02-8);
reading the bus address from the system's registry tree is not done. Compiled for both macOS targets; never
run.

**D-F02-63 — `fire probe --gpu-allocation <PERCENT>`** (the command's switch for D-F02-48).
The switch needs `--full` and takes the share of each card's budget to allocate, 1 to 100 — the person's
number: Fire states no default, because how much to prove is a threshold (D-F02-12). Before the probe starts
Fire says, on standard error, "This allocates up to <PERCENT> per cent of each graphics card's free memory for
about a second; a program using a card may fail meanwhile." On a terminal it then asks "Run it? [y/N]", and
anything but `y` or `yes` runs the probe without the test. Without a terminal it runs only with `--yes`, and
otherwise exits 2 with that sentence, before anything is read. Off by default, as D-F02-48 says; the
development machine never runs it: the tests reach the refusal and the question's answers through the command's
parser and a scripted answer, and the probe's own tests reach the allocator through the recording stand-in.

**D-F02-64 — The load sampler at `--full`.** The command hands `fire_engines::MachineLoad` to every probe it
makes (D-F02-35).

**D-F02-65 — The view's recordings are recorded again.** The sets that hold a machine profile (`beta-empty`,
`edge-empty`, `edge-synced`, `edge-planned`) are recorded again from a Fire that writes every member §7 and §8
added, the way each set's `NOTE.md` says it was recorded (the pair of `fire serve` and the development
forwarder, `pnpm record`), against the same release 53 they were recorded with, so that what the view's tests
read changes only where Fire changed; the notes are written again; the recorder also records what a server says
it serves beside the plan (`services`, `active`, a run's `bench` and `tuning`), which the page reads where it is
served and which a set recorded otherwise would lack; and
`recordings.test.ts` keeps no `ADDED_SINCE_RECORDING` list, so a member the contract gains later fails until the
sets are recorded again. They are recorded **without** D-F02-60's Windows reader, so the recorded profile
carries `processes` as `null` with a reason and names no program running on the recording machine. The view's tests that read a recorded value follow the new recordings.

**Acceptance.**

- **A-F02-50** The parsers of D-F02-60 read their fixtures: the counters' instance names (pid and LUID, a name
  that is not one, an engine type's suffix), an `fdinfo` of each of the three formats (resident, total, the
  older memory lines; two descriptors of one client counted once), the compute driver's folder. The merge puts
  each process on the adapter it matches, sums its memory, fills an NVIDIA process's missing memory from the
  counters, and makes an empty list met with an unreadable folder `null`.
- **A-F02-51** On the development machine the integrated adapter's `processes` is a list read from the
  counters (possibly empty), with no entry; `memory.pressure` is filled; `memory.stall` is absent with
  `not_applicable`.
- **A-F02-52** The pressure-stall parser reads a recorded file and refuses a malformed one (`parse_failed`); the
  Windows mapping gives each of the three levels from the two notifications.
- **A-F02-53** Metal: a recorded reading of two devices on an x86-64 Mac gives two adapters with kind, vendor,
  `removable` and working set; one device on Apple silicon merges as before (A-F02-28 unchanged).
- **A-F02-54** `fire probe --gpu-allocation 50` without `--full` is a usage error; without a terminal and
  without `--yes` it exits 2 before probing; a scripted "no" probes without the test; the switch is listed in
  `fire probe --help`.
- **A-F02-55** `recordings.test.ts` holds no list of members added since the recordings, and passes.

| Reader | Its runtime proof needs |
|---|---|
| The graphics counters with a discrete card, and an NVIDIA process's memory from them | a Windows machine with an NVIDIA, AMD or Intel discrete card |
| `fdinfo` and the compute driver's list | Linux with an AMD card (and with an Intel one) |
| Windows memory notifications under real pressure | any Windows machine filled to its limit — not the development machine |
| Pressure-stall figures | runs in the pipeline's Linux test job (a kernel with the file) |
| Every Metal device | an x86-64 Mac with a discrete or an external card; any Apple-silicon Mac for the one-device path |
| The allocation test | a machine with a discrete card, run on purpose by a person |

## 11. M6 — a card's free memory and its processes, now, for a start (F10 §11's `AR-F02-M6-1`)

**D-F02-70 — `os::free_gpu_memory()` answers for every vendor the probe reads free memory from.** Keyed by its
PCI identifier with a count of nought, a Windows adapter's budget would not carry the id `gpu::assemble` gives
an adapter whose bus address is known, so a card's entry and its profile's id could differ. So it lists the
platform's adapters the way the full probe does and keys each
through the one function `assemble` uses (`gpu::device_id`: the bus address, else the vendor's UUID, else the
PCI identifier with its count), so an entry is the profile's id or is not there:

| System | Read from | Vendors |
|---|---|---|
| Windows | the graphics interface's budget less its usage per adapter (D-F02-24), keyed with the bus address the display devices give (D-F02-53) | every vendor |
| Windows, Linux | NVIDIA's management library, which wins over the line above for its cards | NVIDIA |
| Linux | each card's `mem_info_vram_total` less `mem_info_vram_used` in the kernel's device folder | every driver that writes both (AMD's) |
| macOS | nothing: memory is the system's (unified), checked as main memory (F10, D-F10-76) | — |

The cross-vendor loader's reading (Vulkan) is not taken: it needs a child process and seconds (D-F02-57), which a
start does not wait for; such a card is unknown for the start, and the start goes on (D-F10-76). Each reading runs
on a helper thread under the probe's own deadline for a vendor library (`gpu::start_vendor_readers`' budget); one
past it is unknown. A card whose reader gives no figure has no entry.

**D-F02-71 — `os::gpu_process_ids()`: who each card lists now.** For F10's release (D-F10-93): per card, keyed as
above, the process ids D-F02-50 and D-F02-60 list — NVIDIA's management library's two lists, the graphics
performance counters on Windows, the kernel's per-client statistics on Linux — or `None` when the card's list
cannot be read now. The same readers as the full probe, called alone; nothing of the profile is written.

- **A-F02-60** Over recorded readings: a Windows adapter with a bus address is keyed by it and one without by its
  PCI identifier and count, as `assemble` keys them; NVIDIA's figure wins for its card; a Linux card with both
  `mem_info_vram_*` files gives total less used and one with either missing has no entry; a reader past its
  deadline gives no entry; a card whose process list cannot be read is `None`, never empty.

## 12. M7 — one reading per card, every tick (F18's `AR-F02-40`)

**D-F02-72 — `cards::Cards`: the readers of D-F02-70 kept open, for the sampler.** F18's sampler asks once every
ten seconds for each card's busy share, memory used and total, temperature and power (F18 D-F18-47 has the
table). The sources are the ones the probe already reads — NVIDIA's management library, the graphics
performance counters on Windows, the kernel's device folder on Linux, the I/O registry on macOS — each behind a
`CardSource` and opened once, so a tick opens no library; each card is keyed through `gpu::device_id`, as D-F02-70
keys it, so a reading's id is the profile's. A figure a source does not give is absent, never nought.

- **A-F02-61** (D-F02-72) F18's A-F18-21.

## 13. The knowledge base's requests (K11 to K14) — facts

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. These are the facts it asks of
the probe. D-F02-74 is group A1's, written to be built; the others are outlined, each made concrete in this
spec before its code, and each needs its name in the knowledge base's fact table first (F01 D-F01-56). As
everywhere in this spec: a fact the system did not give is `null` with a reason in
`unknown[]`, never a guess.

**D-F02-74 — Whether the container runtime can give a container the cards** (`R-K12-9`; group A1).
`os.container.gpu_vendors`: the vendors — the fact table's own words — for which a runtime of
`os.container.installed` has a registered way to hand a container that vendor's cards. Linux only; elsewhere
`null`, because Fire runs no container there (F10 D-F10-81). It is read from files, and no program is
started:

- a container-device specification in the two standard places for them, whose kind names a vendor's cards;
- a runtime of a vendor's toolkit registered in the runtime's own configuration file.

`[]` is "a runtime is there and no way was found"; `null` is "a place could not be read". The fact says
nothing about a card's driver, which the card's own facts say. A variant that runs an image on a card asks
`{ fact: os.container.gpu_vendors, has: <vendor> }`, so that it is refused while planning and not after a
download of many gigabytes. AMD and Intel cards reach a container as device nodes (`devices`, F04 D-F04-131)
and need no such registration; they are listed when a specification names them and are otherwise the matter
of D-F02-76.

- **A-F02-62** Over text fixtures of each file: a specification naming one vendor's cards, two vendors', and
  none; a configuration with and without the toolkit's runtime; a folder that cannot be read is `null` with
  its reason; on Windows and macOS the fact is `null`.
- **Not proven:** the files of a real install of a runtime with
  a vendor's toolkit, on a Linux machine with a card.

*In `fire-probe`'s `container_gpus`:* the specifications are the `.json`, `.yaml` and `.yml`
files of `/etc/cdi` and `/var/run/cdi`, each read for its `kind` — `nvidia.com/gpu`, `amd.com/gpu` and
`intel.com/gpu` name a vendor's cards, any other kind none; the toolkit's runtime is a runtime of Docker's
`/etc/docker/daemon.json` whose program is `nvidia-container-runtime` or `amd-container-runtime`, read only
when Docker is installed. The vendors are listed in that order, each once. No runtime installed is `[]`;
whether one is installed not known is `null` (`api_failed`); a folder or file that cannot be read is `null`
(`permission_denied`, or `api_failed`); a configuration that does not parse is `null` (`parse_failed`); off
Linux, `null` (`not_applicable`). Behind a `Files` seam, so the fixtures run on every system.

**D-F02-73 — The scan is the release's, and says whether what it found answers** (`R-K12-2`; outline, group
A2). The scan specifications of the verified release (`index/scan.json`) replace
the fallback list: a specification of kind `engine-install` gives the places an install is looked for per
system and the variables that move it; one of kind `model-store` gives a store and the layout it is read as.
An install found is asked its `liveness` request once — on the loopback address, at the port the
specification states or the one its variable names, never another host — and the profile says whether it
answered and with which version. Nothing found is written to, moved or started. What a predicate may read of
it is F03 D-F03-51.

**D-F02-75 — `bmi2`, and a library the release names** (`R-K11-5`; changed; outline, group D). `cpu.isa.bmi2`
joins the processor's flags, three-state like its neighbours. A shared library's presence is reported only
for a library a scan specification of kind `shared-library` names — its file name per system, looked for
where the system's loader looks and, where the specification states one, at one absolute path — as
`found.libraries`. Which libraries matter is knowledge; the probe holds no list.

**D-F02-76 — The ROCm version and whether the compute device can be opened** (`R-K12-17`; outline, group D).
`os.runtimes.rocm` — `status` and `version`, as the Vulkan loader's are stated (D-F02-56) — and
`os.compute_device_access`: whether this account may open the driver's compute device node for reading and
writing, asked of the system and never by opening it. Linux; `null` elsewhere.

**D-F02-77 — Installed memory, and what firmware holds back** (`R-K14-5`; outline, group D).
`memory.installed_bytes`: the sum of the installed modules as the firmware's tables state them;
`memory.firmware_reserved_bytes`: that less what the system reports, where both are known. Windows reads the
tables without elevation; on Linux they are readable only by an administrator on most systems, and the fact
is then `null` with that reason; macOS has no such tables to read. **Not provable without** a machine whose
firmware gives part of its memory to the graphics processor.

**D-F02-78 — Facts the driver articles ask for** (`R-K15-5`, `R-K15-6`, `R-K15-9`; outline, group D). Three
groups, each `null` with its reason where it cannot be read. (1) `gpus[].driver.vulkan_api` wherever
`backends.vulkan` is `ok`, on Windows and Linux: the probe already lists the device through the loader, and
the version is in the same answer. (2) Access on Linux: membership of `video` beside `render`, whether the
compute device node can be opened (with D-F02-76), and `os.kernel_version` as a version that compares,
beside the release string. (3) On Windows, the driver's packaging (`dch` or `standard`) and
its provider (the card's maker or the computer's), so that a rule can name a computer maker's driver. Each
needs its path in the knowledge base's fact table (the second schema batch).

*Made concrete in §14:* D-F02-76, D-F02-77 and D-F02-78, with what each reads per system, the code when it
cannot, the tests and what stays unproven.

## 14. The probe's known gaps

The knowledge base asks for four facts the outlines of §13 name (`R-K14-5`, `R-K15-5`, `R-K15-6`, `R-K15-9`,
with `R-K12-17`), and a review of the probe's gaps lists what it does not read. This section makes the outlines
concrete, adds the two gaps worth building, and says why the others wait. Every rule of §1, §7 and §10 holds: facts and never conclusions; read-only, no elevation,
nothing started; a fact not read is `null` with its reason in `unknown[]`; a table of devices is the knowledge
base's; every reading behind a seam, with its parser tested on every system.

```text
memory.installed_bytes              u64?    the modules the firmware's table lists     Windows, Linux (when readable), macOS
memory.firmware_reserved_bytes      u64?    installed less what the system reports     Windows, Linux (when readable)
os.user_in_video_group              bool?   as user_in_render_group, for `video`      Linux
os.compute_device_access            bool?   may this account open /dev/kfd read-write  Linux
os.runtimes.rocm                    SharedRuntime?  { status, version }                Linux
os.code_integrity.user_mode         off | audit | enforced                             Windows
os.code_integrity.smart_app_control off | evaluation | on                              Windows (11 22H2 and later)
gpus[].driver.packaging             dch | standard                                     Windows
gpus[].driver.provider              card_maker | computer_maker | microsoft | other    Windows
gpus[].driver.vulkan_api            unchanged: stated wherever backends.vulkan is ok (an invariant, tested)
gpus[].kind                         AMD on Linux: from the driver's metrics header, never from boot_vga
```

Each new field is left out of the document when it holds nothing and is listed in `unknown[]` (as
D-F02-56's and D-F02-61's are), so every profile written before reads back byte for byte. None of them enters
`profile_hash` (D-F02-11): they describe software and settings, not hardware, except `installed_bytes`, which is
the same hardware `total_bytes` already stands for.

### 14.1 Decisions

**D-F02-77 (concrete) — Installed memory, and what firmware holds back** (`R-K14-5`).

- `memory.installed_bytes`: the sum of the sizes of the memory devices the firmware's table lists as fitted
  (SMBIOS type 17: a size of zero is an empty slot and `0xFFFF` an unknown size, and neither is counted; the
  extended size is read when the short field says so; a size in kibibytes when its top bit says so). It is the
  table the probe already reads for the memory's kind and speed (D-F02-17), so it costs nothing more.
  `source: firmware`, `high`.
- `memory.firmware_reserved_bytes`: `installed_bytes − total_bytes`, where both are known
  (`source: derived`, `high`). It is whatever the system does not count — memory the firmware gave an integrated
  graphics processor before the system started, and ranges the firmware and the kernel keep — and the fact says
  how much, never why. **A table that states less than the system reports** (a virtual machine's firmware that
  lists its start-up memory only, a table with a module's size in the wrong unit) is not believed: both facts are
  `null` with `parse_failed` and a detail saying so. Zero is a fact.
- *Windows:* the raw table from `GetSystemFirmwareTable`, no elevation (D-F02-17); `total_bytes` is the
  system's own figure, as today.
- *Linux:* the same structures in `/sys/firmware/dmi/tables/DMI`, which most systems let the administrator read
  only. Permission refused: both facts `null` with `needs_admin`; no file (a board described by a device tree):
  `file_absent`. **When the file is readable** — Fire running as the administrator, or a container that maps it —
  the same parse also fills `memory.kind`, `configured_mts`, `rated_mts`, `bus_width_bits`, `modules` and
  `theoretical_bandwidth_gbps`, which are `needs_admin` on Linux today (the gap review's "memory type and speed
  on Linux", where it can be had without asking for a password). `total_bytes` is the kernel's `MemTotal`, which
  leaves out what the kernel reserved at start: the fact includes it.
- *macOS:* there is no such table. `installed_bytes` is the system's `hw.memsize` (`source: api`, `high`), the
  figure `total_bytes` is already read from; `firmware_reserved_bytes` is `null` with `not_applicable`: the
  system counts all of the memory, and what the graphics processor may hold is `gpu_wired_limit_bytes` and
  `recommended_working_set_bytes`.
- **A-F02-63** The parser, over byte fixtures of type-17 structures: two sockets of 16 GiB; one module above
  32 GiB in the extended field; a size in kibibytes; an empty slot and an unknown size not counted; a malformed
  table is `None` and never a panic. The derivation: installed above, equal to and below the system's figure (a
  difference, zero, and two `null`s with `parse_failed`). The Linux mapping of a refused, a missing and a read
  file to `needs_admin`, `file_absent` and the facts. On this machine (Windows), one real read:
  `installed_bytes` is a whole number of modules and at least `total_bytes`, and the recorded profile states it.
- **Not provable without:** a machine whose firmware gives part of its memory to the graphics processor (an APU
  with a frame-buffer setting) on Windows and on Linux; a Linux machine where the table is read as the
  administrator.

**D-F02-78 (concrete) — The facts the driver articles ask for** (`R-K15-5`, `R-K15-6`, `R-K15-9`).

*(1) `gpus[].driver.vulkan_api` wherever `backends.vulkan` is `ok`* (`R-K15-5`). It is already read: the step
that sets `backends.vulkan = ok` on a device (`vulkan::fill`, D-F02-39) writes the device's own Vulkan version
in the same breath, in-process and through the child of §9 alike. What it needs is proof, and profiles
written by hand that agree: a fixture profile in `fire-agent` or `fire-eval` must not state a Vulkan device
`ok` with no version, and the knowledge base's evaluation profiles are copied from such fixtures. The four in
`fire-agent` are Fire's; the five in `fire-eval` are the knowledge base's evaluation machines, which Fire
carries byte for byte (F09 §7), so they are corrected in the knowledge base's derivations and the copy follows.
Made concrete as an invariant: **no profile Fire writes or keeps states `backends.vulkan: ok` without `driver.vulkan_api`.** The
fixtures gain the version a driver of that card reports today; the derived hash does not move (the version is
not in it). The version is the device's (`apiVersion` of its properties), which is what a build's floor is
about; the loader's own version stays `os.runtimes.vulkan_loader.version`. Nothing else changes.

- **A-F02-64** Over a recorded Vulkan reading: every device `vulkan::merge` fills carries its version; a device
  the loader did not list carries none and its backend is not `ok`. Over every profile Fire keeps (the probe's,
  the agent's, the view's recordings, and the evaluation's machines, which the knowledge base corrected and
  Fire copies):
  `backends.vulkan == ok` implies a version.

*(2) Access on Linux* (`R-K15-6`, with D-F02-76).

- `os.user_in_video_group`: whether this account is in the `video` group, read as `user_in_render_group` is
  (the process's own groups in `/proc/self/status`, the group's ids in `/etc/group`). Both now come from one
  function tested on text fixtures, and both say the same three things: `true`, `false`, or `null` —
  `not_applicable` when `/etc/group` defines no such group (a group only a directory service defines is not seen,
  and is never reported as "not a member"), `file_absent` when a file cannot be read. `null` with
  `not_applicable` on Windows and macOS. `source: procfs`, `medium` (a group added since the person logged in is
  not in the process's groups until they log in again — which is what the engine would see too).
- `os.compute_device_access`: D-F02-76.
- *The kernel version that compares* — **taken in another shape: no new fact.** `os.kernel` holds the release
  string (`6.8.0-45-generic`), and `ver_gte` already compares it as a version (F03 D-F03-28: separators `.`,
  `-`, `_` and `+`, numbers as numbers, trailing zeros equal). The knowledge base's own condition on Strata's
  RX 9070 build is written that way. What was missing is a test: **A-F02-65** over release strings as
  distributions write them (Ubuntu's, Fedora's, Arch's, WSL's, `6.10.2`, a release candidate) against `6.8`, in
  `fire-kb`'s predicate tests. One edge is stated rather than fixed: a release candidate (`6.8.0-rc3`) compares
  as at least its release.

*(3) A Windows driver's packaging and provider* (`R-K15-9`). Both from the display class key the probe already
reads per adapter (`DriverVersion`, `DriverDate`); no elevation, nothing started.

- `gpus[].driver.packaging` — `dch` or `standard`. A DCH package runs its user-mode drivers from the system's
  driver store, so the class key's `UserModeDriverName` (a list of strings) names each by a full path inside
  `…\System32\DriverStore\FileRepository\`; a Standard package installs them into the system folder and names
  them by file name alone (this machine's Intel driver of 2018 does). Every entry in the store: `dch`; every
  entry a bare name: `standard`; a mixture: `null` with `parse_failed`; no value: `null` with `api_failed`.
  `source: registry`, `medium` — it is how the packaging shows, not a flag the system states.
- `gpus[].driver.provider` — who the package names as its provider (`ProviderName`): `card_maker` when it is
  the card's vendor (the vendor's own names, as the probe already maps vendor ids: NVIDIA; Advanced Micro
  Devices, AMD, ATI; Intel; Qualcomm), `microsoft` for the system's own, `computer_maker` when its first word is
  the first word of the firmware's system manufacturer (compared without regard to letter case or punctuation),
  `other` otherwise. The provider's text and the manufacturer's are compared and discarded, as D-F02-10 does
  with the system strings: **this amends D-F02-10** by one more question asked of the manufacturer string, and
  still nothing of it is kept. `source: registry`, `high` (`medium` for `computer_maker`). *Stated for the
  knowledge base:* a computer maker's customised package often names the card's maker as its provider, so
  `card_maker` says whose name the package carries, not that it is the maker's generic package; `computer_maker`
  and `other` are never the card maker's.
- Both are `null` with `not_applicable` on Linux and macOS.
- **A-F02-66** Over recorded registry values through the Windows readings' seam (a trait with a real and a
  recording implementation, `WindowsRegistry`): a DCH package, a Standard one, a mixture, none; providers naming
  each vendor, Microsoft, a computer maker that matches the firmware's manufacturer, and one that matches
  nothing. One real read, on a Windows machine with an Intel adapter: `standard` and `card_maker`.

**D-F02-76 (concrete) — The ROCm version and whether the compute device can be opened** (`R-K12-17`).
Linux only; `null` with `not_applicable` on Windows and macOS (on Windows an engine carries the HIP
runtime it needs, and the knowledge base keys that build on the driver).

- `os.runtimes.rocm` — a `SharedRuntime`, as the Vulkan loader's (D-F02-56). `present` when a file named
  `libamdhip64.so` followed by its version (`.6`, `.7`, …) is in `/opt/rocm/lib`, in `$ROCM_PATH/lib` when that
  variable names an absolute folder, or in the system's library folders (`/usr/lib64`, `/usr/lib`, and
  `/usr/lib/<the machine's multiarch triple>`); `missing` when none is; `null` with `permission_denied` when a
  folder could not be listed and none was found. `version`: the first line of the install's own
  `.info/version` (`6.2.4-120` is written `6.2.4`), from the folder the library was found under; `null` with
  `file_absent` where the library came from a distribution's package, which writes no such file. The library is
  never opened (the management library of D-F02-40 is what says a card is seen). `source: api`, `high`.
- `os.compute_device_access` — whether this account may open `/dev/kfd` for reading and writing, asked of the
  system with `access(2)`, which checks the permission and opens nothing. `null` with `not_applicable` when the
  machine has no AMD card; `file_absent` when it has one and no `/dev/kfd` (the kernel's compute driver is not
  there). `source: api`, `high`. Intel's compute runtime opens the render node, which `user_in_render_group`
  already speaks for.
- **A-F02-67** Over listings and files written as fixtures: a ROCm install under `/opt/rocm` with its version, a
  distribution's library with no version file, nothing, an unreadable folder; the version line with and without
  its build suffix. The mapping of `access`'s three answers (allowed, refused, no such file) and of "no AMD
  card". The groups of D-F02-78 (2) over text: a member of `render` and `video`, of neither, of one; an
  `/etc/group` that defines no `video`; a file that cannot be read. The readings' glue is compiled by the Linux cross-builds and runs in the pipeline's Linux test job,
  where it must say `missing` and `not_applicable` (no AMD card there).
- **Not provable without:** a Linux machine with an AMD card, with and without ROCm, as a member of `render`
  and `video` and not.

**D-F02-79 — Whether Windows will run a program nobody signed** (the gap review's "Smart App Control /
WDAC"). An engine Fire installs is often a program its project does not sign. A Windows machine whose
code-integrity policy covers programs (an organisation's application-control policy, Smart App Control turned
on, a system in S mode) refuses to start it — after the download, at the first start, with an error that does
not name the policy. The probe states the policy's state; what a variant does about it, and what a person is
told, are the knowledge base's (an article must say that Smart App Control, once turned off, is turned on again
only by reinstalling Windows).

- `os.code_integrity.user_mode` — `off`, `audit` or `enforced`, from the system's code-integrity options
  (`NtQuerySystemInformation` with `SystemCodeIntegrityInformation`, documented, no elevation): the
  user-mode option set with its audit option is `audit`, set alone is `enforced`, not set is `off`.
  `source: api`, `high`.
- `os.code_integrity.smart_app_control` — `off`, `evaluation` or `on`, from the value the system keeps the
  setting in (`HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy`, `VerifiedAndReputablePolicyState`: 0, 2, 1).
  No such value: `null` with `not_applicable` — a Windows that has no Smart App Control (Windows 10, and 11
  before 22H2; this machine). `source: registry`, `medium`. Smart App Control is itself such a policy, so `on`
  is expected beside `user_mode: enforced`; the probe reports both as read and never makes one from the other.
- The block is `null` with `not_applicable` on Linux and macOS. A call that fails: the member `null` with
  `api_failed`.
- **A-F02-68** The options word to the three states (every combination of the two bits, and the other bits
  ignored); the registry value to the three states and to `not_applicable`, and a value out of range to
  `parse_failed`; both through the recording seam. On this machine, one real read: `user_mode: off`,
  `smart_app_control` `null` with `not_applicable`.
- **Not provable without:** a Windows 11 machine with Smart App Control on and in evaluation, and one with an
  organisation's policy.

**D-F02-80 — Whether an AMD card on Linux is integrated, from its driver** (the gap review's "an AMD APU by
`gpu_metrics`"). Read from `boot_vga` alone, a card on Linux is `integrated` when that attribute is 1 — the
firmware's boot display — and nothing that reads later corrects a kind already set. On a desktop whose only
card is an AMD one, that card is the boot display, so a discrete card is reported integrated, and every rule
that reads `kind` reads it wrong. For an AMD card the kind comes from the header of the driver's metrics
file, `/sys/class/drm/card<n>/device/gpu_metrics` (readable by every account): its format revision is 1 for
the metrics of a discrete card and 2 or 3 for an APU's, as the driver's interface header defines them —
`discrete`, `integrated`, and any other revision leaves the kind as the other readers find it. `boot_vga` does
not decide an AMD card's kind. The file is read only when the card is awake (`power/runtime_status` is not
`suspended`), because reading it wakes a sleeping card (Q-F02-8); a sleeping card's kind is left to the Vulkan
reader. `source: sysfs`, `medium`: one data-centre APU reports discrete metrics. Intel keeps its reading
(`boot_vga`, then Level Zero's integrated flag, which overrides it).

- **A-F02-69** The header parser over byte fixtures of each revision, a file shorter than its header and an
  empty one; the kind decision over (vendor, `boot_vga`, runtime status, revision), on every system: an AMD
  boot display with discrete metrics is `discrete`; an APU is `integrated`; a sleeping card is left `unknown`.
- **Not provable without:** a Linux machine with an AMD card and one with an AMD APU.

**D-F02-84 — On Linux every core is counted, of the kind the kernel says, and only what this process may
use** (amends the Linux half of D-F02-18). The knowledge base's serve recipes bind `threads` to
`cpu.cores.performance`. Read only from `cpu_capacity`, which the kernel writes only where cores of two kinds
exist, that fact would be `null` on an ordinary x86 machine, in a container or not — against D-F02-18's own
rule ("where the operating system does not separate them, `cores.performance` is the physical core count") —
and `fire plan --device cpu` would refuse every slot. A reading that walks only as many processors as the
process's own count allows would also let a container allowed two processors see two of the host's
sixty-four.

- Every processor the topology lists (`/sys/devices/system/cpu/cpu<n>`) is read: its package, its core and
  its capacity. A core is a package and a core id.
- Only the processors this process may run on count: its affinity, `Cpus_allowed_list` of `/proc/self/status`.
- The kinds: from `cpu_capacity` where every processor has one (a core's capacity is its fastest thread's);
  else from a hybrid Intel processor's two processor-event devices (`/sys/devices/cpu_core/cpus`,
  `/sys/devices/cpu_atom/cpus`); else there is one kind, `performance` is the core count and `efficiency` is
  `0`, `source: derived`, `medium`.
- **A container with a processor quota reports the quota, not the host:** the control group's quota in whole
  processors, rounded up (`cpu.max` of the second layout, `150000 100000` is two; the first layout's
  `cpu.cfs_quota_us` over `cpu.cfs_period_us`; none for `max` or `-1`), caps `performance`, then `efficiency`
  with what is left, and `physical`, which counts only the cores of the processors the process may run on.
  `logical` is the system's own count for this process, which honours the quota and the affinity, and **no
  core count exceeds it**: `physical` and `performance + efficiency` are at most `logical`, always (never
  `logical: 12, physical: 36`).
- *The other systems, checked for the same gap:* Windows counts the highest efficiency class, which on a
  part of one kind is every core (the development machine: four of four). macOS takes the count from the
  performance levels, which an Intel Mac does not list: it falls back to one kind as well,
  `performance` the physical count, `source: derived`.
- **A-F02-72** Over text fixtures: a processor list as the kernel writes it; `Cpus_allowed_list`; `cpu.max`
  and the first layout's pair, with and without a limit; an ordinary eight-thread, four-core machine with no
  capacity (four performance cores, none of the other kind); an affinity of two cores; quotas of one and of
  sixty-four; a container of twelve allowed processors on a host of seventy-two without shared threads, and the
  invariant over several affinities and quotas; an ARM processor of four big and four little cores, with and without a quota of six; a hybrid
  Intel processor's two event lists; a Mac with two levels and one with none. *Proof on Linux:* the nightly's container prints `fire probe --json`
  with `cores.performance` stated, and `fire plan --device cpu` plans.

**D-F02-85 — A GB10 is an integrated device over the system's memory.** NVIDIA's GB10 (the DGX Spark and the
partner boxes, PCI `10de:2e12`) has one pool for its processor and its graphics processor, and the management
library answers "not supported" when it is asked for the device's memory. Every device that library lists is
written `discrete`, so the profile held a discrete card of unknown size and said nothing of a shared pool. No
`best_device` rule of the knowledge base claims such a device, and the machine was planned as one with no
graphics processor.

- For a device the list names, on Linux: `kind` is `integrated`, `shared_memory_bytes` is the system's
  `memory.total_bytes`, and `memory.unified` is `true`, each `source: derived`, `high`. The memory of its own is
  `null` with `not_applicable`, also where a driver gives a figure: that figure is the system's memory.
- **The device is named, one by one.** An NVIDIA device that gives no memory figure and is not on the list is
  reported as it was: no answer about memory can be a driver that failed. The list holds `10de:2e12` alone, the
  one identifier whose published captures were read. The share of a device a host hands to a guest is left as
  it is.
- A start reads its cards the same way (D-F02-70), so it sees the same device the plan did. Its memory is
  checked as main memory (F10 D-F10-76).
- **The order across the two repositories.** With these facts and no rule of its own, the device falls to the
  rule for a desktop with unified memory, whose budget is the total less 4 GiB whatever else holds memory: on
  such a machine a start that takes too much stops the whole system. And with a driver of the 580 branch, which
  serves CUDA 13.0, the build of `engine.llama-cpp` that runs there is the Vulkan one, for which the knowledge
  base has no speed figure on this memory: nothing is ranked, where the processor's plan was. So both are
  released first: the rule `gb10-shared` (the available memory less the larger of 8 GiB and 15 per cent,
  `KR-FPROBE-9`) and the Vulkan figures (`KR-FPROBE-10`).
- *What is planned there then:* the Vulkan build with CUDA 13.0, the CUDA build with a driver that serves 13.5.

- **A-F02-74** The device as the drivers describe it becomes the device of `linux-nvidia-gb10.json`, a profile
  written from published facts; a memory figure given for it is not taken as its own; a card with its own
  memory, an unnamed device without a figure, the same number under another vendor, a device with no
  identifier and a guest's device are unchanged; nothing is claimed without the system's total. Over a release
  with the requested rule and figures: the machine as it was reported is planned on the processor, and as it is
  reported now on its graphics processor, within the reserve, with both drivers. Without the rule its budget
  ignores what is in use, and without the figures nothing is ranked with the first driver. The rankings and the actions of every other
  profile are unchanged, with no golden file touched.
- **Not provable without:** a GB10. The project owns none, so no probe, plan or start has run on one.

**D-F02-81 — The gaps not taken now, and why.** Ranked with the ones above by what each is worth to a setup on
a person's machine, against what it costs:

| Rank | Gap | Verdict |
|---|---|---|
| 1 | A program nobody signed, on Windows | D-F02-79: the one block on Windows the probe cannot see today, and it costs a download |
| 2 | An AMD card's kind on Linux | D-F02-80: a fact that is wrong today, on every AMD desktop |
| 3 | Installed memory | D-F02-77: the knowledge base's pool rule for APUs waits on it |
| 4 | The Vulkan version wherever Vulkan is `ok` | D-F02-78 (1): read already; proof and fixtures |
| 5 | A Windows driver's packaging and provider | D-F02-78 (3) |
| 6 | Access to the compute device, the `video` group, ROCm's version | D-F02-78 (2), D-F02-76 |
| 7 | Memory type and speed on Linux | taken where the firmware's table is readable (D-F02-77); otherwise it needs a password, which the probe never asks for. On macOS **not now**: the system states neither, and the chip (`apple_generation`) decides both, which the knowledge base's table maps |
| — | GPU memory bandwidth | not the probe's: the knowledge base's card table states a card's rated bandwidth (F03 D-F03-49) |
| — | PCIe rank between cards | **not now**: Fire splits a model across cards by layers, where the order of the cards on the bus changes little; each card's link is in `pcie` and direct links in `links`. Waits for an engine the knowledge base installs that splits tensors across cards |
| — | Jetson | **not now**: no engine build in the knowledge base targets one and no such board exists to prove a reading on; it is reported today as an ARM64 Linux machine with what the NVIDIA library says |
| — | Apple's Neural Engine | **not now**: no engine the knowledge base installs uses it |
| — | Docker Desktop's virtual machine: its memory and its cards | **not now**: Fire runs no container on Windows or macOS (F10 D-F10-81), so nothing would read it |
| — | A port taken before serving | **not now, and not a probe fact**: an engine's port is Fire's own choice, tried again when taken (F10 D-F10-12, `PORT_UNAVAILABLE`), and Fire's own endpoint reports `ADDRESS_IN_USE` at its bind; a check made earlier says nothing about the bind |
| — | Engines and models already on disk, download speed | elsewhere: group A2's scan (D-F02-73) and the download measurement |

**D-F02-82 — The order across the two repositories, for these facts.** Every new member is a fact a predicate
may name, so the knowledge base's fact table (`schema/1/machine-profile.schema.json`) states it before Fire
writes it (F01 D-F01-56), in one schema-only pull request (`KR-FPROBE-1` … `6` below); then Fire copies the
schema files from that merged commit, carries the members and compares the new enumerations with the copy
(`kb::schema`'s contract points); then the knowledge base may write conditions on them. `vulkan_api` and
`kind` are in the table already, so their pull requests wait on nothing.

| Id | Member of `machine-profile.schema.json` | Shape | Answers |
|---|---|---|---|
| `KR-FPROBE-1` | `memory.installed_bytes`, `memory.firmware_reserved_bytes` | integers | R-K14-5 |
| `KR-FPROBE-2` | `os.user_in_video_group` | boolean | R-K15-6 |
| `KR-FPROBE-3` | `os.compute_device_access` | boolean | R-K15-6, R-K12-17 |
| `KR-FPROBE-4` | `os.runtimes.rocm` | `#/$defs/shared_runtime` | R-K12-17 |
| `KR-FPROBE-5` | `gpus[].driver.packaging`, `gpus[].driver.provider` | `dch`, `standard`; `card_maker`, `computer_maker`, `microsoft`, `other` | R-K15-9 |
| `KR-FPROBE-6` | `os.code_integrity`, closed: `user_mode`, `smart_app_control` | `off`, `audit`, `enforced`; `off`, `evaluation`, `on` | D-F02-79 |
| `KR-FPROBE-7` | `scan.schema.json`: `kind: shared-library`, its `library` list of `{ os, file }`, `paths` optional and `layout` refused for that kind (§14.3) | as D-F02-83 states | R-K16-2 (D-F02-83) |
| `KR-FPROBE-8` | the fact table and the predicate roots: `found.libraries`, `found.libraries_missing` | lists of scan ids | R-K16-2 (D-F02-83) |
| `KR-FPROBE-9` | none: a class rule, `gb10-shared` in `classes/rules.yaml`, before the rules that answer from a total | `memory.available_bytes` less the larger of 8 GiB and 15 per cent, for `10de:2e12` | D-F02-85 |
| `KR-FPROBE-10` | none: two rows of `results/priors.yaml`, `achieved_gbps` and `pp_reference_tps`, for `10de:2e12` on the `vulkan` backend in `unified` memory | figures of a published run of the reference file on that device | D-F02-85 |

### 14.2 Acceptance of the schema batch

- **A-F02-70** (D-F02-82) The contract test compares each new enumeration with the copied schema both
  ways; a profile stating every new member reads and writes back byte for byte; one written before them reads
  back unchanged.

### 14.3 A library the system must provide (the knowledge base's `R-K16-2`)

The knowledge base's K16 asks for the shape D-F02-75 left open: whisper.cpp's Linux build loads the system's
C++ and OpenMP runtimes (`libstdc++.so.6`, `libgomp.so.1`), which its archive does not carry, and on a machine
without them its install fails at its last step, after the download.

**D-F02-83 — A shared library is a scan specification of its own kind, and the fact is which of them were
found** (makes D-F02-75's library half concrete; `R-K16-2`, `R-K11-5`). Which libraries matter stays the
knowledge base's: the probe looks for a library only when a scan specification of the release names it.

- *The specification* (the knowledge base's `scan.schema.json`, `KR-FPROBE-7`): `kind: shared-library`, with
  `library`, required, a list of one to four `{ os, file }` — the name the system's loader is asked for, a
  file name and never a path (`libgomp.so.1`, `vcomp140.dll`; `^[A-Za-z0-9][A-Za-z0-9._+-]*$`, at most 64
  characters), one per system it applies to. `paths`, optional for this kind, lists further folders to look in,
  in the form `paths` already has. `tool` names the library for a person (`GNU OpenMP runtime`). `layout`,
  `formats`, `liveness` and `env_overrides` are refused on this kind. `id`, `sources`, `reviewed` as every
  specification.
- *Where the probe looks, and nothing else is read or opened:*
  - Linux: the folders the dynamic loader trusts — those `/etc/ld.so.conf` names, with its `include` lines
    followed one level (a text file, parsed by a function tested on fixtures), then `/lib/<triple>`,
    `/usr/lib/<triple>`, `/lib64`, `/usr/lib64`, `/lib` and `/usr/lib` — and the specification's `paths`. A file
    of exactly that name (a link counts) is the library being there. `LD_LIBRARY_PATH` is not read: Fire
    writes the environment an engine starts with (F10), so the system's folders are what the engine will see.
  - Windows: the system folder and the specification's `paths`, never the search path (D-F02-38's rule).
  - macOS: the specification's `paths` and Homebrew's two library folders. The system's own libraries live in
    the loader's shared cache with no file on disk, so a specification naming one for macOS answers unknown
    there; the knowledge base names none.
- *The fact.* The profile gains `found.libraries`: the ids of the release's `shared-library` specifications
  whose library is there (a list; `[]` is "none of them"), with `found.libraries_missing` beside it for the
  ones looked for and not there, so that "missing" is a fact and not a silence. Both are `null`, with their
  reason in `unknown[]`, when no specification of the kind applies to the system or the release's scan was not
  read (the probe's fallback list holds no library). A variant asks
  `{ fact: found.libraries, has: scan.libgomp }`; F03's D-F03-51 gives predicates the `found` root, and this
  is its first member to be built. Nothing about a library's version: the loader's name is what the build
  links against.
- *The order (K-43, F01 D-F01-56):* the knowledge base states the kind in `scan.schema.json` and
  `found.libraries` in its fact table and its predicate roots (`KR-FPROBE-7`, `KR-FPROBE-8`), with no
  specification of the kind yet; Fire reads the release's specifications of this kind and writes the fact; then
  the knowledge base writes `scan.libstdcxx` and `scan.libgomp` and the condition on whisper.cpp's Linux variant.
- **A-F02-71** Over text fixtures: an `/etc/ld.so.conf` with an `include` of a folder of `.conf` files and a
  comment; a folder listing holding the library as a file and as a link, and one without it; a specification
  for another system only (`null`, `not_applicable`); a folder that cannot be listed (`null`,
  `permission_denied`, never "missing"). A release whose scan index holds two `shared-library` specifications
  and an `engine-install` one: only the two are looked for. A predicate asking `has` on the found list.
- D-F02-83 is the first piece of D-F02-73's "the scan is the release's" (the rest is group A2's): after
  `KR-FPROBE-7` and `8` on the knowledge base, Fire reads the release's `shared-library` specifications, looks
  for each, writes `found.*`, and F03's adapter offers the root. **Not proven without:** a Linux machine with
  and without each library (the nightly's container without them is one).

## 15. What is already on the machine — the release's scan, and whether it answers (group A2)

Makes D-F02-73 concrete for its two kinds, `engine-install` and `model-store`; D-F02-83 makes it concrete for
`shared-library`, and the two read one list through one reader, D-F02-83's. Models found are adopted by F05 §13,
an engine found is registered by F10 §12.4.

**D-F02-73 (concrete) — The scan is the release's, and says whether what it found answers** (`R-K12-2`).

- *Which specifications.* `index/scan.json` of the verified release in use, each item the knowledge base's
  `scan.schema.json` form. There is one reader, D-F02-83's, which hands the release's scan specifications to
  the probe; the two kinds here are added to it, and no second reader is written. Without a verified release the probe keeps `builtin_fallback()` and says so
  (`scan_spec_source: fallback`).
- *The bridge list beside the release's* (amends "replace the fallback list" above). A synced
  machine finds no less than one that is not synced: a store or an install of the bridge list is dropped only
  where the release has an item for the same one, and the release's item is then read in its place. A release
  store is the same as a bridge store when both are read in the same layout and the release's item names one of
  the bridge store's paths, for some system, or one of its override variables; a release install is the same as
  a bridge install when one of its places ends in a name that is one of the bridge install's programs (a folder,
  a program file or an application bundle of that name). Every other bridge entry is scanned beside the
  release's, until the knowledge base names it (`KR-S5-1`).
- *Places.* A path is one of the item's `paths` for this system, `~` the home of the account the probe runs as
  and `{env:NAME}` that variable's value; a path whose variable is not set is skipped, with the reason in
  `unknown[]`. A variable of `env_overrides` that is set and names a folder replaces the item's paths for a
  store; for an engine it is read as the liveness address (below). An override may name a folder under its
  variable, `NAME/folder` (`HF_HOME/hub`): the variable then names the folder the store is in, as a model hub's
  home holds its cache, and the store is that folder under it (from the knowledge base's review of `KR-S5-1`).
  Nothing is searched outside these places.
- *Layouts.* The knowledge base's words are mapped onto the closed list the probe reads (D-F02-22): `plain-files`
  is `flat_files`, `publisher-tree` is `publisher_tree`, `content-addressed-manifests` is `content_addressed`,
  `hub-cache` is `hub_cache`. An item with a word the probe does not know is skipped with
  `SCAN_LAYOUT_UNKNOWN` in `unknown[]`, and the others are read.
- *An install found* is `engines[]` as D-F02-22 has it: `installed`, `path`, `managed_by: other` unless it is
  Fire's own, and its `version` when a file of the install states it. Nothing found is written to, moved or
  started.
- *Liveness: asked once, on the loopback address, by the caller.* `fire-probe` stays without a network client
  (Q-F02-9): the probe reports the install and the address its `liveness` names — port `liveness.port`, or the
  host and port a set override variable names **when that host is a loopback address** — and the caller that
  has a client asks it, once, with the item's `method` and `path`, a two-second limit and no redirect, and
  writes `running: true` (any answer with a status below 500), `false` (no connection, or a status of 500 or
  more), or `null` with `LIVENESS_NOT_ASKED` when the override names another host, which is never asked. `fire
  probe` and the setup run are the callers. The address asked is `endpoint`.
- *One probe or a list* (the knowledge base's `KR-S5-3`; spec F05). An item's
  `liveness` is one request or a list of one to four, for a server whose default port moved between builds
  (llama.cpp's server answers on 8080 up to b11518 and on 9931 from b11521 on). One request is a list of one.
  The probe reports the first one's address. The caller tries them in order, each once, at its port or at the
  address a set loopback override names (the same address for every request of the list), and the first that
  answers wins: `running: true`, and its address is written as `endpoint`, where an external instance is
  registered (F10 D-F10-130). None answering is `running: false` at the first one's address. A list of none,
  of more than four, or holding a request this build does not read leaves the item out with
  `SCAN_ITEM_UNREADABLE`, and the rest of the release is read. *No floor:* a Fire before this reads `liveness`
  as one request and leaves an item whose `liveness` does not read out, places and install with it, so it
  keeps the bridge entry for that tool and reads the rest; a release's scan index is open maps in every
  Fire, so none refuses the release.
- *Models of a store* are listed as D-F02-23 lists them; a store's entry that is a symbolic link is read through
  only when it leads to a file inside the same store, and reported as `link_leaves_store` otherwise (a model
  hub's snapshot links to its own blobs).

- **A-F02-73** Over a release with one `engine-install` and one `model-store` item and fixture folders: the
  places are expanded per system (`~`, `{env:…}`, an unset variable skipped with its reason); a set override
  folder replaces a store's paths; each layout word maps, an unknown one is skipped and the rest are read; an
  install whose override names another host is `running: null` with `LIVENESS_NOT_ASKED`; over a local fake
  server the caller's one request makes `running: true`, a closed port `false`; a snapshot link to the store's
  own blob is read, one leaving the store is reported and not read; a release that names the bridge list's
  store and install of one tool has them read in the bridge entries' place, and the bridge list's other entries
  are kept; a release that names none keeps every bridge entry; the same paths read in another layout are
  another store, kept. A `liveness` of one request reads as a list of one, a list of two to four in its order;
  a list of none, of five, or holding a request that does not read leaves the item out with
  `SCAN_ITEM_UNREADABLE`; of a closed port and an answering one, the second is asked and is `endpoint`, of two
  closed ports `running: false` at the first's address; a set loopback override is asked with each request;
  the copied `scan.schema.json` states one request or a list of one to four, each request the fields Fire
  reads (`KR-S5-3`).

| Id | Of the knowledge base | Answers |
|---|---|---|
| `KR-S5-1` | scan items for every store and install the bridge list still names: the model hub's cache (`hub-cache`, its home folder and its two override variables), the publisher-tree store of the desktop application the bridge names and its install, the plain-files cache of the engine Fire runs as `engine.llama-cpp` and its server program, and the install of the serving engine the bridge names last — each with its places per system, its override variables and, for an install, its `liveness` | each bridge entry the release names is dropped (D-F02-73) |
| `KR-S5-3` | a scan item's `liveness` is one probe or a list of one to four of the same shape (`$defs/liveness_probe`), tried in order, the first that answers winning | the probe and its caller read the list (D-F02-73) |
| `KR-S5-4` | schema 1's `machine-profile.schema.json` describes `storage` as `fire_kb::profile_facts` hands it to the rules — an object keyed by what a volume holds (`model_store`, `state_root`, …) — with its description and its `$comment` saying the same; before the change, every predicate of the knowledge base's data that names `storage[…]` is checked against Fire's evaluator on that form. A schema-only change | F05's test reads `storage` as the schema says, from the copied schema (A-F02-1) |
