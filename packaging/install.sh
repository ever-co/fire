#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Ever Fire: install, from this package or from the release host, or uninstall (spec F17,
# D-F17-13, D-F17-17, D-F17-18, D-F17-30, D-F17-47).
#
#   ./install.sh [--unsigned] [--helper] [--no-service] [--prefix DIR] [--destdir DIR]
#   sh install.sh [--channel C] [--base-url URL] [--unsigned] [--helper] [--no-service] [--prefix DIR]
#   ./install.sh --uninstall [--prefix DIR] [--destdir DIR]
#
# Beside a package's release.json it installs the files that sit beside it, after checking each
# against it. Alone — the one-line installer, stamped for its channel — it downloads the
# channel's newest release, checks release.json against the release's pointer and, where this
# system's openssl verifies Ed25519, its payload against the keys stamped below, then each
# program against its size and SHA-256, before anything is placed.
#
# `fire` goes to <prefix>/bin (default ~/.local/bin) and needs no administrator. Then
# `fire install` makes it an install: the state root, the install manifest, the per-user service
# (not with --no-service). With --helper, the helper that carries out the changes that do need
# an administrator goes to the system's place — /usr/libexec/ever-fire on Linux,
# /usr/local/libexec/ever-fire on macOS — with, on Linux, the polkit action; that takes `sudo`,
# which asks for your password. The script never asks for it by itself. --destdir puts
# everything under a folder instead of `/`, for packaging and for the build's own test.
#
# It changes nothing else: not your PATH (it prints the line to add), not a setting.
#
# --uninstall first runs `fire uninstall` (the service, every setup taken back), then keeps the
# helper if its ledger says a change it made is still on this machine, and removes the rest of
# what the install placed. Your state root — models, settings, journals — is kept.

set -eu

# Stamped into a package (`cargo xtask package`).
target="@TARGET@"
version="@VERSION@"
# Stamped into the one-line installer of a channel (`cargo xtask stamp-installers`).
stamped_channel="@CHANNEL@"
base_url="@BASE_URL@"

say() { printf 'install.sh: %s\n' "$*"; }
fail() {
	printf 'install.sh: %s\n' "$*" >&2
	exit 1
}
usage() {
	cat <<'USAGE'
usage: install.sh [--unsigned] [--helper] [--no-service] [--prefix DIR] [--destdir DIR]
       install.sh [--channel C] [--base-url URL] [--unsigned] [--helper] [--no-service] [--prefix DIR]
       install.sh --uninstall [--prefix DIR] [--destdir DIR]

  --channel     stable, beta or edge (the one-line installer: default, the channel it is for)
  --base-url    fetch releases from this address (https, or http on the loopback address)
  --unsigned    install a build whose release.json is not signed by a key Fire trusts
  --helper      also place fire-helper at the system's place, through sudo
  --no-service  do not register the per-user service that starts Fire at sign-in
  --prefix      where fire goes: DIR/bin (default: ~/.local)
  --destdir     put everything under DIR instead of /, without sudo
  --uninstall   take back what Fire did, then remove what the install placed
USAGE
}

# The channel's public keys, as openssl reads them (D-F17-51).
stamped_keys() {
	cat <<'FIRE_KEYS'
@KEYS@
FIRE_KEYS
}

# The polkit action for the helper, for a download (a package carries it beside this script).
stamped_policy() {
	cat <<'FIRE_POLICY'
@POLICY@
FIRE_POLICY
}

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
prefix="${HOME:-}/.local"
destdir=""
helper=no
unsigned=no
uninstall=no
service=yes
channel=""
while [ $# -gt 0 ]; do
	case "$1" in
	--prefix)
		[ $# -ge 2 ] || fail "--prefix needs a folder"
		prefix=$2
		shift 2
		;;
	--destdir)
		[ $# -ge 2 ] || fail "--destdir needs a folder"
		destdir=$2
		shift 2
		;;
	--channel)
		[ $# -ge 2 ] || fail "--channel needs stable, beta or edge"
		channel=$2
		shift 2
		;;
	--base-url)
		[ $# -ge 2 ] || fail "--base-url needs an address"
		base_url=$2
		shift 2
		;;
	--helper)
		helper=yes
		shift
		;;
	--unsigned)
		unsigned=yes
		shift
		;;
	--no-service)
		service=no
		shift
		;;
	--uninstall)
		uninstall=yes
		shift
		;;
	-h | --help)
		usage
		exit 0
		;;
	*)
		printf 'install.sh: unknown option %s\n' "$1" >&2
		usage >&2
		exit 2
		;;
	esac
done

# Which mode: a package (release.json beside), or the one-line installer (stamped for a channel).
if [ -f "$here/release.json" ] && [ "$uninstall" = no ]; then
	mode=package
	case "$target" in
	@*) fail "this is the template in the repository; run the install.sh of a package" ;;
	esac
elif [ "$uninstall" = yes ]; then
	mode=uninstall
else
	mode=download
	case "$stamped_channel" in
	@*) fail "this is the template in the repository; run the install.sh of a package, or the one-line installer of a channel" ;;
	esac
	[ -n "$channel" ] || channel=$stamped_channel
	case "$channel" in
	stable | beta | edge) ;;
	*) fail "--channel is stable, beta or edge, not $channel" ;;
	esac
	case "$base_url" in
	https://*) ;;
	http://127.0.0.1:* | http://127.0.0.1/* | http://localhost:* | http://localhost/* | http://\[::1\]*) ;;
	*) fail "--base-url must be https (plain http only on the loopback address)" ;;
	esac
	base_url=${base_url%/}
	[ -z "$destdir" ] || fail "--destdir is for a package; the one-line installer installs for you"
fi
case "$prefix" in
/*) ;;
*) fail "--prefix must be an absolute path" ;;
esac
if [ -n "$destdir" ]; then
	case "$destdir" in
	/*) ;;
	*) fail "--destdir must be an absolute path" ;;
	esac
fi

case "$(uname -s)" in
Linux)
	system=linux
	helper_dir=/usr/libexec/ever-fire
	ledger_dir=/var/lib/ever-fire/helper
	;;
Darwin)
	system=macos
	helper_dir=/usr/local/libexec/ever-fire
	ledger_dir="/Library/Application Support/Ever Fire/helper"
	;;
*) fail "this installer is for Linux and macOS; on Windows use install.ps1" ;;
esac

# The machine's own architecture: on macOS the hardware decides, so a shell running translated on
# Apple silicon still installs ARM64 (D-F17-1, D-F17-30).
machine=$(uname -m)
if [ "$system" = macos ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
	machine=arm64
fi
case "$machine" in
x86_64 | amd64) machine=x86_64 ;;
aarch64 | arm64) machine=aarch64 ;;
esac

if [ "$mode" = download ]; then
	case "$system" in
	linux) target="$machine-unknown-linux-gnu" ;;
	macos) target="$machine-apple-darwin" ;;
	esac
else
	case "$target" in
	*-linux-*) [ "$mode" = uninstall ] || [ "$system" = linux ] || fail "this package is for Linux ($target)" ;;
	*-apple-*) [ "$mode" = uninstall ] || [ "$system" = macos ] || fail "this package is for macOS ($target)" ;;
	esac
	case "$target" in
	"$machine"-* | @*) ;;
	*) [ "$mode" = uninstall ] || fail "this package is for ${target%%-*}, and this machine is $machine" ;;
	esac
fi

bindir="$prefix/bin"
listdir="$prefix/share/ever-fire"
list="$destdir$listdir/installed.txt"
policy=/usr/share/polkit-1/actions/co.ever.fire.helper.policy

# Runs a command as root: through sudo, unless this already is root or the files go under a
# folder of the person's own (--destdir).
as_root() {
	if [ -n "$destdir" ] || [ "$(id -u)" = 0 ]; then
		"$@"
	else
		sudo -- "$@"
	fi
}

digest() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum -- "$1" | cut -d ' ' -f 1
	else
		shasum -a 256 -- "$1" | cut -d ' ' -f 1
	fi
}

# The SHA-256 a release.json gives this target's program of one kind (`cli`, `helper`). The
# manifest is written one member per line, each artifact's `kind` and `target` before its
# `sha256`.
expected() {
	awk -v kind="$1" -v target="$target" '
		/"kind":/   { k = $0; sub(/^.*"kind": *"/, "", k); sub(/".*$/, "", k) }
		/"target":/ { t = $0; sub(/^.*"target": *"/, "", t); sub(/".*$/, "", t) }
		/"sha256":/ { s = $0; sub(/^.*"sha256": *"/, "", s); sub(/".*$/, "", s)
		              if (k == kind && t == target) { print s; exit } }
	' "$2"
}

# One member of this target's program of one kind, read from the payload: the canonical form,
# one line, every artifact an object of its own with sorted keys (D-F17-30).
from_payload() {
	tr '{' '\n' <"$2" | grep -F "\"kind\":\"$1\"" | grep -F "\"target\":\"$target\"" |
		head -n 1 | sed -n "s/.*\"$3\":\"*\\([^\",}]*\\).*/\\1/p"
}

# Records one placed file: who may remove it (`user`, `root`) and its path on the system.
record() {
	if ! grep -qxF -- "$1 $2" "$list" 2>/dev/null; then
		printf '%s %s\n' "$1" "$2" >>"$list"
	fi
}

uninstall() {
	[ -f "$list" ] || fail "nothing to uninstall: $list is not there"

	# 1. What Fire did, taken back as the person: the service stopped and removed, every setup
	#    undone (the helper's changes through the helper, with its prompt). A staged layout has
	#    none of its own.
	if [ -z "$destdir" ] && [ -x "$bindir/fire" ]; then
		say "taking back what Ever Fire did: fire uninstall"
		status=0
		"$bindir/fire" uninstall || status=$?
		case $status in
		0 | 3) ;;
		*) fail "fire uninstall ended with $status; nothing was removed. What is left is listed above." ;;
		esac
	fi

	# 2. Anything the helper did that is still on the machine keeps the helper and its folder:
	#    the ledger is the only record of how to undo it.
	keep_helper=no
	if [ -x "$destdir$helper_dir/fire-helper" ]; then
		status=0
		"$destdir$helper_dir/fire-helper" --open || status=$?
		case $status in
		0) ;;
		3)
			keep_helper=yes
			say "the helper's ledger holds changes still on this machine (above): the helper and its folder are kept, so that they can be undone"
			;;
		*)
			keep_helper=yes
			say "the helper's ledger could not be read: the helper is kept"
			;;
		esac
	fi

	# 3. and 4. What the install placed.
	while IFS= read -r line; do
		[ -n "$line" ] || continue
		who=${line%% *}
		path=${line#* }
		if [ "$keep_helper" = yes ]; then
			case "$path" in
			"$helper_dir"/* | "$policy")
				say "kept: $path"
				continue
				;;
			esac
		fi
		case "$who" in
		root) as_root rm -f -- "$destdir$path" ;;
		*) rm -f -- "$destdir$path" ;;
		esac
	done <"$list"
	if [ "$keep_helper" = no ]; then
		if [ -d "$destdir$helper_dir" ]; then
			as_root rmdir -- "$destdir$helper_dir" 2>/dev/null || true
		fi
		if [ -d "$destdir$ledger_dir" ]; then
			as_root rm -rf -- "$destdir$ledger_dir"
		fi
	fi
	rm -f -- "$list" "$destdir$listdir/install.json" "$destdir$listdir/release.json" \
		"$destdir$listdir/release.payload.json"
	rmdir -- "$destdir$listdir" 2>/dev/null || true
	say "uninstalled Ever Fire. Your state root — models, settings, journals — is kept where it was."
}

# Fetches $1 into $2: no more than $3 bytes when given. Plain http only on the loopback address
# (checked above); a redirect is followed only to https.
fetch() {
	if command -v curl >/dev/null 2>&1; then
		if [ -n "${3:-}" ]; then
			curl --fail --silent --show-error --location --proto '=https,http' --proto-redir '=https' \
				--retry 2 --max-filesize "$3" --output "$2" -- "$1"
		else
			curl --fail --silent --show-error --location --proto '=https,http' --proto-redir '=https' \
				--retry 2 --output "$2" -- "$1"
		fi
	elif command -v wget >/dev/null 2>&1; then
		wget --quiet --output-document="$2" -- "$1"
	else
		fail "neither curl nor wget is on this system"
	fi
}

# Whether this system's openssl verifies Ed25519.
openssl_verifies() {
	command -v openssl >/dev/null 2>&1 || return 1
	probe=$(mktemp -d)
	openssl genpkey -algorithm ed25519 -out "$probe/k" >/dev/null 2>&1 &&
		printf 'x' >"$probe/m" &&
		openssl pkeyutl -sign -inkey "$probe/k" -rawin -in "$probe/m" -out "$probe/s" >/dev/null 2>&1 &&
		openssl pkey -in "$probe/k" -pubout -out "$probe/p" >/dev/null 2>&1 &&
		openssl pkeyutl -verify -pubin -inkey "$probe/p" -rawin -in "$probe/m" -sigfile "$probe/s" >/dev/null 2>&1
	ok=$?
	rm -rf "$probe"
	return $ok
}

# The key id of a PEM public key: the first 16 hexadecimal characters of the SHA-256 of its 32
# bytes (D-F17-19).
key_id_of() {
	openssl pkey -pubin -in "$1" -outform DER 2>/dev/null | tail -c 32 >"$1.raw"
	digest "$1.raw" | cut -c 1-16
}

# Verifies the payload $2 against the signatures of release.json $1 with the stamped keys. 0: a
# trusted key's signature holds; 1: a trusted key's signature fails (refused); 2: no signature
# by a stamped key.
verify_payload() {
	vwork=$(mktemp -d)
	stamped_keys | awk -v dir="$vwork" '
		/-----BEGIN PUBLIC KEY-----/ { n++; file = dir "/key" n ".pem" }
		file != "" { print > file }
		/-----END PUBLIC KEY-----/ { close(file); file = "" }
	'
	ids=""
	for key in "$vwork"/key*.pem; do
		[ -f "$key" ] || continue
		ids="$ids $(key_id_of "$key"):$key"
	done
	# Each signature's key id and value, in the order release.json lists them.
	sigs=$(awk '
		/"key_id":/ { k = $0; sub(/^.*"key_id": *"/, "", k); sub(/".*$/, "", k) }
		/"value":/  { v = $0; sub(/^.*"value": *"/, "", v); sub(/".*$/, "", v); print k " " v }
	' "$1")
	result=2
	while read -r id value; do
		[ -n "$id" ] || continue
		for pair in $ids; do
			[ "${pair%%:*}" = "$id" ] || continue
			key=${pair#*:}
			printf '%s' "$value" | openssl base64 -d -A >"$vwork/sig"
			if openssl pkeyutl -verify -pubin -inkey "$key" -rawin -in "$2" -sigfile "$vwork/sig" >/dev/null 2>&1; then
				[ "$result" = 1 ] || result=0
			else
				result=1
			fi
		done
	done <<EOF_SIGS
$sigs
EOF_SIGS
	rm -rf "$vwork"
	return $result
}

download() {
	work=$(mktemp -d)
	trap 'rm -rf "$work"' EXIT
	# 1. A Linux C library older than the release needs, or not glibc, is refused before any
	#    program is fetched (checked against the release below).
	glibc=""
	if [ "$system" = linux ]; then
		glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | sed -n 's/^glibc //p')
		[ -n "$glibc" ] || fail "this Linux does not use glibc; Fire's Linux programs need it"
	fi

	# 2. The pointer, then the documents of the release it names.
	say "reading the newest $channel release from $base_url"
	fetch "$base_url/fire-$channel/latest.json" "$work/latest.json" 65536 ||
		fail "no $channel release could be read from $base_url"
	tag=$(sed -n 's/.*"tag": *"\([^"]*\)".*/\1/p' "$work/latest.json" | head -n 1)
	want_release=$(sed -n 's/.*"release_sha256": *"\([0-9a-f]*\)".*/\1/p' "$work/latest.json" | head -n 1)
	[ -n "$tag" ] && [ -n "$want_release" ] || fail "latest.json names no release"
	case "$tag" in
	fire-"$channel"-*) ;;
	*) fail "latest.json is not the pointer of $channel ($tag)" ;;
	esac
	fetch "$base_url/$tag/release.json" "$work/release.json" 1048576 || fail "release.json of $tag could not be read"
	fetch "$base_url/$tag/release.payload.json" "$work/release.payload.json" 1048576 ||
		fail "release.payload.json of $tag could not be read"
	[ "$(digest "$work/release.json")" = "$want_release" ] ||
		fail "release.json of $tag is not the document latest.json names; nothing was installed"
	version=$(sed -n 's/^  "version": *"\([^"]*\)".*/\1/p' "$work/release.json" | head -n 1)

	# 3. The signature, where this system can check one.
	if ! grep -q '"signed": true' "$work/release.json"; then
		[ "$unsigned" = yes ] || fail "release $version is not signed, so it is not installable; --unsigned installs it anyway, for testing"
		say "installing an unsigned release, for testing (--unsigned)"
	elif openssl_verifies; then
		status=0
		verify_payload "$work/release.json" "$work/release.payload.json" || status=$?
		case $status in
		0) say "release $version is signed by a key Fire trusts on $channel" ;;
		1) fail "a signature of release $version does not hold: it was changed after it was signed; nothing was installed" ;;
		*)
			[ "$unsigned" = yes ] || fail "release $version is signed by no key Fire trusts on $channel; nothing was installed"
			say "release $version is signed by no key Fire trusts on $channel: installing it anyway (--unsigned)"
			;;
		esac
	else
		say "this system's openssl cannot check an Ed25519 signature: the programs are checked against a manifest read over HTTPS from the release host, and fire checks the signature itself"
	fi
	if [ -n "$glibc" ]; then
		need=$(sed -n 's/.*"linux_glibc": *"\([0-9.]*\)".*/\1/p' "$work/release.json" | head -n 1)
		if [ -n "$need" ] && [ "$(printf '%s\n%s\n' "$need" "$glibc" | sort -V | head -n 1)" != "$need" ]; then
			fail "release $version needs glibc $need; this system has $glibc"
		fi
	fi

	# 4. The programs, each into a temporary file in the target folder, held to the size and the
	#    digest the payload lists, then renamed into place.
	mkdir -p -- "$bindir" "$listdir"
	kinds="cli"
	[ "$helper" = no ] || kinds="cli helper"
	for kind in $kinds; do
		file=$(from_payload "$kind" "$work/release.payload.json" file)
		bytes=$(from_payload "$kind" "$work/release.payload.json" bytes)
		sha=$(from_payload "$kind" "$work/release.payload.json" sha256)
		[ -n "$file" ] && [ -n "$sha" ] || fail "release $version has no $kind program for $target"
		fetch "$base_url/$tag/$file" "$work/$kind" "$bytes" || fail "$file could not be read"
		[ "$(wc -c <"$work/$kind" | tr -d ' ')" = "$bytes" ] || fail "$file is not the size release $version lists; nothing was installed"
		[ "$(digest "$work/$kind")" = "$sha" ] || fail "$file is not the file release $version lists (its SHA-256 differs); nothing was installed"
		[ "$(expected "$kind" "$work/release.json")" = "$sha" ] ||
			fail "release.json and its payload disagree about $file; nothing was installed"
	done
	cp "$work/release.json" "$work/release.payload.json" "$listdir/"
	if [ -f "$list" ]; then :; else : >"$list"; fi
	tmp="$bindir/.fire.$$.new"
	cp -- "$work/cli" "$tmp"
	chmod 0755 "$tmp"
	mv -f -- "$tmp" "$bindir/fire"
	record user "$bindir/fire"
	record user "$listdir/release.json"
	record user "$listdir/release.payload.json"
	say "placed $bindir/fire"
	if [ "$helper" = yes ]; then
		stamped_policy >"$work/co.ever.fire.helper.policy"
		place_helper "$work/helper" "$work/co.ever.fire.helper.policy"
	fi
	register "$listdir/release.json"
}

# Places the helper, and on Linux the polkit action, at the system's place.
place_helper() {
	[ -n "$destdir" ] || [ "$(id -u)" = 0 ] || say "placing the helper needs an administrator: sudo asks for your password"
	as_root install -d -m 0755 -- "$destdir$helper_dir"
	as_root install -m 0755 -- "$1" "$destdir$helper_dir/fire-helper"
	record root "$helper_dir/fire-helper"
	say "placed $helper_dir/fire-helper"
	if [ "$system" = linux ]; then
		as_root install -d -m 0755 -- "$destdir${policy%/*}"
		as_root install -m 0644 -- "$2" "$destdir$policy"
		record root "$policy"
		say "placed $policy"
	fi
}

# 6. `fire install` makes the placed program an install (D-F17-31); 7. PATH.
register() {
	if [ -z "$destdir" ]; then
		args="install --method script --release $1"
		[ "$unsigned" = no ] || args="$args --unsigned"
		[ "$service" = yes ] || args="$args --no-service"
		status=0
		# shellcheck disable=SC2086 # the arguments are words of this script's own
		"$bindir/fire" $args || status=$?
		case $status in
		0) ;;
		48) say "Fire is installed and its service is not: run fire service install when you can" ;;
		*) fail "fire install ended with $status" ;;
		esac
		record user "$listdir/install.json"
	fi
	if [ "$helper" = no ]; then
		say "the helper is not placed: steps that need an administrator are not offered. Run again with --helper to place it."
	fi
	case ":${PATH:-}:" in
	*":$bindir:"*) ;;
	*) say "to run fire from any terminal, add $bindir to your PATH: export PATH=\"$bindir:\$PATH\"" ;;
	esac
	say "installed Ever Fire $version for $target"
	say "Fire comes as is, without any warranty, and you use it at your own risk"
}

install_files() {
	[ -f "$here/release.json" ] || fail "release.json is not beside install.sh"
	for pair in fire:cli fire-helper:helper; do
		file=${pair%%:*}
		kind=${pair#*:}
		want=$(expected "$kind" "$here/release.json")
		[ -n "$want" ] || fail "release.json lists no $kind program for $target"
		[ -f "$here/$file" ] || fail "$file is not beside install.sh"
		have=$(digest "$here/$file")
		[ "$have" = "$want" ] || fail "$file is not the file release.json lists (its SHA-256 differs); nothing was installed"
	done
	if ! grep -q '"signed": true' "$here/release.json"; then
		[ "$unsigned" = yes ] || fail "this build is not signed (release.json says signed: false), so it is not installable; --unsigned installs it anyway, for testing"
		say "installing an unsigned build, for testing (--unsigned): only the files' digests were checked"
	fi

	mkdir -p -- "$destdir$bindir" "$destdir$listdir"
	# Keep what an earlier install placed and is still there; drop what is gone.
	if [ -f "$list" ]; then
		kept=""
		while IFS= read -r line; do
			[ -e "$destdir${line#* }" ] && kept="$kept$line
"
		done <"$list"
		printf '%s' "$kept" >"$list"
	else
		: >"$list"
	fi

	install -m 0755 -- "$here/fire" "$destdir$bindir/fire"
	record user "$bindir/fire"
	install -m 0644 -- "$here/release.json" "$destdir$listdir/release.json"
	record user "$listdir/release.json"
	say "placed $bindir/fire"

	if [ "$helper" = yes ]; then
		place_helper "$here/fire-helper" "$here/co.ever.fire.helper.policy"
	fi
	register "$listdir/release.json"
}

case "$mode" in
uninstall) uninstall ;;
package) install_files ;;
download) download ;;
esac
