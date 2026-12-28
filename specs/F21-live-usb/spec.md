# F21 · Ever Fire Live

## Scope and decisions

A person with an x86-64 UEFI PC can start Fire from removable media, use the local
setup model even when disconnected, review a plan and serve a model. A different
computer can prepare the stick. The creator (F23) and local model lifecycle (F22)
are distinct from the installed desktop and the operating system release.

| Decision | Contract |
|---|---|
| D-F21-1 | One base per version and architecture. The initial minimum is a nominal 16 GB USB drive with 512-byte logical sectors. Larger devices use the same release. Linux is the target even when created on Windows. The 5 GiB budget includes the boot partition, system, UI, KB, one quantized 4B model and two runtimes. |
| D-F21-2 | An amd64 Debian 13 userspace boots read-only from SquashFS with a RAM overlay. Use distribution drivers, firmware, Mesa Vulkan, an unprivileged graphical session and a single full-screen window. The local API stays on loopback. Do not mount other disks, resume a host hibernation image or activate host swap. |
| D-F21-3 | The signing inputs are the exact base image and the catalog of downloadable items. The creator validates their detached release signature and content hashes before use. KB and runtime artifacts retain Fire's independent signature, expiry, consent and digest checks. No cloud account is necessary. A local test key can only produce an explicitly identified development image. |
| D-F21-4 | Before planning, identify this boot's physical device and memory budget. Prefer eligible hardware Vulkan when a real constrained call works and release resources before timing the target workload. Reject software Vulkan. A device failure leaves the independent CPU path and KB-only planning available. No dependency on CUDA or ROCm for bootstrap. |
| D-F21-5 | Keep boot and optional content immutable. Keep writable downloads on the USB. Reprobe before applying a plan on a different PC. Do not transfer a setup approval, server token or active run between machines. No secrets go in a master image. |
| D-F21-6 | Optical media, 32-bit firmware, ARM, a LAN listener, building vendor kernel modules during boot and enrolling keys into firmware are outside the first release. Standard UEFI boot is the initial target. Secure Boot needs its own signed boot-chain verification before it can be advertised. |
| D-F21-7 | A release artifact is separate from tests. Building a test image, simulating a device and preparing an actual removable drive are separate operations. Never discover a target disk by choosing the first disk or by matching a label alone. |
| D-F21-8 | On the first interactive launch each boot, show a local welcome page before starting the server. An existing session or the explicit QEMU verification marker bypasses it. Keep completion in RAM. Show free USB cache space, file counts and network state without revealing filenames, addresses or credentials. |
| D-F21-9 | An explicit offline action asks NetworkManager to turn networking off and checks that it reports disabled. A failure keeps the choice open. A separate path leaves connections unchanged. The network picker can re-enable managed connections. None of these actions grants installation, download or sharing consent. |
| D-F21-10 | The native Fire Live menu opens fixed network, storage and recovery, update-source and power actions. Four additional argument-free local commands support the welcome page only. Reject them unless this is an active, verified Live session awaiting a choice. The loopback origin has no shell permissions. |

### The first-boot screen

The existing shell shows a generic waiting page before passing control to setup. The only
network action is in a menu, and the USB space and data lifetime are invisible. Keep the
shell’s system font, light and dark colours and strong focus rings. Use one storage meter
with readable numbers, a plain network status, two explicit ways into setup and a separate
connection picker. Explain recovery next to the status. Avoid fabricated connectivity,
automatic consent, a second setup wizard and any network request to test reachability.

## Physical format, version 1

All offsets use 512-byte sectors unless stated otherwise. The base is exactly 5,368,709,120
bytes. DOS partition entries 1 and 2 identify a FAT EFI system partition starting at 1 MiB
and the SquashFS system partition with the rest of the base. The creator may fill only
the two originally empty entries at bytes 478 through 509 of the MBR. Partition 3 (type
0xda) starts at 5 GiB. Partition 4 (type 0x83) starts at the next MiB after the pack and
uses the remaining whole sectors. Refuse a disk larger than the MBR can address.

The pack begins with ASCII `FIREPACK1`, LF, a compact UTF-8 JSON object and LF, padded
with zeros through 1 MiB. Its only member `blobs` is a list of objects with lowercase
`sha256`, `offset` in bytes relative to the pack, and positive `bytes`. Ranges are aligned
to 4096 bytes, disjoint, in bounds and unique. An empty pack occupies one MiB.
Every content file is checked by digest before Fire acts on it. Data initialization
requires a fresh 4096-byte creator marker `FIRE-DATA-INIT-1` plus LF and zeros,
the correct partition geometry, the same parent as the verified boot medium and a USB
transport. An existing data filesystem is reused only with the expected filesystem type
and label. Fail closed on ambiguous media, malformed partitions or unexpected data.

## Acceptance

- A-F21-0. The optional development-only VM chat fixture must start with a fresh
  private state, no NIC, no swap and a second unrelated writable disk. Only an
  explicit test flag may authorize local S1 setup of the bundled 4B model. Use
  one actual setup run with the local planner, an empty alternate artifact source
  and no external API. Verify journal provenance, active model, an authenticated
  one-word chat answer and key revocation in the same boot. A normal boot and
  the plan-only test grant no approval. Never allow this mode in a release build.
- A-F21-0a. The host may finish an existing development chat test unattended.
  Require the ordered guest evidence before capturing the screen or requesting
  ACPI shutdown. Require the original runner's post-exit digest and a fresh
  read of the witness disk. A timeout, early exit or incomplete transcript
  must not be reported as a successful test.
- A-F21-0b. Signed boot tests use a unified EFI kernel image containing the kernel,
  initrd, system length, digest and kernel command line. Require the correct trusted
  certificate in a fresh VM firmware store and reject an untrusted build. Never
  enroll test keys on a physical host. Distribution signing requires independent
  operator-provided trust anchors. Never distribute private keys.

- A-F21-1. From a clean checkout, build with an authenticated Debian archive, compiled
  Fire and Desktop, signed KB and three pinned blobs. Eject a missing or corrupted input
  before publishing any signed catalog. Reproducible instructions include a size check.
- A-F21-2. With two virtual disks and networking disabled, boot the USB through EFI.
  Confirm the read-only lower, private writable state, model availability, Fire API and
  rendered setup page. Compare an independent host disk sentinel before and after.
- A-F21-3. Verify first setup reads the bundled model and engine without fetching. Require
  an actual local decision. Demonstrate fallback separately. A healthy API alone proves neither.
- A-F21-4. On subsequent boots keep verified downloads. Reject tampered content and
  missing, swapped, overlapping or ambiguous media. Never reformat an existing filesystem.
- A-F21-5. On real machines test AMD, Intel, NVIDIA, hybrid graphics and no hardware Vulkan.
  Record negotiated backend, time to first valid decision and peak RAM/VRAM before making
  support claims. An emulator cannot establish physical GPU coverage.
- A-F21-6. A user can connect to a network, approve downloads, restart Fire and shut
  down using local controls. A guest without a physical keyboard still has a visible path.
- A-F21-7. Exercise disconnected, connected, unavailable and denied states, low space,
  interrupted transfers and unknown storage in fixtures. Verify the welcome is skipped
  for same-boot restarts and automated review proofs. Check the command allowlist and
  absence of path and command arguments from the page.

## Download estimates before approval

The plan counts the files it might need before the executor verifies the local
cache. The outline, review, confirmation and CLI must label this as an estimate.
Explain that a verified local copy saves the download. Never report these bytes as
a completed transfer. Keep the approved actions, consent limits and digest intact.
Only transfer progress may report bytes already received.

## Open release decisions

Q-F21-1. Until a distribution signing chain and matching release keys are approved, generate
local test artifacts only. Q-F21-2. Use a one-boot private session and a persistent verified
content cache by default. Saving credentials across boots requires a separate encrypted design.
Q-F21-3. Track the 5 GiB constraint in bytes after assembly. Do not silently drop GPU firmware
or the model to make a build fit.
