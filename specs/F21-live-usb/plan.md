# F21 implementation plan

## Delivery order

1. **Trust and interfaces.** Freeze F21 partition and manifest contracts with F22 and F23.
   Validate the signed KB on a work directory, extract its live profile and resolve artifact
   pins. Check cached and network downloads by length and digest. Keep separate development
   and distribution roots of trust. Test malformed metadata and a corrupt cached blob.
2. **Runtime, F22.** Reuse the local model client and real loopback transport. Add KB-driven
   Vulkan selection and CPU fallback, a per-request bound, readiness, shutdown, explicit
   fallback reporting and reuse of bundled content. Run the planner with an actual model,
   then corrupt a fixture and verify it is never run. Check desktop and CLI parity.
3. **Image.** Bootstrap Debian in a fresh directory on Linux. Use a private mount namespace.
   Configure a locked-down user, logind, networking, EFI, input, display, graphics and fonts.
   Compile the web view, CLI, helper and native window. Put the KB and models under
   `/usr/lib/ever-fire-live`. Build the read-only root and a boot image with no block writes.
4. **Media and persistence.** Validate the boot association and partition table before
   any persistent action. Provision the creator-marked data area once. Export optional
   artifacts by digest. Mount the cache above the read-only store. Keep private state in
   RAM. Test two boots, bad media, an interrupted setup and an unrelated sentinel disk.
5. **Creator, F23.** Sign the catalog with a detached Ed25519 signature. Reuse download
   checks in the UI and command-line creator. Test with a sparse file. Validate removable
   device identity at selection and immediately before write. Require explicit destructive
   confirmation. Read back the base, table and optional content. No automatic physical write.
6. **Kiosk.** Start the ordinary service and desktop under one user. Test no-tray operation,
   reconnect, network selection, startup diagnostics and shutdown. Test offline first use,
   additional downloads, user rejection, limited storage and repeated boots.
7. **Qualification.** Run Rust unit and integration suites, UI type checks, KB validation,
   shell syntax checks, offline EFI tests and a physical machine matrix. Compare latency and
   peak memory for CPU, Vulkan and partial GPU offload. Check software Vulkan rejection.
   Validate the published manifest independently, document tested hardware and signing
   posture and only then promote through the regular product channels.

## Responsibilities and invariants

The distribution scripts assemble files and configure Linux. They never choose an engine
based on the creator PC. Runtime decisions stay in Fire and the signed KB. Device preparation
is isolated in the creator. Build-only shell and Python coordinate existing distribution
tools, file layout, signing and QEMU. The running product remains Rust and SolidJS. A small
OS adapter may use the native FUSE API for read-only access to the portable data format.
It has no network operations or installation policy.

An image carries a frozen KB, build version and measured hashes. A current KB is required
for first use. If an update is needed, offer an authenticated replacement from a trusted
source. Rebuilds always target a new file, avoiding in-place changes to a known good artifact.
No GitHub release or installed-machine upgrade is implied by a successful local boot.
