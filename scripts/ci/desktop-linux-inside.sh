#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# What `scripts/ci/desktop-linux.sh` runs inside a container of the glibc floor's distribution:
# the system's libraries of one architecture, a Rust toolchain, and the release build of the
# desktop program for that target (spec F16, D-F16-20; spec F17, D-F17-82).
#
#   desktop-linux-inside.sh <x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu>
#
# The repository is at /src. The program is left in /out, under the name the release manifest
# knows it by.
set -euo pipefail

target="${1:?the target}"
: "${RUSTUP_VERSION:?}" "${RUSTUP_SHA256:?}" "${RUST_TOOLCHAIN:?}"
export DEBIAN_FRONTEND=noninteractive

# GTK 3, libsoup 3 and JavaScriptCore come with WebKitGTK 4.1; the tray's library and the image
# library beside it.
libraries=(libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev)
tools=(ca-certificates curl file binutils pkg-config gcc libc6-dev)

echo "the system's libraries for $target"
case "$target" in
  x86_64-unknown-linux-gnu)
    apt-get update > /dev/null
    apt-get install -y --no-install-recommends "${tools[@]}" "${libraries[@]}" > /tmp/apt.log 2>&1 \
      || { cat /tmp/apt.log; exit 1; }
    ;;
  aarch64-unknown-linux-gnu)
    # The image's own sources serve x86-64 only; ARM64 packages are in the distribution's ports
    # archive. Both are the distribution's own: the libraries of the glibc floor. The compilers
    # are this machine's, with the distribution's ARM64 cross-compiler as the linker.
    . /etc/os-release
    sed -i 's/^deb /deb [arch=amd64] /' /etc/apt/sources.list
    {
      for suite in "$VERSION_CODENAME" "$VERSION_CODENAME-updates" "$VERSION_CODENAME-security"; do
        echo "deb [arch=arm64] http://ports.ubuntu.com/ubuntu-ports $suite main universe"
      done
    } > /etc/apt/sources.list.d/arm64.list
    dpkg --add-architecture arm64
    apt-get update > /dev/null
    apt-get install -y --no-install-recommends "${tools[@]}" \
      gcc-aarch64-linux-gnu libc6-dev-arm64-cross "${libraries[@]/%/:arm64}" > /tmp/apt.log 2>&1 \
      || { cat /tmp/apt.log; exit 1; }
    # ARM64 is linked by the cross-compiler, and its libraries are found in their own
    # pkg-config folders and in no other.
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export PKG_CONFIG_ALLOW_CROSS=1
    export PKG_CONFIG_LIBDIR=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig
    ;;
  *)
    echo "::error::no desktop build for $target here"
    exit 2
    ;;
esac
pkg-config --modversion gtk+-3.0 webkit2gtk-4.1 libsoup-3.0
# `sed`, which reads to the end: under pipefail, `head` would end `ldd` by a closed pipe.
ldd --version | sed -n 1p

echo "Rust $RUST_TOOLCHAIN, by rustup $RUSTUP_VERSION verified by its SHA-256"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
  --output /tmp/rustup-init \
  "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init"
echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum --check --strict -
chmod +x /tmp/rustup-init
/tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain "$RUST_TOOLCHAIN" \
  --target "$target" 2>&1 | tail -n 3
export PATH="$HOME/.cargo/bin:$PATH"
rustc --version
cargo --version

cd /src/apps/desktop
cargo build --release --locked -p ever-fire-desktop --target "$target"

mkdir -p /out
cp "target/$target/release/ever-fire-desktop" "/out/fire-desktop-$target"
file "/out/fire-desktop-$target"
sha256sum "/out/fire-desktop-$target"
# This machine's own program runs here: it says the version the pipeline stamped.
if [ "$target" = x86_64-unknown-linux-gnu ]; then
  said="$("/out/fire-desktop-$target" --version)"
  echo "$said"
  if [ -n "${FIRE_BUILD_VERSION:-}" ] && [ "$said" != "ever-fire-desktop $FIRE_BUILD_VERSION" ]; then
    echo "::error::the desktop program says '$said', not $FIRE_BUILD_VERSION"
    exit 1
  fi
fi
