# Release checks and VM tests

Use [the build guide](README.md) to create the Debian stage, Fire binaries, Creator and
verified inputs on a private builder. Use the same Fire CLI for KB verification and the
image. Keep test keys and output directories outside the source and operating system trees.

## Boot trust

The signed path uses a [unified kernel image](https://www.freedesktop.org/software/systemd/man/latest/ukify.html).
Its EFI stub carries the kernel, initrd and command line. The command line binds the expected
USB partition, read-only system digest and length. With Secure Boot active the
[systemd stub](https://www.freedesktop.org/software/systemd/man/latest/systemd-stub.html)
uses these embedded parameters. The initramfs rechecks the system before mounting it.
Supply a current distribution EFI stub, ukify, sbsign, sbverify, mtools, binutils and
squashfs-tools. The test runner also uses
[virt-fw-vars](https://manpages.ubuntu.com/manpages/noble/en/man1/virt-fw-vars.1.html).

For a private test, retain the development profile. Create short-lived credentials in
a **new** folder, independent of the catalogue and KB keys. Use the same public certificate
for the image audit and positive VM, and a different one for the negative VM.

```sh
umask 077
mkdir "$LAB/firmware-test"
for role in trusted wrong; do
  openssl req -new -x509 -newkey rsa:3072 -nodes -days 14 -sha256 \
    -subj "/CN=Fire test $role/" -keyout "$LAB/firmware-test/$role.key" \
    -out "$LAB/firmware-test/$role.crt"
done
export CERT="$LAB/firmware-test/trusted.crt"
sudo env FIRE_EFI_KEY="$LAB/firmware-test/trusted.key" FIRE_EFI_CERT="$CERT" \
  FIRE_EFI_STUB="$STUB" bash "$LIVE/assemble.sh" "$LAB/os" "$LAB/prepared" \
  "$(dirname "$FIRE")" "$DESKTOP" "$LAB/signed"
python3 "$LIVE/catalog.py" sign --prepared "$LAB/prepared" --fire "$FIRE" \
  --image "$LAB/signed/base.img" --efi-cert "$CERT" --key "$KEY" \
  --version dev-signed-1 --url https://example.invalid/live.img --output "$LAB/signed-feed"
```

With `--efi-cert`, the signer extracts the actual fallback EFI file, verifies its signature,
checks the command line and rehashes the system. It lists the embedded files and checks
the KB, public keys and blobs against the staged inputs before signing the catalogue.
These consistency checks complement the signed input verification and the VM tests.

## Prove the write and the boot

Run the following as a normal KVM user. The first command uses the actual Linux Creator
inside a separate Debian initramfs. It builds a read-only input disk and attaches a fresh
16 GB file as a removable USB disk. The guest checks QEMU, the sole expected device,
per-run serial, size, vendor and blank prefix before submitting any confirmation.
The guest must reject the wrong phrase. The optional `--faults` pass additionally
presents a protected disk, disconnects a virtual drive mid-write and cuts virtual power
mid-write. Each failure must leave sector zero and the data marker unpublished. A last
run re-creates the media and verifies its contents. No host device is passed through.

```sh
python3 "$LIVE/writer_vm.py" "$LAB/os" "$CREATOR" "$LAB/signed-feed" "$LAB/writer" --faults
python3 "$LIVE/vm.py" boot "$LAB/rejected" "$LAB/writer/stick.img" \
  --secure-boot-cert "$LAB/firmware-test/wrong.crt" --expect-rejected
python3 "$LIVE/vm.py" boot "$LAB/bad-root" "$LAB/writer/stick.img" \
  --secure-boot-cert "$CERT" --expect-corrupt
python3 "$LIVE/vm.py" boot "$LAB/accepted" "$LAB/writer/stick.img" \
  --secure-boot-cert "$CERT" --verify-chat
```

The second negative test copies the real boot sectors and EFI partition to a new
sparse file with an empty system partition. The signed image must reach the digest
check, refuse the modified system and halt. The kernel command line includes `panic=0`
to keep Debian's initramfs from offering a recovery shell on verification failure.

The test enrolls keys in a new private OVMF variables file for each boot. It never writes
the host's firmware. A timeout does not count as a rejection. The negative run needs an
explicit firmware denial. For the positive run, check Linux's Secure Boot message and
wait for `Fire proof: PASS authenticated offline chat and revocation` in the serial log.
Then capture the desktop, send a power request from another terminal and wait for the
first process to exit with the unchanged witness disk digest.

```sh
python3 "$LIVE/vm.py" screen "$LAB/accepted" "$LAB/activated.png"
python3 "$LIVE/vm.py" poweroff "$LAB/accepted"
```

For an unattended finish, run the following in a second terminal once the
boot command creates `before.sha256`. It waits up to an hour for the authenticated
response and revocation, verifies their order and saves `chat.png` in the test
folder after 30 seconds. It requests a clean shutdown, allows two minutes for
the runner to record the final digest and reads the witness disk independently.
Check the exit codes of **both** processes. Inspect the screenshot separately.
An incomplete chat leaves the running guest available for inspection.

```sh
python3 "$LIVE/vm.py" finish-chat "$LAB/accepted"
```

This development-only test reserves six virtual CPUs and 11.5 GiB RAM. It has no NIC.
An independent preflight checks the fixture's action classes before the local planner
attempts S1 setup. The only possible consent in the fixture is for the known large
artifact, with an empty alternate download source. Check the exact activation, successful
publish transition, provenance of the two artifacts, a real HTTP 200 response with the
word `blue` and revocation of the temporary client key. The regular boot never sets
these proof flags. Use an ordinary boot to exercise first-run controls.

To test automatic selection under the 4B minimum, first use the Creator to include
`minicpm5-2b.gguf.q4-k-m` on a separate image. Leave the 4B model in the base.
Build the development fixture with the matching `proof.py` from this checkout.
The host sets `opt/ever-fire/small` so the guest does not force an oversized
served model. Earlier proof scripts, including revision 4, ignore this flag.
Use a 7 GiB guest with four virtual CPUs, without a network or a setup-model override.

```sh
python3 "$LIVE/vm.py" boot "$LAB/small" "$LAB/with-small.img" \
  --secure-boot-cert "$CERT" --verify-small --snapshot
```

Wait for the local plan marker, then use `poweroff` as above. The host checks for a
validated CPU call from the 2B setup model, a positive local plan and an automatic
choice of served model. Any 4B setup call fails the test. This test stops at review.
The recommended serving weights can still require a separate download.

For the network controls, use a separate boot with `--isolated-network --snapshot`.
This supplies private virtual Ethernet with no external routing and discards changes
to the input stick. It uses 4 GiB to exercise the interface only. Open the connection
picker, return to the welcome screen and choose **Start offline**. Open the storage
dialog to confirm that NetworkManager reports disabled. Verify that restarting the
window in the same session preserves the choice. This test cannot establish Wi-Fi
or internet connectivity.

## Compare the embedded model on two CPU engines

This optional experiment is limited to disposable development builds. On a
Linux x86-64 builder, download the
[Colibri 2.4.0 archive](https://github.com/JustVugg/colibri/releases/download/v2.4.0/colibri-v2.4.0-linux-x86_64.tar.gz)
from the [release](https://github.com/JustVugg/colibri/releases/tag/v2.4.0).
Read its licence and third-party notices before distributing any files. Set
`FIRE_TEST_COLIBRI` to the absolute archive path in the environment of
`assemble.sh` (include it in the explicit `sudo env` arguments). The builder
checks the pinned digest and demands the original 4B model. Production
assembly refuses this variable. No test archive is needed for normal builds.

The [development check](../../specs/F22-live-brain/colibri_smoke.py) runs on
the guest when using `--verify-chat`. It checks both digests, imports metadata
with a reference to the original GGUF, rejects unauthenticated chat, requires
the exact answer with a temporary key, and stops the server. Fire then runs
its regular 4B planning, setup, tuning and authenticated chat proof. After
both host processes exit successfully, verify the additional markers in order.

```sh
python3 -B "$LIVE/vm.py" check-engines "$LAB/accepted"
```

For a standalone CPU check on a compatible Linux x86-64 test machine, run as
an ordinary account. Use Python 3.12 or later and install the OpenMP runtime.
Keep the archive and model in a trusted, read-only location while testing.

```sh
python3 -IB "$LIVE/../../specs/F22-live-brain/colibri_smoke.py" \
  "$FIRE_TEST_COLIBRI" \
  "$LAB/prepared/blobs/00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4"
```

The guest prints one `Fire evidence` header and a bounded set of `Fire recipe`
JSON lines for the nightly [run-log converter](../../apps/e2e/nightly/run-logs.ts).
Check the count, inspect attempts separately and preserve failures before
submitting any coverage record. Never submit the full journal or serial log.
Success on this test shows that the CPU engine can answer with these weights.
It does not qualify its planner, GPU path or supervised serving lifecycle.

## Publisher procedure

1. Build with the stable channel, the approved Fire trust roots and the intended public
   Creator key compiled into both the CLI and the graphical application. Use
   `catalog.py prepare --production` without `--keys`. A fresh stable manifest must
   validate against built-in maintainer and CI signatures.
2. Run the signed assembly above with `FIRE_LIVE_PROFILE=production` and approved
   signing inputs. Production excludes the development key directory contents, test
   services, proof scripts and QEMU marker handling in the boot service. Run
   `catalog.py sign --production --efi-cert "$CERT"` against that output with a real
   publisher URL, version, monotonically increasing sequence and authorized catalogue key.
   A private lab certificate establishes no compatibility with retail firmware.
3. Before staging the binaries, build the Creator notices from the checkout used for both
   programs. Fetch the locked dependencies of both Creator manifests for x86-64 Windows
   GNU and Linux GNU, and install the locked UI dependencies. From the repository root,
   with `KIT` set to an absolute, private staging folder, run the following commands.

   ```sh
   cargo xtask notices --creator "$KIT/Windows"
   cargo xtask notices --creator "$KIT/Linux"
   ```

   Each command needs a new directory name. Keep LICENSE.txt, NOTICE.txt and
   THIRD-PARTY-NOTICES.txt together with each portable copy. The installer embeds these
   three files. The kit signer checks their presence before writing a new inventory.
   Compare the actual loader, NSIS, compiler runtimes and any other bundled files with
   their notices. Add the notices for the actual toolchain and extra components as needed.
   The generated list covers the two Rust dependency graphs, UI dependencies, Rust
   standard library, WebView2 loader and NSIS. It does not cover the operating system,
   engine archives or models.

   Stage the Windows GUI, CLI and WebView2 loader and both Linux executables. Sign the
   application binaries with the authorized publisher and verify the loader's provenance.
   The per-user installer uses NSIS. Use a unique version and fresh output filename.
   For a development installer only, use `-DDEVELOPMENT`. For a publisher build, replace
   it with `-DSIGN_COMMAND=...` pointing to an approved wrapper that signs **and verifies**
   the file in its first argument. A missing command fails production compilation.
   The provided Windows wrapper is `packaging/windows/sign-creator.cmd`. Set
   `FIRE_SIGNTOOL` to the Windows SDK executable, `FIRE_CREATOR_PUBLISHER` to the
   certificate thumbprint in the current user's personal store and `FIRE_TIMESTAMP_URL`
   to an approved HTTPS timestamp service. The wrapper checks the publisher and
   timestamp after SignTool validates the signature.
   The installer and uninstaller both call that wrapper. Verify both on a clean Windows VM
   with the WebView2 runtime. Installing Creator grants no permission to erase a drive.
4. Stage all kit files, including notices, inventory and the signed Release directory,
   before sealing the kit. Use a separately trusted public key when verifying a transfer.

```sh
makensis -DDEVELOPMENT -DVERSION=0.3.0-test1 "-DSTAGE=$KIT/Windows" \
  "-DOUTFILE=$KIT/Ever-Fire-USB-Creator-Setup.exe" packaging/windows/creator.nsi
python3 "$LIVE/bundle.py" "$KIT" --sign-key "$KEY"
python3 "$LIVE/bundle.py" "$KIT" --verify-key "$TRUSTED_PUBLIC"
```

The detached signature covers the ordered SHA-256 inventory, including both platform
applications, the installer and any prepared images. An extra file, missing file, link
or modified payload fails verification. Keep personal files, output caches and private
keys outside the kit. Boot a writable copy because cache initialization changes the disk.

## Before publishing

Each of these needs evidence of its own. The VM tests above do not replace them.

- **Physical media.** On dedicated Windows and Linux test hosts with backed-up drives: a write, an unplug, write
  protection, a hot swap during the download, power loss during the copy, and a new image after each failure.
- **Hardware.** Wi-Fi and keyboard navigation on real machines. AMD, Intel, NVIDIA and hybrid graphics, shared
  memory, low VRAM and software-only Vulkan. Record actual inference, retained layers, time and memory per GPU.
- **A whole setup** from physical media: approval, tuning, an authenticated request, a second host, and a missing
  artifact downloaded through Wi-Fi.
- **The Windows installer** and uninstaller on a clean system.
- **Redistribution.** Third-party notices, firmware and model licences, key custody, trusted time, knowledge-base
  refresh and the signed firmware chain.

Retain the package list, model and engine notices, firmware terms,
corresponding sources or source offer where required, signed artifact digests, measured
hardware coverage, expiry dates and update procedure with the release record.
