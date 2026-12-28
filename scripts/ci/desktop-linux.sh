#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The desktop program for the two Linux targets, built in containers of the glibc floor's
# distribution (spec F16, D-F16-20; spec F17, D-F17-2 and D-F17-82).
#
#   scripts/ci/desktop-linux.sh <the folder the two programs go to>
#
# The desktop program links the system's GTK 3, WebKitGTK 4.1 and libsoup 3, as every Linux
# program that shows a window links them. So it is built where those libraries are the oldest
# Fire supports: Ubuntu 22.04, whose C library is the floor (2.35), the image named by digest.
# x86-64 is built there natively and ARM64 is cross-built there, against the same libraries from
# the distribution's own ARM64 archive. No vendor kit is downloaded (D-F17-4).
#
# One container for each target, side by side: the distribution's development packages for the
# two architectures cannot be installed in one system, since each replaces the other.
#
# The repository as the commit has it and the shell's own pages (built before this runs) go
# into each container as files, and the program comes out as a file — nothing is mounted — so
# this works on any container daemon the job reaches, whether it shares a file system with the
# job or not. Run from the top of the repository.
#
# It writes `<out>/fire-desktop-x86_64-unknown-linux-gnu` and
# `<out>/fire-desktop-aarch64-unknown-linux-gnu`, the names the release manifest knows them by.
set -euo pipefail

out="${1:?the folder the two programs go to}"
: "${RUSTUP_VERSION:?the workflow names the version of rustup}"
: "${RUSTUP_SHA256:?the workflow names the digest of rustup-init}"
: "${RUST_TOOLCHAIN:?the workflow names the Rust toolchain}"

# Ubuntu 22.04, the distribution of the glibc floor: the digest `scripts/e2e/package-install.sh`
# installs the packages in.
image="ubuntu@sha256:9abcaffc92a5279fff3a6a41635c0800ea33e528425fb389658806476e7defde"
pages="apps/desktop/ui/dist"
targets=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu)

test -f "$pages/index.html" \
  || { echo "::error::$pages is not built: the program embeds the shell's own pages"; exit 1; }
docker version --format 'the container daemon: {{.Server.Version}}' \
  || { echo "::error::no container daemon answers this job"; exit 1; }

ids=()
cleanup() {
  if [ "${#ids[@]}" -gt 0 ]; then docker rm --force "${ids[@]}" > /dev/null 2>&1 || true; fi
}
trap cleanup EXIT

started="$(date +%s)"
pids=()
for target in "${targets[@]}"; do
  id="$(docker create \
    --env "RUSTUP_VERSION=$RUSTUP_VERSION" \
    --env "RUSTUP_SHA256=$RUSTUP_SHA256" \
    --env "RUST_TOOLCHAIN=$RUST_TOOLCHAIN" \
    --env "FIRE_BUILD_VERSION=${FIRE_BUILD_VERSION:-}" \
    --env "CARGO_TERM_COLOR=${CARGO_TERM_COLOR:-auto}" \
    "$image" bash /src/scripts/ci/desktop-linux-inside.sh "$target")"
  ids+=("$id")
  # Every tracked file under `src/`, then the pages, which are built and so not tracked.
  git ls-files -z | tar --null --files-from=- --transform 's,^,src/,' -cf - | docker cp - "$id:/"
  tar --transform 's,^,src/,' -cf - "$pages" | docker cp - "$id:/"
  # Each build's transcript as it is written, every line under its target's name: the two run
  # side by side, and a job that is ended early has shown how far each got. The group's exit
  # is the build's (pipefail).
  (docker start --attach "$id" 2>&1 | sed -u "s/^/[$target] /") &
  pids+=("$!")
done

failed=0
for index in "${!targets[@]}"; do
  target="${targets[$index]}"
  status=0
  wait "${pids[$index]}" || status=$?
  if [ "$status" -ne 0 ]; then
    echo "::error::the desktop program did not build for $target (exit $status; its transcript is above, the lines under [$target])"
    failed=1
  fi
done
echo "the desktop program for Linux: $(( $(date +%s) - started )) s"
[ "$failed" -eq 0 ] || exit 1

mkdir -p "$out"
for index in "${!targets[@]}"; do
  target="${targets[$index]}"
  docker cp "${ids[$index]}:/out/fire-desktop-$target" "$out/fire-desktop-$target"
  chmod 755 "$out/fire-desktop-$target"
done
ls -l "$out"/fire-desktop-*-unknown-linux-gnu
