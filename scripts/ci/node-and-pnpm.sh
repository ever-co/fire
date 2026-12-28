#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The pipeline's Node and pnpm, for every job that needs them (spec F17, D-F17-5; spec F20, §9).
#
# Node is downloaded at the version and SHA-256 the workflow names in NODE_VERSION and
# NODE_SHA256 (the digest nodejs.org publishes for the file in its SHASUMS256.txt), verified
# before it is unpacked, and put on the path of the steps that follow. Node 25 and later no
# longer ship corepack, so it comes from the registry at COREPACK_VERSION; the version of pnpm
# is read from `packageManager` in the root package.json, so one place names it.
#
# Run from the top of the repository, as a step of its own:
#
#   - name: Node and pnpm, pinned
#     run: scripts/ci/node-and-pnpm.sh
set -euo pipefail

: "${NODE_VERSION:?the workflow names the version of Node}"
: "${NODE_SHA256:?the workflow names the digest of the Node archive}"
: "${COREPACK_VERSION:?the workflow names the version of corepack}"

as_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi; }
if ! command -v xz >/dev/null; then
  as_root apt-get update
  as_root apt-get install -y --no-install-recommends xz-utils
fi

tools="${RUNNER_TEMP:-/tmp}/fire-node"
rm -rf "$tools"
mkdir -p "$tools"
name="node-v${NODE_VERSION}-linux-x64"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
  --output "$tools/node.tar.xz" "https://nodejs.org/dist/v${NODE_VERSION}/${name}.tar.xz"
echo "${NODE_SHA256}  $tools/node.tar.xz" | sha256sum --check --strict -
tar -xJf "$tools/node.tar.xz" -C "$tools"
rm -f "$tools/node.tar.xz"

# For the rest of this script, and for the steps after it.
export PATH="$tools/${name}/bin:$PATH"
if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$tools/${name}/bin" >> "$GITHUB_PATH"
fi

node --version
npm install --global "corepack@${COREPACK_VERSION}"
corepack enable
manager="$(node -p "require('./package.json').packageManager")"
corepack prepare "$manager" --activate
pnpm --version
