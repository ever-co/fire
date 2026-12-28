#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# What a Linux system package of Ever Fire is held to inside one distribution's container
# (spec F20, D-F20-50). Run by `package-install.sh`, as root, in a container that is thrown away:
#
#   sh /package-inside.sh <apt|dnf> <the package file> <the build's version> <at-floor|below-floor>
#
# Plain `sh`: the images hold no more than their distribution's smallest shell.
set -eu

tool="$1"
package="$2"
version="$3"
floor="$4"

say() { printf '== %s\n' "$*"; }
fail() { printf '::error::%s\n' "$*"; exit 1; }

say "the distribution, and its C library"
sed -n 's/^PRETTY_NAME=//p' /etc/os-release
(ldd --version 2>&1 || true) | head -n 1

# The files the package places, each with its mode (F17 D-F17-32; F20 D-F20-17).
placed="
755 /usr/bin/fire
755 /usr/libexec/ever-fire/fire-helper
644 /usr/share/polkit-1/actions/co.ever.fire.helper.policy
644 /usr/share/ever-fire/release.json
644 /usr/share/ever-fire/install.json
644 /usr/share/doc/ever-fire/LICENSE
644 /usr/share/doc/ever-fire/NOTICE
644 /usr/share/doc/ever-fire/THIRD-PARTY-NOTICES.txt
"

say "installed from the local file by $tool, which resolves what it depends on"
installed=0
case "$tool" in
  apt)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update > /dev/null
    apt-get install -y --no-install-recommends "$package" || installed=$?
    ;;
  dnf)
    dnf install -y "$package" || installed=$?
    ;;
  *) fail "no tool $tool" ;;
esac
if [ "$installed" -ne 0 ]; then
  # Refused by the package tool: right below the floor, and nowhere else.
  [ "$floor" = below-floor ] || fail "$tool refused the package"
  say "BELOW THE FLOOR: $tool refused the package, and nothing of it is installed"
  [ ! -e /usr/bin/fire ] || fail "$tool refused the package and left /usr/bin/fire"
  exit 0
fi

say "the tool's database names ever-fire"
case "$tool" in
  apt) known="$(dpkg-query -W -f='${Package} ${Version} ${db:Status-Abbrev}' ever-fire)" ;;
  dnf) known="$(rpm -q --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' ever-fire)" ;;
esac
echo "$known"
# The numbers of the version are the build's; what follows them is written each tool's own way.
core="$(printf '%s' "$version" | sed 's/[-+].*//')"
case "$known" in
  "ever-fire $core"*) ;;
  *) fail "the database says \"$known\" and the build is $version" ;;
esac

say "every file at its place, with its mode"
# Ubuntu's container images tell dpkg to leave documentation out (a `path-exclude` of
# /usr/share/doc in /etc/dpkg/dpkg.cfg.d): there the licence and the notices are in the package
# and in the tool's list of its files, and by the image's own setting not on the disk.
docs_kept_out=no
if [ "$tool" = apt ] && grep -rqs '^path-exclude=/usr/share/doc' /etc/dpkg/dpkg.cfg.d; then
  docs_kept_out=yes
  echo "this image's dpkg keeps /usr/share/doc out: those files are held to the tool's list of the package's files"
fi
echo "$placed" | while read -r mode path; do
  [ -n "$mode" ] || continue
  case "$docs_kept_out $path" in
    "yes /usr/share/doc/"*)
      dpkg-query -L ever-fire | grep -qx "$path" || fail "$path is not in the package's list of files"
      echo "listed $path"
      continue
      ;;
  esac
  [ -f "$path" ] || fail "$path is not there"
  is="$(stat -c '%a' "$path")"
  [ "$is" = "$mode" ] || fail "$path has mode $is, not $mode"
  echo "$mode $path"
done

say "the program runs"
ran=0
said="$(fire --version 2>&1)" || ran=$?
echo "$said"
if [ "$ran" -ne 0 ]; then
  [ "$floor" = below-floor ] && fail "below the floor the package was installed and the program does not run: the package tool must refuse it (D-F20-50)"
  fail "fire --version ended with $ran"
fi
[ "$floor" = below-floor ] && say "BELOW THE FLOOR: the package was installed and the program runs"
case "$said" in
  *"$version"*) ;;
  *) fail "fire --version does not say $version" ;;
esac
fire version --json
fire probe --json > /tmp/probe.json
head -c 300 /tmp/probe.json; echo
root=/tmp/fire-root
fire state init --state-dir "$root"
fire state --json --state-dir "$root"

say "the package manager owns the files: fire update changes nothing, and says so"
before="$(sha256sum /usr/bin/fire)"
updated=0
answer="$(fire update --json --state-dir "$root" 2>&1)" || updated=$?
echo "$answer"
[ "$updated" -ne 0 ] || fail "fire update ended with 0 on a package install"
case "$answer" in
  *INSTALL_NOT_UPDATABLE*) ;;
  *) fail "fire update did not say INSTALL_NOT_UPDATABLE" ;;
esac
case "$answer" in
  *"package manager"*) ;;
  *) fail "fire update did not say that a package manager installed it" ;;
esac
[ "$(sha256sum /usr/bin/fire)" = "$before" ] || fail "fire update changed /usr/bin/fire"

say "removed, and purged where the tool has the word"
case "$tool" in
  apt)
    apt-get remove -y ever-fire
    # Purged with dpkg's own word: once a package that came from a file is removed, no index
    # names it, and `apt-get purge` cannot find it any more.
    dpkg --purge ever-fire
    left="$(dpkg-query -W -f='${db:Status-Abbrev}' ever-fire 2>/dev/null || true)"
    case "$left" in
      '' | un*) ;;
      *) fail "dpkg still knows ever-fire after the purge ($left)" ;;
    esac
    ;;
  dnf)
    dnf remove -y ever-fire
    if rpm -q ever-fire > /dev/null 2>&1; then fail "rpm still knows ever-fire after the removal"; fi
    ;;
esac
echo "$placed" | while read -r mode path; do
  [ -n "$mode" ] || continue
  [ ! -e "$path" ] || fail "$path is left after the package was removed"
done
for folder in /usr/libexec/ever-fire /usr/share/ever-fire /usr/share/doc/ever-fire; do
  [ ! -e "$folder" ] || fail "$folder is left after the package was removed"
done

say "a person's data is not the package's: the state root is as it was"
[ -d "$root" ] || fail "the state root $root is gone"
[ -f "$root/fire.json" ] || fail "the state root has lost fire.json"

say "OK"
