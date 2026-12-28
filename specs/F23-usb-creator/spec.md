# F23 · Ever Fire USB Creator

**Status** Implementation contract for the first x86-64 UEFI image. This is a separate
Rust program and a bundled local SolidJS screen. It shares the same creation path for an
image file and a removable drive. A user can run it without installing or signing into Fire.

## Workflow and safety

1. Open a release manifest and its detached signature. Verify the exact UTF-8 bytes against
   the public Ed25519 key embedded by the build. Missing or invalid keys fail closed.
   Only a verified manifest can name images, optional engine builds or model weights.
2. Default to the embedded model and automatic hardware selection on the destination PC.
   Show optional content, download sizes, space required and remaining data capacity. Never
   choose a GPU package based on the creator PC. Unselected content can be obtained later.
3. Choose a new image file, or select a removable USB device from the current host inventory.
   There is no arbitrary raw target path. No physical target is selected by default. Display
   its name, size and short identity. Require a backup acknowledgement and an explicit
   typed erase phrase bound to that device. A file target uses exclusive creation, never
   truncation. No rounding down the device size or writing past its last full logical block.
4. Verify all local files or obtain missing content over HTTPS. Resume partial transfers,
   enforcing signed size and digest even on resumed content. A bad download never opens a
   target for writing. Re-enumerate the USB after downloads and again after exclusive open.
   Refuse hot swaps, active drives, system disks and unsupported geometry. Never unmount,
   elevate or change a host partition silently.
5. Write the signed base, optional payloads and one-time data marker. Flush, read back and
   check every byte range that carries content, including the partition table, pack metadata,
   every blob and marker. Report success only after those checks pass. An interrupted or
   failed write requires a fresh attempt. No automatic retry of an erase.
6. On first boot the Linux image verifies and uses the selected content as a cache. Payloads
   have no authority over the signed KB, chosen GPU or user consent on the target machine.

## Version 1 release data

A local manifest named `live.json` has an adjacent `live.json.sig` containing a 128-digit
hex Ed25519 signature. The public key has 64 hex digits. The signed document contains
`schema` equal to `ever-fire/live@1`, a release `version`, one `image` and an `extras`
array. Each payload has an HTTPS `url`, positive `bytes` and lowercase hex `sha256`.
Optional entries add a unique `id`, a display `title` and `kind` of `engine` or `model`.
The cache is keyed by digest. No signature key, device command or user script is read from
the manifest. File names never come from the network.

## On-disk contract

- The signed base is 5 GiB with MBR slots 1 and 2 populated. The only modified base bytes
  are 478 through 509, initially empty slots 3 and 4. All LBAs use 512-byte sectors.
- Slot 3, type 0xDA, starts at 5 GiB. Its first MiB contains `FIREPACK1`, LF, compact
  JSON containing a `blobs` array of `sha256`, `offset` and `bytes` entries, LF and zero
  padding. Payload offsets are relative to the partition, aligned to 4096 bytes. The entire
  partition is rounded up to 1 MiB, even for an empty pack.
- Slot 4, type 0x83, uses all remaining sectors. Its first 4096 bytes contain
  `FIRE-DATA-INIT-1`, LF and zeros. The boot environment owns initialization of this
  partition. Reserve at least 4 GiB for writable data. Limit media to 16 GB through
  less than 2 TiB. On physical media the writer also zeros and verifies the
  last sector to invalidate a stale backup GPT header. The rest of the data area is untouched.
  Creation destroys the existing partition map but does not securely erase old data.

## The screen

The creator follows the desktop shell: a restrained red mark, system typography, strong focus
rings and plain text controls, with no gradients, decorative badges or motion. Use the existing
brand, a single capacity meter tied to real data, equal-height rows, tabular sizes and a distinct
review step. The short identifier shown at selection must remain visible through confirmation.
Keyboard users can reach every control, and assistive technology announces progress and errors.
Keep the optional list in a bounded scrolling region. Search titles and IDs and filter by
model, engine or selected items. Show the total selected count independently of the visible
matches. Filtering never changes the selected payloads, space estimate or review.

The replacement-image path starts from a newly verified release and allows only a new
image file. Skip drive discovery and reject raw writes in that mode, including requests
from the bundled page. Display the release version, use the normal verified payload cache
and reselect optional content explicitly. Keep the old image, data and recovery media
untouched. Present this as fresh creation, with no transfer of personal state or approvals.

## Notices in Creator packages

The CLI and graphical application have their own Cargo lock files. A Creator package
must carry the Fire license and attribution, the production UI dependency notices,
the runtime dependencies of both Rust programs and the notices for the Windows loader
and installer. Generate the list from locked metadata for the supported x64 targets.
Missing manifests, missing dependency lists or missing license texts stop packaging.
Do not overwrite a staged notice file. An installer places the notices beside the
programs and removes its own copies on uninstall. Linux portable builds carry the
same set, so either folder can travel on its own. Review the actual toolchain,
firmware, operating system, models and engine archives separately before release.

## Verification

Run the creator tests without block devices. Exercise tampered signatures, corrupt cached
payloads, invalid sizes, repeated identifiers, aligned offsets, mock device swaps, erase
confirmation, interrupted transfer, readback corruption, and creation into a sparse disposable
file. Boot that file in the F21 isolated VM before a hardware trial. Test real removable media
only after a person confirms a backed-up device. Physical validation belongs in the platform
matrix and is never assumed from a file test.

## Windows disk inventory

Creator may start the installed Windows PowerShell for the fixed, read-only
disk inventory. Resolve its absolute path from the registered Windows directory.
Before calling a cmdlet, restrict module discovery to the installed PowerShell
modules directory. Load no user profiles or modules. Use no script or command
from the user, a removable volume or the catalogue.
The operating system tool is the only Creator exception to the process list
in F10. Drive selection, confirmation and the final identity check still apply.
