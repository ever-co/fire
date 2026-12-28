# F02 — plan

How [spec.md](spec.md) is built. One new crate, `fire-probe`, plus three new modules in `fire-types` and the
real `fire probe` in `fire-cli`.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (new modules) | — | the ones it already has: `serde`, `serde_json`, `schemars`, `thiserror` |
| `fire-probe` | `fire-types` | `serde`, `serde_json`, `thiserror`, `sha2` (the profile hash), `sysinfo` (processor, memory, volumes, control-group limits); per target: `raw-cpuid` (x86), `windows` (Windows), `libc` (Unix), `nvml-wrapper` (Windows and Linux); `tempfile` in tests only |
| `fire-cli` | adds `fire-probe` | — |

`fire-probe` does **not** depend on `fire-state`: it takes the paths it needs as arguments and hands the
document back. The CLI is what writes it through `fire-state`, so the probe stays a pure read (D-F02-1) and the
dependency arrow of architecture §3 (`fire-probe` → `fire-types` alone) holds.

Every crate above is permissive (MIT, or MIT or Apache-2.0) and none needs a vendor kit, a platform framework or
a C library at link time, so the six cross-builds keep working (D-F02-28, D-F17-4). `windows` carries its own
import libraries; `nvml-wrapper` loads the NVIDIA library at run time, so its initialisation simply fails on a
machine without one; `raw-cpuid` and `libc` are declarations only.

## `fire-types` modules

| Module | Contents |
|---|---|
| `facts` | `Source`, `Confidence`, `FactSource`, `Provenance` (a map from a block-relative field path to a `FactSource`), `UnknownFact`, `UnknownReason`, `Warning`, `WarningCode`, `DeviceId` |
| `profile` | `MachineProfile`, `ProbeDepth`, `OsFacts`, `WslFacts`, `ContainerFacts`, `CpuFacts`, `CpuCores`, `CpuIsa`, `CpuCache`, `MemoryFacts`, `GpuFacts`, `GpuPci`, `GpuDriver`, `GpuCompute`, `PcieLink`, `GpuBackends`, `IgnoredAdapter`, `Accelerator`, `StorageVolume`, `PowerFacts`, `NetworkFacts`, `Measurements`, `Measurement`, `DerivedSummary`, and the closed enumerations of D-F02-5 that belong to them |
| `inventory` | `ScanSpec`, `StoreScanSpec`, `EngineScanSpec`, `StoreLayout`, `ModelStore`, `ModelFile`, `ModelFormat`, `ModelStoreKind`, `EngineInventory`, `EngineManagedBy`, `ScanSpecSource` |

`schema::all()` gains `("machine-profile", schema_for!(MachineProfile))` and
`("scan-spec", schema_for!(ScanSpec))`; `lib.rs` gains three `pub mod` lines and their re-exports. No existing
file in `fire-types` changes otherwise.

### Document fields

`?` marks an optional field. Every block also has `sources` (D-F02-3).

- **`MachineProfile`**: `schema`, `schema_version`, `captured_at`, `probe_version`, `depth`, `machine_id?`,
  `profile_hash`, `os`, `cpu`, `memory`, `gpus[]`, `ignored_adapters[]`, `accelerators[]`, `storage[]`,
  `power`, `network`, `engines[]`, `model_stores[]`, `scan_spec_source`, `measurements?`, `unknown[]`,
  `warnings[]`, `summary?`.
  `machine_id` is optional because a probe can run before a state root exists.
- **`os`**: `family`, `version?`, `build?`, `arch`, `kernel?`, `distro?`, `distro_version?`, `is_vm?`,
  `hypervisor_present?`, `hypervisor_vendor?`, `wsl { inside, available?, guests[]? }`,
  `container { inside, runtime? }`, `secure_boot?`, `translated?`, `is_cloud?`, `cloud_provider?`,
  `user_in_render_group?`.
- **`cpu`**: `vendor`, `model?`, `sockets?`, `cores { performance?, efficiency?, physical?, logical, smt? }`,
  `isa { … }` (one `Option<bool>` per feature, so "unknown" is not "false", D-F02-19), `cache { l2_bytes?,
  l3_bytes? }`, `numa_nodes?`, `emulated?`.
- **`memory`**: `total_bytes`, `available_bytes?`, `kind?`, `configured_mts?`, `rated_mts?`,
  `bus_width_bits?`, `modules?`, `swap_total_bytes?`, `cgroup_limit_bytes?`, `unified?`, `gpu_wired_limit_bytes?`,
  `theoretical_bandwidth_gbps?`, `measured_bandwidth_gbps?`.
- **`gpus[]`**: `id`, `vendor`, `pci { vendor_id?, device_id?, address? }`, `name?`, `kind`,
  `vram_total_bytes?`, `vram_free_bytes?`, `shared_memory_bytes?`,
  `driver { version?, date?, max_cuda?, model? }`, `compute { cuda_cc?, amd_gfx?, metal_family? }`,
  `pcie { gen_current?, gen_max?, width_current?, width_max? }`, `power_limit_watts?`, `drives_display?`,
  `removable?`, `backends { cuda, rocm, vulkan, sycl, metal, directml }`, `uuid?`.
- **`storage[]`**: `id`, `mount`, `filesystem?`, `total_bytes?`, `free_bytes?`, `media`, `bus`, `holds[]`,
  `read_only?`, `removable?`, `seq_read_mbps?`, `rand_read_4k_iops?`, `rand_read_64k_mbps?`.
- **`power`**: `form_factor`, `ac_online?`, `battery_percent?`, `battery_present?`, `battery_saver?`, `plan?`,
  `thermal_state?`.
- **`network`**: `online?`, `metered?`, `proxy?`, `download_mbps?`.
- **`engines[]`**: `id`, `label?`, `installed`, `running?`, `version?`, `endpoint?`, `path?`, `managed_by`.
- **`model_stores[]`**: `kind`, `label?`, `path`, `exists`, `readable`, `layout`, `models[]`, `truncated`.
- **`model_stores[].models[]`**: `path`, `format`, `size_bytes`, `inspected`, `architecture?`, `name?`,
  `file_type?`, `bits_per_weight?`, `context_length?`, `block_count?`, `embedding_length?`, `head_count?`,
  `head_count_kv?`, `tensor_count?`, `split { index, of }?`, `tag?`, `sha256?`.
- **`measurements`**: `taken_at`, `on_ac?`, `battery_percent?`, `entries[] { kind, device_id?, value, unit,
  on_ac?, duration_ms, note? }`.
- **`summary`** (never written here): `hardware_class?`, `tags[]`, `best_device_id?`,
  `usable_model_memory_gib { … }`, `usable_backends[]`, `blocked_backends[] { backend, reason, fix? }`,
  `warnings[]`, `derived_with { kb_release, rules_version }`.

### The scan specification (the input type)

```text
ScanSpec {
  stores:  [ StoreScanSpec { kind, label?, paths[], env_overrides[], layout,
                             max_files = 2000, max_depth = 8 } ],
  engines: [ EngineScanSpec { id, label?, executables[], endpoints[] } ],
  source:  kb | fallback | caller,
}
```

`paths[]` entries are written in the `~`-relative form the document uses (`~/.ollama/models`), plus
operating-system-specific absolute forms where the knowledge base needs them. `env_overrides[]` names
environment variables that replace the path list when set. `StoreLayout` is
`flat_files | publisher_tree | content_addressed | hub_cache`. `ScanSpec::builtin_fallback()` is the bridge
until F03 exists (Q-F02-6) and lives in one file with a comment that says so.

## `fire-probe` modules

| Module | Contents |
|---|---|
| `lib.rs` | `Probe`, `ProbeOptions`, `ProbeError`, `probe()`; the crate's documentation; `#![deny(unsafe_code)]` from the workspace, allowed in the two modules below only |
| `collect` | `Collector`: the builder the readers write into (`fact`, `unknown`, `warn`), the order the readers run in, the per-reader time budget, the whole-probe budget |
| `ident` | device ids (D-F02-8), the canonical identity document and `profile_hash` (D-F02-11) |
| `cpu` | portable processor facts: `sysinfo` for the model and counts, `raw-cpuid` and the standard library's feature detection for the instruction sets and the hypervisor leaf |
| `memory` | portable memory facts; theoretical bandwidth derived from the firmware figures |
| `storage` | volumes from `sysinfo`, the mapping of the state root and the model store to their volumes, the roles |
| `power` | the portable part; the rest per operating system |
| `network` | online, metered and proxy from the environment and the operating system |
| `gpu` | assembling `gpus[]` from the per-operating-system adapter list and the vendor readers; `gpu::nvml` (NVIDIA, run-time loaded); the filter and `ignored_adapters[]` |
| `os::windows` | `ffi` (the only unsafe module), `registry`, `adapters` (graphics-interface enumeration and the memory budget), `smbios` (the firmware table, types 3 and 17), `cpu_topology` (the logical-processor relationship), `power`, `version` |
| `os::linux` | `sysfs`/`procfs` readers: operating system, processor topology, memory, graphics adapters, accelerators, power, virtualisation, subsystem guest, container |
| `os::macos` | `sysctl` readers through `os::unix::ffi`: version, processor, performance levels, memory, unified memory and the graphics wired limit, translation, virtualisation |
| `os::unix` | `ffi`: `sysctl`, `statvfs`, the cache-bypass flags |
| `os::other` | every fact `not_implemented_on_platform`, so the crate compiles and runs anywhere |
| `measure` | `bandwidth`, `disk` (sequential and random, with the cache bypass per operating system), `gpu_budget`; the temporary-file guard |
| `models` | the store scanners per `StoreLayout`, `gguf`, `safetensors`, the format guess by extension, the pickle refusal |
| `engines` | the executable search over `EngineScanSpec` |

### Details that matter

- **The collector.** A reader is a plain function that takes `&mut Collector` and a context. It records a value
  with its source and confidence in one call (`c.fact("memory.total_bytes", value, Source::Api,
  Confidence::High)` writes both the field and the provenance entry), or records `c.unknown(path, reason)`. So
  a field and its `sources` entry cannot drift apart, and A-F02-3 is a walk over what the collector produced.
- **Budgets.** Each reader runs on the calling thread with a deadline checked between items; the two readers
  that can block on a device (the NVIDIA library's initialisation, the graphics-adapter enumeration) run on a
  helper thread whose result is taken with a timeout, and the thread is left to finish by itself if it is late —
  the process never waits on a hung driver, and never kills a thread mid-call.
- **Unsafe.** Confined to `os::windows::ffi` and `os::unix::ffi`. Each function there is a thin, documented
  wrapper that returns safe Rust (`Option<String>`, `Vec<u8>`, `u64`), with a `// SAFETY:` line per call. A
  test walks the crate's sources and fails if `unsafe` appears in any other file (A-F02-10's sibling).
- **SMBIOS.** `GetSystemFirmwareTable` with the raw-table provider, then a hand-written walk over the
  structure headers: type 3 for the chassis, type 17 per memory device. Bounds are checked at every step; a
  malformed table is `parse_failed`, never a panic.
- **Graphics adapters on Windows.** The graphics interface enumerates adapters with their vendor and device
  identifiers, their dedicated and shared memory, and their per-process memory budget; the registry's class key
  adds the 64-bit memory size, the driver version and the driver date per adapter, matched by the device
  identifier. NVIDIA facts come from the management library and win over both.
- **Bandwidth.** Two kernels over `u64` buffers sized from the last-level cache (several times it, with a
  floor), a read-dominated sum and a copy, each repeated until a minimum time has passed, best of three; the
  loop result goes through `std::hint::black_box` so the loads are kept. Single-threaded first, then one thread
  per logical processor, and the higher figure is reported with a note saying which.
- **Disk.** Prefer an existing file of at least a few hundred megabytes on the model-store volume; otherwise
  write one temporary file of 512 MiB under `tmp/` and reopen it with the cache bypassed. Sequential: 1 MiB
  blocks, a fixed number of them. Random: 4 KiB and 64 KiB reads at sector-aligned random offsets. The
  temporary file is removed by a guard that runs on every exit path.
- **Golden files.** `tests/profiles/` holds `this-machine.json` (**recorded** on the development machine),
  `linux-nvidia-server.json`, `apple-silicon-laptop.json` and `cpu-only-8gb-laptop.json` (**written** by hand,
  Q-F02-16), each with a sidecar `*.note.md` saying which it is, when it was made and from what. `tests/
  golden.rs` compares a fresh probe of this machine against the recorded file field by field, skipping a fixed,
  named list of fields that legitimately move. `tests/schema_contract.rs` checks every profile in the folder
  against the generated schema's required-field and enumeration constraints and asserts A-F02-3 in both
  directions.

## `fire-cli` changes

`commands/probe.rs` replaces the stub: it builds `ProbeOptions` from the flags, calls `fire-probe`, and renders
either the document or the summary. `cli.rs` gains `--fast`, `--full`, `--out` and `--save` under `probe`. The
readable summary is five to nine lines and names only facts:

```text
machine:   windows 11 (build 26300), x86_64, laptop, on ac
processor: 13th Gen Intel(R) Core(TM) i7-1360P — 4 performance + 8 efficiency cores, 16 logical, avx2 avx_vnni
memory:    31.7 GiB total, 4.1 GiB available, lpddr5 6000 MT/s, 128-bit — 96.0 GB/s theoretical
graphics:  gpu:pci:0000:01:00.0 nvidia GeForce RTX 3050 4GB Laptop GPU — 4.0 GiB, 2.8 GiB free, driver 537.13 (cuda 12.2)
           gpu:pciid:8086:a7a0 intel Iris Xe Graphics — integrated, shared
storage:   C: ntfs — 58.5 GiB free of 453.7 GiB, ssd/nvme (system, state_root, model_store)
models:    3 stores scanned, 0 model files found
unknown:   11 facts could not be read (--json for the list)
warnings:  DISPLAY_ADAPTER_IGNORED, GPU_DRIVES_DISPLAY, HYPERVISOR_PRESENT, PCIE_LINK_BELOW_MAX
```

With `--full` a `measured:` line is added. Nothing in the summary is a judgement.

## Documentation

- `docs/machine-probe.md` — what the probe reads, what it never reads, the two depths, the measurements, and
  the promise that it needs no administrator rights and changes nothing. Added to `apps/docs/sidebars.ts` after
  `privacy`, and linked from `docs/privacy.md`'s "what is never collected" list.
- `docs/cli.md` — the `fire probe` section is rewritten for the real command, and the command table's row
  changes.

## Phases

1. **Types** — the three `fire-types` modules, the schemas, the drift test green.
2. **The crate and the portable readers** — `Collector`, `ident`, `cpu`, `memory`, `storage`, `power`,
   `network`, `os::other`, so the probe produces a valid document on any platform.
3. **Per-operating-system readers** — Windows, Linux, macOS.
4. **Graphics** — the Windows adapter list, Linux `sysfs`, the NVIDIA management library.
5. **Model files and stores** — the two header readers, the four layouts, the engine search.
6. **Measurements** — bandwidth, disk, graphics budget.
7. **Golden files and the command** — the recorded profile, the three written ones, the tests, `fire probe`,
   the documentation.
8. **Later (M4):** the vendors and edge cases listed at the end of spec.md §4, the command-line fallbacks, the
   graphics allocation test, the download measurement (it waits for F05's network client), engine liveness
   (F10), and replacing the written golden files with recorded ones as machines appear.

In M1 the phases ship as one branch.

## Testing

- Unit tests beside the code. Every fixture (model files, store trees, a firmware table, a `sysfs` tree) is
  built by the test in a temporary folder; nothing reads the developer's own home folder.
- The readers that parse text or bytes (`/proc` and `/sys` files, `sysctl` output, the firmware table, GGUF,
  safetensors) are split into "read the bytes" and "parse the bytes", and the parsers are tested on every
  platform with recorded bytes. That is how the Linux and macOS parsing is covered from a Windows machine; the
  reading half can only be covered where it runs.
- `tests/golden.rs` and `tests/schema_contract.rs` as above.
- The CLI's integration test runs `fire probe --json`, `--fast`, `--full`, `--out` and `--save` against a
  temporary state root.

## M4 — every hardware family

What spec §7 adds, and where it lives. The dependency arrow is unchanged (`fire-probe` → `fire-types` alone).

| Change | Where |
|---|---|
| `LibcFamily`, `GpuMemoryHeap`, `GpuLink`, `GpuLinkKind`; the new fields of `OsFacts`, `GpuFacts`, `GpuDriver`, `GpuCompute`; `MeasurementKind::GpuAllocation` | `fire-types::profile` |
| `libloading` as a direct dependency of `fire-probe` (all targets; ISC, already locked) | `crates/fire-probe/Cargo.toml`, workspace manifest |
| More features of the Windows bindings: the device-setup interface, the network-list interface and COM | workspace manifest |
| `gpu::ffi` — the third unsafe module: the Vulkan, Level Zero, ROCm SMI, Objective-C and Metal calls, each structure with a layout test | `crates/fire-probe/src/gpu/ffi.rs` (+ `ffi/vulkan.rs`, `ffi/level_zero.rs`, `ffi/rocm_smi.rs`, `ffi/metal.rs` if it grows) |
| Plain readings each library produces (`VulkanDevice`, `ZeDevice`, `SmiDevice`, `MetalDevice`) and the merge of each into `Adapter`, tested with recorded readings | `gpu::vulkan`, `gpu::level_zero`, `gpu::amd`, `gpu::apple` |
| Running every vendor reader at once under the device budget | `gpu::read_vendors` |
| The topology, `ioreg`, `nvidia-smi`, `rocminfo` and libc parsers | `gpu::amd` (topology, `rocminfo`), `os::macos_facts` (`ioreg`), `gpu::nvml` (`nvidia-smi`), `os::linux_facts` (libc) |
| Running a tool from its fixed place with a budget, killed when late | `tool.rs` |
| Windows: sockets, NUMA, power plan, network list, WSL guests, accelerators, adapter bus addresses, display outputs | `os::windows`, `os::windows::ffi` |
| Windows on ARM: the registry brand string, the instruction-set gaps | `cpu`, `os::windows` |
| `sysctlbyname` for the macOS keys | `os::unix` (the existing unsafe module), `os::macos` |
| `GpuAllocator`, `GpuAllocation`, the Vulkan allocator, the measurement | `measure::gpu_allocation`, `gpu::ffi` |

### Order

1. **Types and the Vulkan reader** — the new fields and enumerations, the schemas, the local API's description,
   the view's generated types, `gpu::ffi` with the Vulkan calls, the merge, the golden profiles.
2. **AMD and Intel** — topology, ROCm SMI, Level Zero, the NPU.
3. **The C library and Apple** — libc, Metal, `ioreg`, `sysctlbyname`.
4. **Windows facts, several processors, fallbacks, Windows on ARM**.
5. **The allocation test**.

`this-machine.json` is recorded again only when the development machine's own document changes.

### Testing what cannot run here

The development machine has no Vulkan loader, no Level Zero, no ROCm, no NVIDIA library and is not a Mac.
So every library reader is split in three: the calls (`gpu::ffi`, compiled for all six targets, layouts
unit-tested), a plain reading the calls produce, and the merge of that reading into the document, which is
tested on every platform with recorded readings. The absent-library path is the one the development machine
runs, and it is tested for real. `cargo clippy -p fire-probe --target <t>` is run on it for the Linux, macOS and Windows-on-ARM
targets before every push; the pipeline's six builds link them, and its Linux test job runs the Linux readers in
a container with no graphics device.

## M4 — the remaining readings (spec §10)

| Change | Where |
|---|---|
| `MemoryStall` and `memory.stall`, absent when empty | `fire-types::profile`; the schemas, the local API's description, the view's generated types |
| The graphics counters (`Win32_System_Performance`), the memory notifications (`Win32_System_Memory`) | workspace manifest; `os::windows::ffi` |
| The counters' instance names, `fdinfo`, the compute driver's folder, the pressure-stall file: parsers and the merge | `gpu::usage` (new), tested everywhere |
| `MTLCopyAllDevices`, the array, the three extra messages | `gpu::ffi::metal`, `gpu::apple`, `os::macos` |
| `--gpu-allocation`, `--yes`, the sentence and the question | `fire-cli` (`cli.rs`, `commands/probe.rs`) |
| The recordings and their notes; no `ADDED_SINCE_RECORDING` list | `apps/web/fixtures`, `apps/web/src/shared/api/recordings.test.ts` |

Order: the recordings, recorded without the Windows counters (D-F02-65); then the probe's readings and the
switch. `cargo clippy -p fire-probe --target <t>` is run for the Linux and both macOS targets before each push,
over the tree with spec §9's Vulkan child process.

## The known gaps (spec §14)

| Change | Where |
|---|---|
| `installed_bytes`, `firmware_reserved_bytes`; `user_in_video_group`, `compute_device_access`; `runtimes.rocm`; `CodeIntegrity` and its two enumerations; `DriverPackaging`, `DriverProvider` — each absent when empty | `fire-types::profile`; the copied knowledge-base schema and `kb::schema`'s contract points; the generated schemas, the local API's description, the view's generated types |
| The sum of type-17 sizes; the system manufacturer's first word, kept in memory only for the provider's comparison | `os::smbios` |
| The derivation of the reserved memory; the Linux table's read and its codes | `os::mod` (shared), `os::linux` |
| `WindowsRegistry`, the seam for the new registry reads, with a recording implementation; the packaging, provider, Smart App Control and code-integrity options as pure functions | `os::windows_facts` (every system), `os::windows` and `os::windows::ffi` (`NtQuerySystemInformation`: the `Wdk_System_SystemInformation` and `Win32_System_WindowsProgramming` features of the `windows` crate) |
| One group function for `render` and `video`; the ROCm listing and version file; `access` on `/dev/kfd`; the metrics header and the kind decision | `os::linux_facts` (every system), `os::linux` |
| The Vulkan invariant over the merge and over every profile in the tree; the fixtures it holds | `gpu::vulkan` tests, `fire-probe/tests/discipline.rs`; `fire-agent/tests/profiles`, `fire-eval/fixtures/eval/profiles` |
| The kernel's release strings against `ver_gte` | `fire-kb::predicate` tests |
| The named devices with no memory of their own (D-F02-85): one function over the adapters, called by the profile's reading and a start's | `gpu::one_pool` (every system), `os::linux`, `os::mod`; `fire-probe/tests/profiles/linux-nvidia-gb10.json`, `fire-agent/tests/one_pool.rs` |
| What the probe reads | `docs/machine-probe.md` |

In this order: on the knowledge base, the schema batch `KR-FPROBE-1` … `6`
(schema only, D-F02-82); the types with the Windows readings (D-F02-77, D-F02-78 (1) and (3), D-F02-79) and the
docs; the Linux readings (D-F02-76, D-F02-77's Linux half, D-F02-78 (2), D-F02-80), merged only when the pipeline's
cross-builds are green, because a Windows development machine compiles none of that glue.

