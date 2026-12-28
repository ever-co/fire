#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The Linux system packages, installed by the distributions' own tools (spec F20, D-F20-50; E2E-6).
#
#   scripts/e2e/package-install.sh <the .deb> <the .rpm> <the build's version>
#
# Each package is installed by `apt` or by `dnf` in a container of each distribution below, the
# image named by digest, and held there to what `package-inside.sh` says: the tool's database
# names it, every file is at its place with its mode, the program runs, it says that the package
# manager owns it, and it is removed again without touching a person's data.
#
# The package and the script go into the container as files — nothing is mounted — so this works
# on any container daemon the job reaches, whether it shares a file system with the job or not.
#
# A distribution whose C library is older than the floor the programs are built for (D-F17-2) is
# marked `below-floor`: there the package tool must refuse the package, or the program must run.
# What it did is printed, and the page of supported platforms says it.
set -euo pipefail

deb="${1:?the .deb}"
rpm="${2:?the .rpm}"
# The version this build says it is, which the program in each container must say too.
version="${3:?the version of the build}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
inside="$here/package-inside.sh"
for file in "$deb" "$rpm" "$inside"; do
  test -f "$file" || { echo "::error::$file is not there"; exit 1; }
done

docker version --format 'the container daemon: {{.Server.Version}}' \
  || { echo "::error::no container daemon answers this job"; exit 1; }

# name | tool | image, by digest | floor
distributions=(
  "ubuntu-22.04|apt|ubuntu@sha256:9abcaffc92a5279fff3a6a41635c0800ea33e528425fb389658806476e7defde|at-floor"
  "ubuntu-24.04|apt|ubuntu@sha256:73b999393d07f2bf65a40373778a44dc9a6d54ad7718d29247d8ff9413c4d6a8|at-floor"
  "debian-12|apt|debian@sha256:268fb24c39bca92d326dd83ea3abebe4a3f7751c804ffef23bb6d857dd343ff8|at-floor"
  "fedora-45|dnf|fedora@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c|at-floor"
  "rocky-9|dnf|rockylinux@sha256:03303863808e9cd79f0c58c833db3e5f9cde9f2abe16804a267b05dc54af86e4|below-floor"
)

failed=0
for row in "${distributions[@]}"; do
  IFS='|' read -r name tool image floor <<< "$row"
  case "$tool" in
    apt) package="$deb"; as="ever-fire.deb" ;;
    dnf) package="$rpm"; as="ever-fire.rpm" ;;
    *) echo "::error::no tool $tool"; exit 1 ;;
  esac
  echo "::group::$name — $tool, $image"
  started="$(date +%s)"
  id="$(docker create "$image" sh /package-inside.sh "$tool" "/$as" "$version" "$floor")"
  docker cp "$inside" "$id:/package-inside.sh"
  docker cp "$package" "$id:/$as"
  status=0
  docker start --attach "$id" || status=$?
  docker rm --force "$id" > /dev/null
  echo "$name: $(( $(date +%s) - started )) s"
  echo "::endgroup::"
  if [ "$status" -ne 0 ]; then
    echo "::error::$name: the package did not pass (exit $status; its transcript is above)"
    failed=1
  else
    echo "$name: OK"
  fi
done
exit "$failed"
