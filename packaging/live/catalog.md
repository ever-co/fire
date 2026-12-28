# Preparing a Fire Live catalogue

This builder implements [F21](../../specs/F21-live-usb/spec.md), D-F21-3 and A-F21-1.
It runs on the Linux build host. Python 3.11 or later is used for packaging because
the build host already has streaming file, HTTPS and subprocess support in its standard
library. The installed app and its KB verifier stay in Rust. OpenSSL 3 handles Ed25519.

## Input and output contract

- `prepare` copies a single edge KB manifest, signature and archive plus development
  public keys to isolated staging. It initializes private temporary state and runs
  Fire's local KB sync before reading any launch instructions. It accepts a fresh,
  verified development release and reads its default brain and both Linux x86-64
  variants. No source path, signing secret or copy of the temporary state ships.
- The cache is keyed by lowercase SHA-256. Every copy is checked against the length
  and digest in the verified pin. Missing inputs fail unless `--download` was explicitly
  requested. A corrupt cache entry always fails. The output holds `kb/`, `kb-keys/`,
  `blobs/` and `extras.json`. These inputs stay separate from the resulting disk image.
- Extras are unrestricted single-file GGUF models, including any optional smaller setup
  brain, and engine archives from matching Linux x86-64 install recipes.
  The builder excludes duplicated content, gated inputs,
  required license acceptances and recipes specific to a different distribution.
  The creator can cache any subset. Fire still checks the target machine and reviews
  an install plan before using one.
  An optional archive is a cache entry. For example, the pinned Colibri Linux build
  requires glibc 2.43 and the initial Debian 13 image ships 2.41. Strata's separate
  server launcher is absent. Neither can replace the default model's reviewed CPU or
  Vulkan server. The KB's K21 definition and per-model lists decide which servers the
  builder may embed.
- `sign` checks the prepared inputs again and hashes the exact 5 GiB image. It signs
  the raw UTF-8 bytes of `live.json` with a separate local development key. The detached
  signature `live.json.sig` and `public.hex` contain lowercase hex. The creator must
  receive a trusted public key independently of the catalogue. A digest-named symlink
  makes the image available for local testing.
- Each destination must be new. No command writes to a device, installs software,
  publishes a release or changes the system trust store.

## Trust profiles

The default profile is for local development. Use `--keys` only with development
`prepare`. The two examples below use this mode. For a production build, use
`prepare --production` without `--keys` and `sign --production` with the same stable
release and independently provisioned signing credentials. Both commands recheck
the release with Fire's compiled public keys. They require a fresh stable KB signed by
the maintainer and CI. A development override or edge bundle fails this check. Production
leaves `kb-keys/` empty. The image assembler checks the selected profile again.

The signer also produces `updates.json` and its detached signature for
[automatic refresh](updates.md). Keep these together with the original catalogue
and signature. The release counter defaults to UTC epoch seconds. For a controlled
series, supply a strictly increasing `--sequence` for every changed catalogue.

## Build and check

Run from the Fire checkout on the build host. Set `LAB` to an external private build
directory, `FIRE` to the freshly built CLI and `IMAGE` to the assembled base. Obtain
`kb-out/` from the KB compiler and its signer. Obtain `kb-keys/dev-*.pub` from the
trusted developer separately. Keep the KB signing key elsewhere. Place any offline
inputs in `assets/`, with one file per SHA-256 and no filename extension.

```sh
python3 -B -m unittest discover -s packaging/live -p test_catalog.py
python3 packaging/live/catalog.py prepare --fire "$FIRE" \
  --kb "$LAB/kb-out" --keys "$LAB/kb-keys" --cache "$LAB/assets" \
  --output "$LAB/prepared"
```

Add `--download` to allow a missing base input to be streamed directly into staging
from the first HTTPS source of its verified pin. This leaves the original cache intact.
No optional model or engine is fetched. A failed transfer leaves no published directory.
The image assembler embeds only the three directories under `prepared/`. Keep the file
`extras.json` beside them for signing. The candidate archives and temporary Fire state
are unnecessary for offline setup.

Generate a separate developer key once in a new directory outside the checkout.
The release command refuses keys with broader permissions or a different owner. Use
the public key derived here for the creator's development trust configuration.

```sh
umask 077
mkdir "$LAB/local-catalog-key"
KEY="$LAB/local-catalog-key/dev.pem"
openssl genpkey -algorithm ED25519 -out "$KEY"
openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n'
printf '\n'
```

After assembly, use the same verified inputs to build the catalogue. The example uses
an intentionally unresolvable URL for offline tests. Replace it with the image's HTTPS
address when checking a hosted development build.

```sh
python3 packaging/live/catalog.py sign --fire "$FIRE" --prepared "$LAB/prepared" \
  --image "$IMAGE" --url https://example.invalid/fire-live.img --key "$KEY" \
  --version dev-1 --output "$LAB/catalog"
```

The signer checks the development KB again, reconstructs the optional list, checks each
prepared blob and requires the original base partition table. The image digest covers
every byte including unused space. The symlink in `catalog/` points at the source image,
so keep that file in place. The creator must check the digest again when reading it.
These checks do not prove that the image actually boots or that the staged contents
were included correctly. Run the F21 offline boot and decision tests before release.
The KB retains its own expiry date. The [startup check](updates.md) can accept a newer
signed KB with compatible offline pins, even if the embedded release has expired.
