---
title: "Create a Fire Live USB drive"
description: "Build a bootable Fire Live drive or a new disk image, pre-load selected models and engines, and verify the result."
---

Ever Fire USB Creator prepares a single Fire Live image for a 64-bit x86 UEFI PC. Start with
the included local model, then choose which extra models and engines to bring along. The PC
that boots Fire runs the hardware checks. You can prepare a drive on a different computer.

:::note[Development status]

This workflow requires a signed Fire Live release and a matching build of the Creator.
The file writer has a reproducible offline test. Physical USB writes require separate
validation on each supported operating system. Back up the entire drive before a hardware
trial. Use a disposable image file to try the workflow without erasing a drive.

:::

## What to prepare

- Use a drive with at least **16,000,000,000 bytes** of actual capacity. A stick sold as
  16 GB can report less. In that case, use a larger one. The current disk layout requires
  512-byte logical sectors and a capacity below 2 TiB.
- Keep the signed release file `live.json` and its matching signature `live.json.sig` in the
  same folder. Install the Creator from a trusted source. A Creator built without a trusted
  public key refuses every release.
- The base download is 5 GiB. Allow additional space on the computer for your selected
  downloads and, if you save a file, for the destination image. The final image reserves
  at least 4 GiB for writable data after the base and optional downloads.
- Unmount volumes on the selected stick before opening it for writing. The Creator never
  unmounts anything on your behalf. Quit other tools that have the drive open. Keep the
  source files and download cache on a different disk.

## Use the desktop app

1. Open **Ever Fire USB Creator** and choose **Open release file…**. Select `live.json`.
   Fire verifies its signature before showing the release or its optional downloads.
2. Select a USB drive by name, capacity and short ID. No drive starts selected. Alternatively,
   choose **Save as image file…**, select a **new** `.img` file and choose its capacity.
   A saved file contains a full disk image, including a partition table.
3. Search optional downloads by name or ID, or filter by **Models**, **Engines** or
   **Selected**. The count includes choices hidden by the current filter. Clearing the
   search keeps your selections. Leaving all downloads unchecked keeps the embedded model and
   the hardware selection process available. The space meter shows how much room remains
   for persistent data. Choose **Use local files only** to prohibit network requests.
4. Choose **Review**. Check the destination, version, downloads and remaining space.
   For a USB drive, confirm that you have backed it up, type the exact displayed erase
   phrase and confirm the drive again in the system dialog. **Every existing partition
   and file on that drive will be lost.** This operation is not a secure data wipe.
5. Wait for the readback check to finish. Once it passes, eject the drive and select it
   from the target PC's UEFI boot menu. Fire initializes its data partition on first boot.

A file is useful for UEFI virtual machines and verification. Copying an `.img` file onto a
formatted USB drive as a document does not make the drive bootable. Use the Creator's USB
option to write the disk layout directly.

## Prepare a replacement image

Use **Create a replacement image…** when you have a newer signed release or need to
replace a damaged image. Choose its `live.json` alongside the matching signature. Check
the displayed version against the version you intended to install. The Creator checks
authenticity and integrity. Opening a local release alone does not establish that it is newer.

Choose a **new** `.img` file, select its capacity and reselect any optional models and
engines. This path skips physical drive discovery and refuses raw disk writes. Existing
payloads can be reused after verification. Personal settings and approvals are never
copied from an old image. Test the new file in a UEFI VM or on a separate drive before
retiring the old one. To prepare a real USB afterwards, use **Open release file…** and
the normal backup and erase confirmations.

## Prepare a completely offline run

Put the signed files in one directory. For each required payload, name its file with the
exact 64-character lowercase SHA-256 digest from the manifest, without an extension.
Include the base and every selected model and engine. You can use **Use local files only**
even when none of the files has been downloaded by this machine before.

The Creator checks beside the manifest first, then in its cache. The desktop review screen
shows the cache location. The CLI uses the directory you supply with `--cache`. All files
must match their signed lengths and hashes. The Creator never authorizes an installation
from a file name or the USB content index alone.

When downloads are enabled, missing files stream over HTTPS into `<digest>.partial` in
the cache. Run the same selection again to resume an interrupted transfer. If a file
fails checksum verification, move that entry aside and obtain a fresh copy. The Creator
will never open a destination for writing while a required download is missing or invalid.

## Use the command line

Inspect the verified release and copy any desired IDs from its `extras` array.

```sh
fire-usb inspect --manifest ./live.json
```

Create a new 16 GB disk image using the files beside the manifest or in a prepared cache.

```sh
fire-usb image --manifest ./live.json --cache ./cache --offline \
  --capacity 16000000000 --output ./fire-live.img
```

To add content, repeat `--extra ID` for each selected item. Omit `--offline` to allow
missing files to download. The image writer uses exclusive creation, so a failed run
cannot be retried against the same file name.

To list eligible physical drives, run `fire-usb drives`. This is a read-only inventory.
A physical write requires the `write` subcommand, the same manifest and cache options,
the full `--id` and quoted `--confirm` phrase from that inventory, and an explicit
`--backup-verified` flag. Never copy a drive ID from a previous session. Disconnect other
removable drives if identities are hard to distinguish.

### When a drive is missing or a write fails

- **Linux** requires a writable removable USB disk and a kernel-provided disk sequence.
  Mounted volumes, swap and devices used by another storage layer are excluded. The process
  also needs permission to open the particular block device exclusively. Avoid running a
  graphical application as root.
- **Windows** requires a writable USB disk with a stable identity, no assigned drive letters
  or mounted folders, and permission to open the physical disk. The Creator excludes system
  and boot disks. It never prompts for elevation. Operating system protection can refuse a
  direct write even when a disk appears in the list.
- **Other hosts** can use a file destination. No raw-drive adapter is enabled.
- If a drive is removed or reused during preparation, refresh the inventory and start
  again. A failed or interrupted write can leave a drive unbootable. Do not boot from an
  incomplete drive. Select it again and complete a fresh write.

## Build and verify the Creator

Use the repository's Rust toolchain, Node.js, pnpm and desktop build prerequisites from
[Building from source](/building). Both Creator packages have independent Cargo lockfiles.
Run the following commands at the repository root.

The trust anchor is the release publisher's **raw 32-byte Ed25519 public key**, expressed
as 64 hexadecimal digits. Verify it through a trusted channel independent of the download
folder. A test key is suitable only for testing your own images. No signing secret is
required by either Creator package.

```sh
export FIRE_LIVE_PUBLIC_KEY="$(cat /trusted/ever-fire-live-public.hex)"
pnpm --filter ever-fire-usb-creator-ui install --frozen-lockfile
pnpm --filter ever-fire-usb-creator-ui build
cargo build --manifest-path apps/creator/Cargo.toml --release --locked --bin fire-usb
cargo build --manifest-path apps/creator/gui/Cargo.toml --release --locked
```

The executable names are `fire-usb` and `ever-fire-usb-creator`, with `.exe` on Windows.
Keep `LICENSE.txt`, `NOTICE.txt` and `THIRD-PARTY-NOTICES.txt` alongside them when
copying a portable package. The Windows installer puts these files in the program folder.
For a build from source, run `cargo xtask notices --creator NEW_FOLDER` from the repository
root to prepare a new staging folder before adding the executables.
Use the release build directory of each package or the configured Cargo target directory.
Both programs use the key compiled into them. Changing the environment of a running
Creator cannot change its trust anchor. Rebuild both programs when rotating the release key.

Run the unit and UI checks without a physical drive.

```sh
cargo test --locked --manifest-path apps/creator/Cargo.toml
pnpm --filter ever-fire-usb-creator-ui typecheck
pnpm --filter ever-fire-usb-creator-ui test
```

The end-to-end file check uses Linux, Python 3.11 or newer, the Python `cryptography`
package, and a filesystem that supports large sparse files. It generates an ephemeral
signing key, builds a dedicated test CLI, creates a synthetic 5 GiB base and a 16 GB image,
checks both optional payloads, and exercises invalid signed documents and signature
tampering. It leaves the fixture in the selected directory for inspection. Keep this
test build separate from any release artifacts.

```sh
work="$(mktemp -d)"
CARGO_TARGET_DIR="$work/target" python3 apps/creator/tests/offline.py "$work"
```
