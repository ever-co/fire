# Refresh a Fire Live drive or a creator catalogue

The [refresh specification](../../specs/F21-live-usb/updates.md) covers the trust
boundaries. The two workflows use different signing keys. A fresh creator catalogue
cannot authorize a KB, and a KB signer cannot replace the base image.

## At startup

The graphical session initializes Fire's private state, then runs the installed helper
as the desktop user. The helper is installed beside `catalog.py` in the immutable image.
Its isolated Python interpreter uses the system standard library.

```sh
"$FIRE_LIVE_ROOT/updates.py" boot --root "$FIRE_LIVE_ROOT" --state "$FIRE_STATE_DIR"
```

Fire verifies candidate KB archives in a temporary state directory and verifies the
winner again in the active session. An image carrying the explicit development marker
uses its embedded public keys for the edge channel. Otherwise boot requires a stable KB,
Fire's built-in trust and both maintainer and CI signatures. No update source supplies
verification keys. The release must be fresh when activated and contain a live setup
definition. A failed refresh never authorizes an install or changes an active service.

**Offline inbox.** On the running system the directory is
`$FIRE_STATE_DIR/store/updates/inbox/`. On an already initialized USB's data partition it
is `cache/updates/inbox/`. Use the verified Fire drive's own data volume. The helper
does not scan or mount other disks. Copy these three files from a signed release:

- `manifest.json`
- `manifest.json.minisig`
- `kb-1-<channel>-<release>.tar.zst`

No candidate archives, private key or key directory are needed. The example below runs
as the desktop user when the release folder is already accessible. Set `KB` to that
folder, `CHANNEL` to the image's channel and `RELEASE` to the signed release number.

```sh
inbox="$FIRE_STATE_DIR/store/updates/inbox"
mkdir -p "$inbox"
cp "$KB/kb-1-$CHANNEL-$RELEASE.tar.zst" "$KB/manifest.json.minisig" "$inbox/"
cp "$KB/manifest.json" "$inbox/"
```

The next boot checks that inbox automatically. An incomplete copy is ignored. The
original embedded KB is immutable. A newer verified release remains in the drive's update
cache and is reverified on every boot. It is safe to leave an older inbox in place.
A newer release can replace an expired one without using any of the expired content.

**Optional online check.** Run `/usr/lib/ever-fire-live/updates.py configure` from the
session to enter an HTTPS folder containing the same three files. The address must have
no credentials, query or fragment. A blank entry disables the check. The setting travels
with the USB and applies at the next boot. It issues only GET requests to fetch release
files, with no machine profile, prompt or account data. The remote host can see the
connection's IP address. Initial setup, installation consent and network configuration
remain separate. No address is enabled by default.

Metadata, signatures and KB archives are limited to 1 MiB, 64 KiB and 64 MiB respectively.
A network outage or invalid candidate leaves a fresh previously accepted KB usable.
If every candidate is expired or below the saved floor, check the clock and supply a
newer signed inbox. The release must keep at least one of the base's models and a
matching processor server usable offline. A change to all such pins requires a new base.
A damaged history file fails closed. Rebuild the drive from a current
authenticated base if its data history is unrecoverable. The drive cannot detect an
attacker restoring an entire older data partition. Its immutable base still sets the
minimum acceptable KB version.

## Before creating a replacement image

The [catalogue signer](catalog.md) emits two additional files, `updates.json` and
`updates.json.sig`. Keep both alongside `live.json` and `live.json.sig`. The update
document binds the exact catalogue hash, sequence, issuance time and expiry to the
same Ed25519 key. Provide `--sequence` when signing to use a release counter, or use
the default UTC epoch seconds. A new build needs a greater number. The update expires
with the embedded KB. Never take the trusted key from the release being downloaded.

On a host with Python 3.11+ and OpenSSL 3, set `TRUSTED_KEY` to an independently
provisioned file containing 64 hexadecimal characters. Set `CACHE` to a persistent
private cache directory, `SOURCE` to the signed release directory and `OUTPUT` to a
new output image. The source must have a digest-named copy of the base or the signer's
digest-named link. The cache needs room for the original 5 GiB base in addition to
the new output image.

```sh
set -e
manifest=$(python3 -I packaging/live/updates.py creator --source "$SOURCE" \
  --public-key "$TRUSTED_KEY" --cache "$CACHE")
fire-usb image --manifest "$manifest" --cache "$CACHE" --offline --output "$OUTPUT"
```

To check a hosted folder before each build, use the same command substitution with
explicit download consent. Replace the example address with the approved release
endpoint. Use `--minimum` to pin an independently established initial sequence.

```sh
manifest=$(python3 -I packaging/live/updates.py creator --download \
  --source https://example.invalid/fire-live/ --public-key "$TRUSTED_KEY" \
  --cache "$CACHE" --minimum 1)
```

For one command that refreshes and then creates a replacement image, add
`--output-image "$OUTPUT"` to the refresh command. It invokes only `fire-usb image`
with offline mode and the selected manifest. Use `--creator-bin` for a specific trusted
creator executable. The output path must be new. Use the separate creator workflow
when choosing optional extras or a different capacity.

The helper checks the signed update sequence, current time, manifest hash and catalogue
signature before reading the image URL. It verifies the complete image and partition
layout, then publishes the path on standard output. It reuses an existing image only
after checking it. Its accepted sequence and manifest digest live in `accepted.json`
inside this cache. On error the command fails without changing the last accepted
pointer. The creator still needs its own pinned public key and verifies its inputs.
Downloading or staging a new image never authorizes writing a physical drive.
Opening a standalone catalogue directly in the creator does not run this refresh
helper. Use the helper before a build to enforce the update sequence and expiry.

Run the offline regression tests with
`(cd packaging/live && python3 -B -m unittest -v test_catalog test_updates)`.
