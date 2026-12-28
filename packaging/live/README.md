# Build and test Fire Live

The public [boot guide](../../docs/live-usb.md) covers the person using the stick.
[Spec F21](../../specs/F21-live-usb/spec.md) and its [implementation plan](../../specs/F21-live-usb/plan.md)
say what is built. The [release guide](release.md#before-publishing) lists the release gates.

**What has been tested.** Images boot in x86-64 UEFI virtual machines, offline, with and without Secure Boot, with
the CPU engine: planning, setup, tuning, an authenticated chat and shutdown. The Creator writes images on Linux and
Windows and a removable virtual drive on Linux, including interrupted writes. Physical USB drives, Wi-Fi, displays,
GPU inference on real cards and the Windows installer on a clean system are **not** tested yet.

All commands run on an isolated x86-64 Linux builder, from the Fire checkout unless stated.
The default is a **development build** with an expiring edge KB. See the
[signed image and VM guide](release.md) for production guards, Secure Boot, removable
write failures, the end-to-end chat test, Windows packaging and offline kit signatures.
The catalogue, KB, EFI and Windows publisher keys have distinct jobs.

## 1. Prepare the host

Use Debian or Ubuntu with KVM and an ordinary account allowed to use `/dev/kvm`.
Budget about 50 GB for a first build, more for multiple Rust targets or images.
The test VM requests four virtual CPUs and 9 GiB of RAM. Avoid concurrent inference on
a memory-constrained builder. Install the Rust toolchain from the repo, Node.js and the
repository-pinned pnpm. Debian image creation additionally uses the following host tools.

```sh
sudo apt-get install debootstrap debian-archive-keyring ca-certificates curl gpg \
  rsync gcc libc6-dev pkg-config libfuse3-dev util-linux squashfs-tools grub-efi-amd64-bin \
  dosfstools mtools python3 openssl zstd qemu-system-x86 ovmf \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf
export LIVE="$PWD/packaging/live" LAB="$HOME/fire-lab"
mkdir -p "$LAB"
```

Use a native Linux filesystem for the build directories. Build scripts require paths
without commas or colons for OverlayFS. The root-only steps use private mount namespaces.
They create regular files on the builder. Do not pass a device name to the builder.
Keep the source checkout and staging directories under trusted control.

## 2. Build binaries and the operating system

```sh
pnpm --filter ever-fire-web --filter ever-fire-desktop-ui install --frozen-lockfile
pnpm --filter ever-fire-web build
pnpm --filter ever-fire-web embed
pnpm --filter ever-fire-desktop-ui build
export FIRE_CHANNEL=edge
export CARGO_TARGET_DIR="$LAB/fire-target"
cargo build --locked --release -p fire-cli -p fire-helper --features fire-store/live-usb
export FIRE="$CARGO_TARGET_DIR/release/fire"
export CARGO_TARGET_DIR="$LAB/desktop-target"
(cd apps/desktop && cargo build --locked --release --bin ever-fire-desktop)
export DESKTOP="$CARGO_TARGET_DIR/release/ever-fire-desktop"
sudo bash "$LIVE/bootstrap.sh" "$LAB/deb"
sudo bash "$LIVE/provision.sh" "$LAB/deb"
sudo bash "$LIVE/stage.sh" "$LAB/deb" "$LAB/os"
```

Bootstrap checks the Debian 13 primary archive fingerprint and uses debootstrap signature
verification. Provision installs the [package list](packages) with no recommends and
records the exact versions in `deb/packages.tsv`. The mirrors track security updates.
Rebuilding later can produce different packages. Stage prepares a new root, resets machine
identity, adds the Fire login, boot module and service, and writes the kernel and initramfs.
Repeat stage in a fresh directory after changing boot scripts or distribution settings.

## 3. Prepare verified inputs and assemble

Follow [the catalogue instructions](catalog.md) to create a fresh signed test bundle from
the companion Fire KB using its local-development workflow. Use a public-key-only folder
for `kb-keys`. Do not copy the signer's home directory. The explicit download option
retrieves missing pins. Omit it to require an existing digest-named cache.

```sh
python3 "$LIVE/catalog.py" prepare --fire "$FIRE" --kb "$LAB/kb-out" \
  --keys "$LAB/kb-keys" --cache "$LAB/assets" --download --output "$LAB/prepared"
sudo bash "$LIVE/assemble.sh" "$LAB/os" "$LAB/prepared" "$(dirname "$FIRE")" \
  "$DESKTOP" "$LAB/build-1"
export IMAGE="$LAB/build-1/base.img"
```

The staging root has two names for each immutable blob, linked to one inode. The kernel
and initramfs live inside the standalone EFI program. The system hash and byte count
travel with that program. This verifies consistency, without providing a Secure Boot root
of trust. The boot partition is 256 MiB and the entire image must fit 5 GiB. Keep
`squash.log`, the printed size summary and package inventory with test records.

## 4. Sign locally, create a file and boot

Use a new private key for this test environment only. The next command refuses an
existing key. Distribute only the independently authenticated public key to the creator.

```sh
export KEY="$LAB/catalog.pem"
(umask 077; set -C; openssl genpkey -algorithm Ed25519 > "$KEY")
python3 "$LIVE/catalog.py" sign --fire "$FIRE" --prepared "$LAB/prepared" \
  --image "$IMAGE" --key "$KEY" --version dev-1 --url https://example.invalid/fire-live.img \
  --output "$LAB/catalog"
export FIRE_LIVE_PUBLIC_KEY="$(cat "$LAB/catalog/public.hex")"
export CARGO_TARGET_DIR="$LAB/creator-target"
cargo build --manifest-path apps/creator/Cargo.toml --release --locked --bin fire-usb
"$CARGO_TARGET_DIR/release/fire-usb" image --manifest "$LAB/catalog/live.json" \
  --cache "$LAB/assets" --output "$LAB/stick.img" --capacity 16000000000 --offline
python3 "$LIVE/vm.py" boot "$LAB/boot-1" "$LAB/stick.img" --verify
```

For the graphical app see [USB Creator](../../docs/usb-creator.md). To test preloading,
add `--extra` with an id in the signed catalogue. Use a new output file. Removing the
offline flag allows an absent optional file to download. The example base URL is
intentionally unreachable. The digest-named link in the catalogue directory provides
the exact same base locally.

From a second terminal wait for `Fire proof: PASS local plan` in `boot-1/serial.log`
and for the desktop to appear. Capture the framebuffer and request a graceful power-off.
Wait for the first process to check the second disk before booting the same image again.
A new VM folder creates a new firmware identity and sentinel. After the second plan
and desktop start, power off that VM and wait for its process to finish too.

```sh
python3 "$LIVE/vm.py" screen "$LAB/boot-1" "$LAB/desktop-1.png"
python3 "$LIVE/vm.py" poweroff "$LAB/boot-1"
python3 "$LIVE/vm.py" boot "$LAB/boot-2" "$LAB/stick.img" --verify
# From the second terminal once verification and login finish
python3 "$LIVE/vm.py" poweroff "$LAB/boot-2"
# After both boot processes have exited
python3 "$LIVE/vm.py" check-pair "$LAB/boot-1" "$LAB/boot-2"
```

## 5. Verify the boundaries

The optional `--verify` flag exposes a QEMU firmware marker. On this development
image it runs a plan before opening the window. It runs as the ordinary Fire user,
requires no NIC or swap, checks optional content through the overlay, rejects reused
private state, and fails if the local planner falls back. Look for
`Fire proof: PASS local plan` in the serial log. No plan is approved automatically.
With neither verification flag, Fire starts at the Live welcome screen. The separate
`--verify-chat` flag authorizes only the documented development VM fixture and
requires an authenticated answer, revocation and an unchanged witness disk.

- Run `(cd packaging/live && python3 -B -m unittest discover -v)` and
  `cargo test --locked -p fire-store --features live-usb`. Run the runtime and creator
  tests in their guides. Inspect console output for the exact cache initialization and
  reuse messages, and the number of optional files. Confirm the setup page renders.
- The VM has no network interface. Compare the unrelated drive's before and after hashes.
  Check a plan with the [local diagnostic](../../docs/live-brain.md) and check an actual
  inference through the [model endpoint](../../docs/model-endpoint.md). A healthy
  HTTP service alone is insufficient.
- Also create a base-only file with no optional entries. Boot without `--verify`.
  Expect `0 optional files`, the embedded KB and a local brain on the machine page.
  Press F10 and Down to open **Fire Live**, then Enter to open the network picker.
  In a VM without a NIC its list is empty. Press Esc to return. Choose **Restart Fire**
  twice, waiting for the setup screen after each restart. A lost session, an occupied
  port or a second server is a failure. Choose **Shut down** and confirm in the dialog.
  Check for a clean exit and compare the unrelated disk hash again.
- For a hardware test use backed-up, dedicated removable media only. Record the firmware,
  GPU PCI ID, kernel driver, Vulkan device and API, actual layer count, fallback cause,
  peak memory and latency. Repeat without networking and move the drive between PCs.
  Do not advertise physical GPU coverage based on QEMU.
