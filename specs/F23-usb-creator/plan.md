# F23 delivery plan

## Boundaries

| Component | Responsibility | Must not do |
| --- | --- | --- |
| Release builder | Produce a 5 GiB base, a bounded catalog and detached Ed25519 signature | Ship a private key or install recipe in a catalog |
| `apps/creator/src/manifest.rs` | Authenticate exact catalog bytes, reject unknown fields, duplicates, malformed URLs and unbounded values | Use a runtime trust override |
| `layout.rs` | Validate geometry, choose canonical manifest order, calculate slot 3, slot 4 and space for data | Infer a target GPU from the host |
| `cache.rs` | Read adjacent payloads, verify cached files, stream resumable transfers and pin digests | Follow arbitrary cross-origin redirects or source entry names from URLs |
| `drive.rs` | Enumerate eligible USB devices and bind consent to the selected identity | Accept raw device paths or elevate |
| `media.rs` | Write, flush, read back and finalize the MBR | Publish the boot table before content verification |
| CLI and Tauri | Expose the same verified release and destination types | Delegate a filesystem command or shell to the webview |
| Live environment | Verify pack data against its own trusted content, initialize marked data, probe hardware and run approved recipes | Treat pack contents as commands or installation consent |

## Release and cache sequence

1. Bind the release public key at compile time. Build the GUI and CLI with the same trusted key.
   The GUI ships its entire local page. The untrusted manifest or download server cannot grant
   additional Tauri permissions.
2. Bound the raw catalog to 1 MiB and its detached signature to 256 bytes. Verify the signature
   before parsing. A verified release is immutable through selection and writing. Limit the
   version to 100 bytes, optional titles to 256, ASCII IDs to 128 and optional entries to 4096.
3. Include the base unconditionally. Treat the requested extras as a set and emit them in
   manifest order. Reject duplicates, unknown IDs, overflow, unaligned capacities, reserved
   space under 4 GiB, and metadata that does not fit the index. Check for an existing file
   destination before downloads and use exclusive creation again at write time.
4. Look first for `<release-directory>/<sha256>` and then `<cache>/<sha256>`. Hash each file
   and keep the verified file descriptor open. If offline mode is selected, stop here on any
   miss. Otherwise stream missing content to a locked `.partial` entry. Bound all responses
   by the signed length and verify the full digest, including the resumed prefix. A server may
   restart at byte zero. A different nonzero range is invalid. Publish only verified files.
5. The host may redirect to its own origin. The reviewed GitHub release and Hugging Face
   content hosts may redirect to their designated HTTPS content domains. The signed digest
   remains authoritative. Never expose download redirect tokens in progress errors.

## Target and transaction sequence

1. Linux filters removable USB drives from sysfs. Require disk sequence, no mounts, swap
   or holders, read-write media, compatible sector size and known device number. Bind the
   inventory token to the sysfs location, sequence, vendor, product, device and capacity.
   Recheck that the opened file is a block device with the expected device number, size and
   sector size. Use exclusive, synchronous, no-follow access.
2. Windows queries USB disks in a fixed, noninteractive PowerShell inventory script. Require
   the removable-media capability, stable serial and device ID, and no active volume mount
   paths, system, boot or clustered role. Restrict raw names to a numeric physical disk
   index from the inventory. Use write-through and exclusive sharing. Fail on access errors.
3. A generated erase phrase is bound to the short ID. The CLI requires both a typed match
   and a backup flag. The Creator window also asks for native confirmation with drive name,
   ID, size and release version. A fresh inventory must match after downloads and again after
   opening. No retry automatically reuses the erase decision.
4. Inspect the signed base for an MBR signature, two ordered partitions within its bounds
   and empty slots 3 and 4. Invalidate the output boot sector and clear the future marker.
   Clear any physical backup GPT signature at the end of the disk. Copy the remaining base,
   pack header and selected blobs. Partial sectors are zero-padded. Sparse file writes may
   skip all-zero blocks only on an exclusively created new file.
5. Flush before reading back. Hash the signed image using its original first sector and the
   device's remaining bytes. Compare the pack index and all blob digests. Only then write
   and verify the data initialization marker, followed by the patched, verified boot sector.
   A failed preflight leaves the destination unopened. A failure during writing requires
   complete recreation. Successful completion reports the final data capacity.

## Acceptance and rollout

- Automated checks require no USB devices. Cover signature handling, schema, cache, range
  recovery, geometry, MBR, corruption, input consent, stale identities, and UI navigation.
  Check the same signed file with a second implementation of the MBR and pack parser.
- Integration must use the actual release builder and boot its result in an isolated
  x86-64 UEFI VM. Exercise empty and populated packs, first boot and a persistent reboot,
  and preserve evidence that a non-target disk was left unchanged.
- An operator must separately validate a backed-up, disposable drive on physical Linux and
  Windows hosts. Check zero eligible devices, a mounted device, unplug before writing,
  unplug mid-write, reinsert under the same name, successful recreation and target boot.
  Record machine, USB bridge, logical sector size, capacity and pass/fail without serials.
- Release only the Creator built against the publisher's independently authenticated public
  key. Never publish output from the synthetic-key test as a trusted Creator. On a key
  rotation, publish an updated Creator alongside newly signed release metadata.
