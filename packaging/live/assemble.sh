#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Assemble an image from a clean stage, Fire binaries and verified assets.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
os=$(realpath "${1:?OS stage}")
assets=$(realpath "${2:?prepared inputs}")
cli=$(realpath "${3:?directory with fire and fire-helper}")
desktop=$(realpath "${4:?desktop binary}")
out=$(realpath -m "${5:?new build output}")
[[ $EUID == 0 && -f $os/.stage-complete && ! -e $out && -f $assets/extras.json ]]
profile=${FIRE_LIVE_PROFILE:-development}
[[ $profile == production || $profile == development ]] || exit 2
if [[ -n ${FIRE_TEST_COLIBRI:-} ]]; then
  [[ $profile == development && -f $FIRE_TEST_COLIBRI && ! -L $FIRE_TEST_COLIBRI ]] || exit 2
  FIRE_TEST_COLIBRI=$(realpath -e "$FIRE_TEST_COLIBRI")
  export FIRE_TEST_COLIBRI
fi
sign=()
if [[ $profile == production || -n ${FIRE_EFI_KEY:-}${FIRE_EFI_CERT:-} ]]; then
  sign=(--key "$(realpath -e "${FIRE_EFI_KEY:?}")" --cert "$(realpath -e "${FIRE_EFI_CERT:?}")"
        --stub "$(realpath -e "${FIRE_EFI_STUB:?}")")
fi
if [[ ${FIRE_PRIVATE_MOUNTS:-} != 1 ]]; then
  exec unshare -m --propagation private env FIRE_PRIVATE_MOUNTS=1 bash "$here/assemble.sh" "$os" "$assets" "$cli" "$desktop" "$out"
fi
if [[ $profile == production ]]; then
  # Verify the exact staged release with the executable going into this image.
  python3 -IB - "$here" "$cli/fire" "$assets" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import catalog
inputs = Path(sys.argv[3])
required, _ = catalog.verified(Path(sys.argv[2]), inputs, production=True)
catalog.require({p.name for p in (inputs / "blobs").iterdir()} ==
                {p["sha256"] for p in required}, "incorrect production inputs")
PY
fi
mkdir "$out"
cd "$out"
mkdir payload root work
live=payload/usr/lib/ever-fire-live
mkdir -p "$live"/{blobs,kb,kb-keys,store/blobs} payload/usr/bin payload/home/fire
install -m 0755 "$cli/fire" "$cli/fire-helper" payload/usr/bin/
install -m 0755 "$desktop" payload/usr/bin/ever-fire-desktop
strip --strip-unneeded payload/usr/bin/*
install -m 0755 "$here"/{session,controls,media.py,updates.py} "$live/"
install -m 0644 "$here/catalog.py" "$live/"
install -m 0644 "$here/profile" payload/home/fire/.profile
chown --reference="$os/root/home/fire" payload/home/fire
chmod 0700 payload/home/fire
install -Dm0644 "$here/fire-media.service" payload/etc/systemd/system/fire-media.service
if [[ $profile == development ]]; then
  touch "$live/development"
  install -m 0644 "$assets"/kb-keys/*.pub "$live/kb-keys/"
  install -m 0755 "$here/proof.py" "$live/"
  install -m 0644 "$here/../../specs/F22-live-brain/offline_smoke.py" "$live/offline_smoke.py"
  if [[ -n ${FIRE_TEST_COLIBRI:-} ]]; then
    install -m 0644 "$here/../../specs/F22-live-brain/colibri_smoke.py" "$live/colibri_smoke.py"
    install -m 0644 "$FIRE_TEST_COLIBRI" "$live/colibri-test.tar.gz"
    python3 -IB - "$live" "$assets" <<'PY'
import pathlib, runpy, sys
root = pathlib.Path(sys.argv[1])
trial = runpy.run_path(str(root / "colibri_smoke.py"))
with (root / "colibri-test.tar.gz").open("rb") as stream:
    trial["verify"](stream, trial["ARCHIVE"])
if not (pathlib.Path(sys.argv[2]) / "blobs" / trial["MODEL"]).is_file():
    sys.exit("missing 4B compatibility fixture")
PY
  fi
  install -Dm0644 "$here/fire-proof.service" payload/etc/systemd/system/fire-proof.service
  mkdir -p payload/etc/systemd/system/getty@tty1.service.wants payload/etc/modules-load.d
  ln -s ../fire-proof.service payload/etc/systemd/system/getty@tty1.service.wants/fire-proof.service
  printf 'qemu_fw_cfg\n' >payload/etc/modules-load.d/fire-vm.conf
fi
gcc -Wall -Wextra -Werror -O2 -D_FORTIFY_SOURCE=3 -fstack-protector-strong \
  "$here/firepack.c" -o "$live/firepack" -Wl,-Bstatic -lfuse3 -Wl,-Bdynamic -pthread -ldl
install -m 0644 "$assets"/kb/{manifest.json,manifest.json.minisig,*.tar.zst} "$live/kb/"
for file in "$assets"/blobs/*; do
  sha=${file##*/}
  [[ "$sha" =~ ^[0-9a-f]{64}$ && -f "$file" && ! -L "$file" ]]
  cp --reflink=auto "$file" "$live/blobs/$sha"
  chmod 0444 "$live/blobs/$sha"
  echo "$sha  $live/blobs/$sha" | sha256sum --check
  ln "$live/blobs/$sha" "$live/store/blobs/$sha"
done
[[ $(find "$live/blobs" -type f | wc -l) == 3 ]]
mount -t overlay -o "lowerdir=$os/root,upperdir=$out/payload,workdir=$out/work" overlay root
for bin in /usr/bin/{fire,fire-helper,ever-fire-desktop} /usr/lib/ever-fire-live/firepack; do
  chroot root ldd "$bin" > "deps-${bin##*/}"
  if grep 'not found' "deps-${bin##*/}"; then exit 1; fi
done
# squashfs-tools follows the two hard links to each artifact only once.
mksquashfs root root.sqfs -noappend -comp zstd -Xcompression-level 3 -b 1M \
  -no-progress -processors 4 -wildcards -e 'boot/*' \
  >squash.log
python3 -B "$here/disk.py" "$os" "$out" "${sign[@]}"
