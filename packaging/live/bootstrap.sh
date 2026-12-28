#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Creates a new build tree only. No target disk or package-manager changes on the host.
set -euo pipefail
[[ $EUID == 0 ]] || { echo "Run in an isolated Linux builder as root." >&2; exit 1; }
dir=$(realpath -m "${1:?new build directory}")
[[ ! -e $dir && $dir != / ]] || { echo "Use a fresh build directory." >&2; exit 1; }
mkdir -p "$dir"
cd "$dir"
curl -fsSL --retry 4 https://ftp-master.debian.org/keys/archive-key-13.asc -o archive.asc
key=$(gpg --batch --show-keys --with-colons archive.asc | awk -F: '$1=="fpr" && !n++ {print $10}')
[[ $key == 04B54C3CDCA79751B16BC6B5225629DF75B188BD ]] || exit 1
gpg --batch --dearmor -o archive.gpg archive.asc
unshare -m --propagation private debootstrap --keyring="$dir/archive.gpg" --force-check-gpg \
  --variant=minbase --include=ca-certificates --arch=amd64 trixie "$dir/root" https://deb.debian.org/debian
touch .bootstrap-complete
