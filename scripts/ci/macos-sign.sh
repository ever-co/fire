#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Developer ID signatures and notarisation for the macOS programs of a build (spec F17, D-F17-27,
# D-F17-85).
#
#   scripts/ci/macos-sign.sh check <file>...
#       Every run. An identity made here and thrown away, with the marker of a Developer ID
#       certificate, signs a copy of each file, and each copy must verify. The files themselves are
#       not changed. It proves as well what `sign` does without credentials, and what it does when
#       Apple does not notarise the programs.
#
#   scripts/ci/macos-sign.sh sign <file>...
#       What the workflow says in FIRE_MACOS_SIGN:
#         no        a pull request or `develop`: it says so and changes nothing.
#         optional  `stage`: signs when it was given the certificate and notarises when it was given
#                   the key. Without them, or when Apple does not notarise the programs, it says so
#                   in a warning and the build goes on.
#         required  `main`: signs and notarises, or fails the step.
#       Each file is signed in place: Developer ID, the hardened runtime, Apple's secure timestamp,
#       no entitlements. Then each must verify. A file that was signed and does not verify fails the
#       step on `stage` too.
#
# The credentials:
#   FIRE_MACOS_DEVELOPER_ID_P12       the certificate with its private key, a .p12 file in base64
#   FIRE_MACOS_DEVELOPER_ID_PASSWORD  the password of that file
#   FIRE_MACOS_NOTARY_API_KEY         an App Store Connect team key, as the one JSON document that
#                                     `rcodesign encode-app-store-connect-api-key` writes
# None of them is printed or put on a command line. What is written to disk is in a folder only this
# job reads, removed at the end.
#
# The tool is rcodesign, of the apple-codesign project, downloaded at the version and SHA-256 the
# workflow names (APPLE_CODESIGN_VERSION, APPLE_CODESIGN_SHA256) and verified before it is used
# (D-F17-5). Its own documentation says not to rely on its `verify` alone, so openssl, from the
# runner's own distribution, checks the signature and its certificates a second time, against
# Apple's root (APPLE_ROOT_SHA256) when the file was signed with the real identity. Run from the top
# of the repository.
set +x
set -euo pipefail
# Keep the three inputs in this shell only, away from downloads and other child processes.
export -n FIRE_MACOS_DEVELOPER_ID_P12 FIRE_MACOS_DEVELOPER_ID_PASSWORD FIRE_MACOS_NOTARY_API_KEY

mode="${1:-}"
case "$mode" in
  check)
    unset FIRE_MACOS_DEVELOPER_ID_P12 FIRE_MACOS_DEVELOPER_ID_PASSWORD FIRE_MACOS_NOTARY_API_KEY
    shift
    ;;
  sign) shift ;;
  *)
    echo "usage: $0 check|sign <file>..." >&2
    exit 2
    ;;
esac
if [ "$#" -eq 0 ]; then
  echo "$0 $mode: no file named" >&2
  exit 2
fi

# The name macOS knows a program by, from one version to the next: never changed once released.
identifier() {
  case "$(basename "$1")" in
    fire-helper-*-apple-darwin) echo co.ever.fire.helper ;;
    fire-*-apple-darwin) echo co.ever.fire.cli ;;
    *) return 1 ;;
  esac
}
for file in "$@"; do
  if [ ! -f "$file" ]; then
    echo "::error::$file does not exist"
    exit 1
  fi
  if ! identifier "$file" > /dev/null; then
    echo "::error::$file is not a macOS program this script knows"
    exit 1
  fi
done

: "${APPLE_CODESIGN_VERSION:?the workflow names the version of apple-codesign}"
: "${APPLE_CODESIGN_SHA256:?the workflow names the digest of the apple-codesign archive}"
: "${APPLE_ROOT_SHA256:?the workflow names the digest of the root certificate of Apple}"
timestamp_url=http://timestamp.apple.com/ts01

# What `sign` does without credentials, proven on every run.
if [ "$mode" = check ]; then
  before="$(sha256sum < "$1")"
  without_credentials() {
    FIRE_MACOS_SIGN="$1" FIRE_MACOS_DEVELOPER_ID_P12="${3:-}" \
      FIRE_MACOS_DEVELOPER_ID_PASSWORD="${3:-}" FIRE_MACOS_NOTARY_API_KEY='' \
      bash "$0" sign "$2" > /dev/null
  }
  if without_credentials required "$1"; then
    echo "::error::$0 sign goes on for main without the signing credentials"
    exit 1
  fi
  if without_credentials required "$1" given; then
    echo "::error::$0 sign goes on for main without the key for the notary service"
    exit 1
  fi
  echo "without the signing credentials, or only the notary key, a build of main stops"
  if ! without_credentials optional "$1"; then
    echo "::error::$0 sign stops a build of stage that has no signing credentials"
    exit 1
  fi
  if [ "$(sha256sum < "$1")" != "$before" ]; then
    echo "::error::$0 sign changed $1 without the signing credentials"
    exit 1
  fi
  echo "without the signing credentials, a build of stage goes on and says so"
fi

policy="${FIRE_MACOS_SIGN:-no}"
if [ "$mode" = sign ]; then
  case "$policy" in
    no)
      echo "not signed: only a build of stage or main is (D-F17-27); the macOS programs stay as the linker made them"
      exit 0
      ;;
    optional | required) ;;
    *)
      echo "::error::FIRE_MACOS_SIGN is '$policy', not no, optional or required"
      exit 1
      ;;
  esac
  missing=()
  [ -n "${FIRE_MACOS_DEVELOPER_ID_P12:-}" ] || missing+=(FIRE_MACOS_DEVELOPER_ID_P12)
  [ -n "${FIRE_MACOS_DEVELOPER_ID_PASSWORD:-}" ] || missing+=(FIRE_MACOS_DEVELOPER_ID_PASSWORD)
  if [ "${#missing[@]}" -gt 0 ] && [ "$policy" = optional ]; then
    echo "::warning::the macOS programs are not signed: ${missing[*]} empty (the pipeline's secret store); this channel is published all the same (RC-4 asks it of stable)"
    exit 0
  fi
  [ -n "${FIRE_MACOS_NOTARY_API_KEY:-}" ] || missing+=(FIRE_MACOS_NOTARY_API_KEY)
  if [ "${#missing[@]}" -gt 0 ] && [ "$policy" = required ]; then
    echo "::error::the macOS programs are not signed and notarised: ${missing[*]} empty (the pipeline's secret store); a build of main is not published without them (RC-4)"
    exit 1
  fi
  : "${MACOS_SIGNING_IDENTITY:?the workflow names the signing identity}"
  : "${MACOS_SIGNING_TEAM:?the workflow names the team}"
fi

as_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi; }
packages=()
command -v openssl > /dev/null || packages+=(openssl)
command -v jq > /dev/null || packages+=(jq)
command -v zip > /dev/null || packages+=(zip)
command -v curl > /dev/null || packages+=(curl ca-certificates)
if [ "${#packages[@]}" -gt 0 ]; then
  as_root apt-get update
  as_root apt-get install -y --no-install-recommends "${packages[@]}"
fi
if [ "$(uname -m)" != x86_64 ]; then
  echo "::error::the pinned rcodesign is for x86-64 Linux, not $(uname -m)"
  exit 1
fi

# fetch <url> <sha256> <file>: download, then verify before anything is used.
fetch() {
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
    --output "$3" "$1"
  echo "$2  $3" | sha256sum --check --strict -
}

# No shared executable or ready marker across jobs, even on a reused Linux runner.
umask 077
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home"
rcodesign="$work/rcodesign"
archive="apple-codesign-${APPLE_CODESIGN_VERSION}-x86_64-unknown-linux-musl"
fetch "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F${APPLE_CODESIGN_VERSION}/${archive}.tar.gz" \
  "$APPLE_CODESIGN_SHA256" "$work/apple-codesign.tar.gz"
tar -xzf "$work/apple-codesign.tar.gz" -C "$work" --strip-components=1 "$archive/rcodesign"

# signer <command> [arguments]: rcodesign with nothing of the runner's own settings. It takes
# RCODESIGN_* and a rcodesign.toml for its configuration, and AWS_* and ~/.aws for the upload to the
# notary service, where they would replace what Apple's answer says. It needs no secret from the
# environment, so it is given none.
signer() (
  for name in $(compgen -e); do
    case "$name" in
      AWS_* | RCODESIGN_* | FIRE_MACOS_*) unset "$name" ;;
    esac
  done
  export HOME="$work/home" XDG_CONFIG_HOME="$work/home"
  if [ "$1" = --version ]; then
    exec "$rcodesign" --version
  fi
  command="$1"
  shift
  exec "$rcodesign" "$command" --config-file /dev/null "$@"
)
signer --version

# open_identity <file.p12>: its private key and its certificate, as the text rcodesign reads, from
# the password in P12_PASSWORD. rcodesign opens only the older form of such a file, which a Mac's
# keychain writes, and newer openssl only writes the newer one; openssl reads both.
open_identity() {
  local opened=no form
  for form in "" -legacy; do
    if openssl pkcs12 ${form:+"$form"} -in "$1" -passin env:P12_PASSWORD -nodes -nocerts \
      -out "$work/key.pem" 2> /dev/null &&
      openssl pkcs12 ${form:+"$form"} -in "$1" -passin env:P12_PASSWORD -nodes -clcerts -nokeys \
        -out "$work/certificate.pem" 2> /dev/null; then
      opened=yes
      break
    fi
  done
  if [ "$opened" = no ]; then
    echo "::error::the signing certificate's .p12 file does not open: it is not such a file, or the password is another one"
    return 1
  fi
  if [ "$(grep -c 'BEGIN PRIVATE KEY' "$work/key.pem")" != 1 ] ||
    [ "$(grep -c 'BEGIN CERTIFICATE' "$work/certificate.pem")" != 1 ]; then
    echo "::error::the .p12 file must hold one certificate with its private key, the Developer ID Application one, and no other"
    return 1
  fi
}

# in_date <optional|required> [seconds]: the certificate open_identity read holds now, or so many
# seconds from now. One that has ended ends the run: red on main; on stage with the programs unsigned
# and a warning.
in_date() {
  local until
  if openssl x509 -in "$work/certificate.pem" -noout -checkend "${2:-0}" > /dev/null; then
    return 0
  fi
  until="$(openssl x509 -in "$work/certificate.pem" -noout -enddate | sed 's/^notAfter=//')"
  if [ "$1" = required ]; then
    echo "::error::the signing certificate ended on $until: FIRE_MACOS_DEVELOPER_ID_P12 needs a new one"
    exit 1
  fi
  echo "::warning::the macOS programs are not signed: the signing certificate ended on $until and FIRE_MACOS_DEVELOPER_ID_P12 needs a new one; this channel is published all the same (RC-4 asks it of stable)"
  exit 0
}

# sign_file <file> <team> <timestamp service, or none> [options of rcodesign]
sign_file() {
  local file="$1" team="$2" stamp="$3"
  shift 3
  signer sign --pem-file "$work/key.pem" --pem-file "$work/certificate.pem" \
    --team-name "$team" --binary-identifier "$(identifier "$file")" \
    --code-signature-flags runtime --timestamp-url "$stamp" "$@" "$file" 2> "$work/sign.log" || {
    cat "$work/sign.log"
    echo "::error::$file could not be signed"
    return 1
  }
}

# cdhash <file>: what Apple's ticket and macOS name the program by, the first 20 bytes of the
# SHA-256 of its code directory.
cdhash() {
  signer extract code-directory-raw "$1" | sha256sum | cut -c1-40
}

# verify <file> <root certificate> <identity> <team> [timestamp]: every page of the program has the
# digest its code directory lists (rcodesign); the code directory asks for the hardened runtime and
# nothing else, names the program and the team, and comes with no entitlement; its signature holds,
# is the identity's and chains to the root (openssl); with `timestamp`, Apple's holds too. Prints one
# line, or why not.
verify() {
  local file="$1" root="$2" identity="$3" team="$4" stamp="${5:-}" info signed_by stamped
  if ! signer verify "$file" > "$work/verify.log" 2>&1; then
    cat "$work/verify.log"
    echo "::error::$file: its signature does not verify"
    return 1
  fi
  info="$(signer print-signature-info "$file")"
  for line in "flags: CodeSignatureFlags(RUNTIME)" "identifier: $(identifier "$file")" "team_name: $team"; do
    if ! sed -E 's/^ +//' <<< "$info" | grep -Fx -- "$line" > /dev/null; then
      printf '%s\n' "$info"
      echo "::error::$file: its signature does not say '$line'"
      return 1
    fi
  done
  if grep -q '^ *entitlements' <<< "$info"; then
    echo "::error::$file: its signature carries an entitlement; Fire needs none (D-F17-27)"
    return 1
  fi
  # A Developer ID certificate carries a critical extension of Apple's own (1.2.840.113635.100.6.1.13),
  # which openssl does not know and would refuse.
  signer extract code-directory-raw "$file" > "$work/code-directory"
  signer extract cms-raw "$file" > "$work/cms"
  rm -f "$work/signed-by.pem"
  if ! openssl cms -verify -binary -inform DER -in "$work/cms" -content "$work/code-directory" \
    -CAfile "$root" -no-CApath -no-CAstore -purpose any -ignore_critical -signer "$work/signed-by.pem" \
    -out "$work/signed-content" 2> "$work/verify.log"; then
    cat "$work/verify.log"
    echo "::error::$file: openssl does not verify its signature"
    return 1
  fi
  signed_by="$(openssl x509 -in "$work/signed-by.pem" -noout -subject -nameopt multiline,utf8,-esc_msb |
    sed -n 's/^ *commonName *= //p')"
  if [ "$signed_by" != "$identity" ]; then
    echo "::error::$file: signed by '$signed_by', not '$identity'"
    return 1
  fi
  # -ignore_critical lets OpenSSL process Apple's private critical extension. Check the
  # Developer ID Application marker explicitly on the certificate that actually signed.
  if ! openssl x509 -in "$work/signed-by.pem" -noout -text |
    grep -E '^ *1\.2\.840\.113635\.100\.6\.1\.13: critical *$' > /dev/null; then
    echo "::error::$file: missing the Developer ID Application marker"
    return 1
  fi
  if [ -n "$stamp" ]; then
    stamped="$(sed -n '/^ *time_stamp_token:/,$p' <<< "$info")"
    if ! grep -q '^ *signature_verifies: true' <<< "$stamped" ||
      ! grep -q '^ *issuer: CN=Apple Timestamp Certification Authority' <<< "$stamped"; then
      printf '%s\n' "$info"
      echo "::error::$file: no secure timestamp of Apple's"
      return 1
    fi
    stamp=", timestamp $(sed -n 's/^ *signing_time: //p' <<< "$stamped" | sed -n 1p)"
  fi
  echo "$file: signature ok; $signed_by; $(identifier "$file"); hardened runtime$stamp; code hash $(cdhash "$file")"
}

# ticket_covers <notary log> <file>...: the log says the programs were accepted, and lists the code
# hash of each. The ticket is by code hash, so it holds for the same program outside the archive that
# was sent: in a package, as a release's own file, once installed.
ticket_covers() {
  local log="$1" file hash
  shift
  if ! jq -e '.status == "Accepted"' "$log" > /dev/null; then
    echo "Apple's notary service did not accept the programs"
    return 1
  fi
  for file in "$@"; do
    hash="$(cdhash "$file")" || return 1
    if ! jq -e --arg hash "$hash" 'any(.ticketContents[]?; .cdhash == $hash)' "$log" > /dev/null; then
      echo "Apple's ticket does not cover $file (code hash $hash)"
      return 1
    fi
  done
}

# notarise <file>...: sends the programs to Apple's notary service in one zip and waits for the answer.
notarise() {
  local archive="$work/ever-fire-${FIRE_BUILD_VERSION:-0}-macos.zip"
  zip -q -X -j "$archive" "$@" || return 1
  printf '%s' "$FIRE_MACOS_NOTARY_API_KEY" > "$work/notary-key.json" || return 1
  # Apple answers most within 5 minutes and 98 of 100 within 15.
  if ! signer notary-submit --api-key-file "$work/notary-key.json" --wait --max-wait-seconds 1200 \
    "$archive" > "$work/notary.log" 2>&1; then
    echo "The notary submission failed or timed out. Check the account and submission history."
    return 1
  fi
  # The log of the submission, which rcodesign prints line by line once Apple has answered.
  sed -n 's/^notary log> //p' "$work/notary.log" > "$work/notary-log.json"
  ticket_covers "$work/notary-log.json" "$@"
}

# notarise_or_say <optional|required> <file>...
notarise_or_say() {
  local policy="$1"
  shift
  if notarise "$@"; then
    echo "notarised by Apple: $*"
    return 0
  fi
  if [ "$policy" = required ]; then
    echo "::error::the macOS programs are signed and not notarised (above); a build of main is not published without it (RC-4)"
    return 1
  fi
  echo "::warning::the macOS programs are signed and not notarised (above); this channel is published all the same (RC-4 asks it of stable)"
}

# apple_root: Apple's root certificate in $work/apple-root.pem. 1 when Apple's site does not answer;
# a file with another digest ends the run.
apple_root() {
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
    --output "$work/apple-root.cer" https://www.apple.com/appleca/AppleIncRootCertificate.cer || return 1
  if ! echo "$APPLE_ROOT_SHA256  $work/apple-root.cer" | sha256sum --check --strict -; then
    echo "::error::Apple's root certificate is not the one the workflow names"
    exit 1
  fi
  openssl x509 -inform DER -in "$work/apple-root.cer" -out "$work/apple-root.pem"
}

if [ "$mode" = check ]; then
  # An identity like the real one: a certificate with the critical marker of a Developer ID
  # Application certificate, issued by a root, in both forms of a .p12 file.
  team=FIRECHECK0
  identity="Developer ID Application: Ever Fire build check ($team)"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=Ever Fire build check root" \
    -addext "keyUsage=critical,keyCertSign" \
    -keyout "$work/root.key" -out "$work/root.pem" 2> /dev/null
  openssl req -new -newkey rsa:2048 -nodes -subj "/CN=$identity/OU=$team" \
    -keyout "$work/leaf.key" -out "$work/leaf.csr" 2> /dev/null
  printf '%s\n' 'basicConstraints=critical,CA:FALSE' 'keyUsage=critical,digitalSignature' \
    'extendedKeyUsage=critical,codeSigning' '1.2.840.113635.100.6.1.13=critical,DER:0500' \
    > "$work/leaf.ext"
  openssl x509 -req -in "$work/leaf.csr" -CA "$work/root.pem" -CAkey "$work/root.key" \
    -set_serial 2 -days 1 -sha256 -extfile "$work/leaf.ext" -out "$work/leaf.pem" 2> /dev/null
  # Same key and subject, without the Developer ID Application marker.
  sed '/^1\.2\.840\.113635\.100\.6\.1\.13=/d' "$work/leaf.ext" > "$work/unmarked.ext"
  openssl x509 -req -in "$work/leaf.csr" -CA "$work/root.pem" -CAkey "$work/root.key" \
    -set_serial 3 -days 1 -sha256 -extfile "$work/unmarked.ext" -out "$work/unmarked.pem" 2> /dev/null
  export P12_PASSWORD="made in this job"
  for form in "" -legacy; do
    openssl pkcs12 -export ${form:+"$form"} -in "$work/leaf.pem" -inkey "$work/leaf.key" \
      -passout env:P12_PASSWORD -out "$work/check$form.p12"
    open_identity "$work/check$form.p12"
  done
  if (P12_PASSWORD=another open_identity "$work/check.p12") > /dev/null; then
    echo "::error::a .p12 file opens with another password"
    exit 1
  fi
  open_identity "$work/check.p12"
  echo "a .p12 file opens in the form openssl writes and in the one a Mac's keychain writes"

  # `goes_on` is what the script answers when it goes on to sign. The job's certificate lasts one day,
  # so two days from now it has ended.
  goes_on=3
  in_date_answers() {
    local answer=0
    (in_date "$2" "$3" > /dev/null && exit "$goes_on") || answer=$?
    if [ "$answer" != "$1" ]; then
      echo "::error::a certificate looked at $3 seconds from now, with the rule '$2', answers $answer, not $1"
      exit 1
    fi
  }
  in_date_answers "$goes_on" required 0
  in_date_answers 1 required 172800
  in_date_answers 0 optional 172800
  echo "with a certificate that has ended, a build of main stops and one of stage goes on unsigned"

  copies=()
  index=0
  for file in "$@"; do
    index=$((index + 1))
    copy="$work/$index/$(basename "$file")"
    mkdir "$work/$index"
    cp "$file" "$copy"
    if verify "$copy" "$work/root.pem" "$identity" "$team" > /dev/null 2>&1; then
      echo "::error::$file verifies as signed before it is"
      exit 1
    fi
    sign_file "$copy" "$team" none
    verdict="$(verify "$copy" "$work/root.pem" "$identity" "$team")" || {
      printf '%s\n' "$verdict"
      echo "::error::$file signed with the job's certificate does not verify"
      exit 1
    }
    echo "the signing path holds: ${verdict#"$work/$index/"}"
    copies+=("$copy")
  done

  # What `verify` must refuse: one changed byte, another identity, another root, no hardened runtime
  # and, where one is asked for, no timestamp. Each for its own reason, the words `verify` answers.
  refused() {
    local what="$1" reason="$2" answer
    shift 2
    if answer="$(verify "$@" 2>&1)"; then
      echo "::error::a program verifies with $what"
      exit 1
    fi
    if ! grep -qF -- "$reason" <<< "$answer"; then
      printf '%s\n' "$answer"
      echo "::error::a program with $what is refused for another reason than '$reason'"
      exit 1
    fi
  }
  first="${copies[0]}"
  mkdir "$work/changed" "$work/plain" "$work/unmarked"
  changed="$work/changed/$(basename "$first")"
  cp "$first" "$changed"
  # In the middle of the program's own code: one byte, replaced by its complement.
  at=$(($(wc -c < "$changed") / 2))
  byte="$(od -An -v -tu1 -j"$at" -N1 "$changed" | tr -d ' ')"
  # shellcheck disable=SC2059 # the format is the byte itself
  printf "\\$(printf '%03o' $((255 - byte)))" | dd of="$changed" bs=1 seek="$at" conv=notrunc 2> /dev/null
  refused "a changed byte" "code digest mismatch" "$changed" "$work/root.pem" "$identity" "$team"
  refused "another identity" "signed by '$identity', not" "$first" "$work/root.pem" "$identity of another" "$team"
  refused "no timestamp" "no secure timestamp" "$first" "$work/root.pem" "$identity" "$team" timestamp
  plain="$work/plain/$(basename "$1")"
  cp "$1" "$plain"
  signer sign --pem-file "$work/key.pem" --pem-file "$work/certificate.pem" --team-name "$team" \
    --binary-identifier "$(identifier "$plain")" --timestamp-url none "$plain" 2> /dev/null
  refused "no hardened runtime" "does not say 'flags: CodeSignatureFlags(RUNTIME)'" "$plain" "$work/root.pem" "$identity" "$team"
  # A valid signature from the same key and subject still needs a Developer ID leaf.
  unmarked="$work/unmarked/$(basename "$1")"
  cp "$1" "$unmarked"
  signer sign --pem-file "$work/key.pem" --pem-file "$work/unmarked.pem" --team-name "$team" \
    --binary-identifier "$(identifier "$unmarked")" --code-signature-flags runtime --timestamp-url none \
    "$unmarked" 2> /dev/null
  refused "an unmarked leaf" "missing the Developer ID Application marker" "$unmarked" "$work/root.pem" "$identity" "$team"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=Ever Fire build check root" \
    -keyout "$work/other-root.key" -out "$work/other-root.pem" 2> /dev/null
  refused "another root" "openssl does not verify" "$first" "$work/other-root.pem" "$identity" "$team"
  echo "a changed byte, another identity, another root, an unmarked leaf, no hardened runtime and no timestamp are refused"

  # Apple's ticket is read by code hash; its log here is made from the copies.
  for copy in "${copies[@]}"; do
    jq -n --arg path "programs.zip/$(basename "$copy")" --arg hash "$(cdhash "$copy")" \
      '{path: $path, digestAlgorithm: "SHA-256", cdhash: $hash}'
  done | jq -s '{status: "Accepted", issues: null, ticketContents: .}' > "$work/all.json"
  jq '.ticketContents |= .[1:]' "$work/all.json" > "$work/one-less.json"
  jq '.status = "Invalid" | .ticketContents = null' "$work/all.json" > "$work/invalid.json"
  if ! ticket_covers "$work/all.json" "${copies[@]}" ||
    ticket_covers "$work/one-less.json" "${copies[@]}" > /dev/null ||
    ticket_covers "$work/invalid.json" "${copies[@]}" > /dev/null; then
    echo "::error::a notary log is not read as it must be"
    exit 1
  fi
  echo "a notary log that leaves a program out, or that refuses them, is told from one that covers all"

  # What an answer of Apple's other than yes does, with a stand-in for the notary service.
  if (
    notarise() { return 1; }
    notarise_or_say required "${copies[@]}" > /dev/null
  ); then
    echo "::error::a build of main goes on without the notarisation"
    exit 1
  fi
  if ! (
    notarise() { return 1; }
    notarise_or_say optional "${copies[@]}" > /dev/null
  ); then
    echo "::error::a build of stage stops without the notarisation"
    exit 1
  fi
  echo "without the notarisation, a build of main stops and one of stage goes on"

  # What only Apple's own servers show: the pinned root, and a timestamp. An outage there holds no
  # build back that is not signed for Apple; a wrong answer does.
  if apple_root; then
    stamped="$work/plain/$(basename "$1")"
    cp "$1" "$stamped"
    if (sign_file "$stamped" "$team" "$timestamp_url") > "$work/timestamp.log"; then
      verdict="$(verify "$stamped" "$work/root.pem" "$identity" "$team" timestamp)" || {
        printf '%s\n' "$verdict"
        exit 1
      }
      echo "Apple's timestamp service answers: ${verdict#"$work/plain/"}"
    else
      echo "::warning::Apple's timestamp service did not answer; this run does not prove a timestamp: $(sed -n 's/^Error: //p' "$work/timestamp.log" | sed -n 1p)"
    fi
  else
    echo "::warning::Apple's site did not answer; this run does not prove its root certificate nor a timestamp"
  fi
  exit 0
fi

# sign
printf '%s' "$FIRE_MACOS_DEVELOPER_ID_P12" | base64 --decode > "$work/identity.p12" || {
  echo "::error::FIRE_MACOS_DEVELOPER_ID_P12 is not base64"
  exit 1
}
P12_PASSWORD="$FIRE_MACOS_DEVELOPER_ID_PASSWORD" open_identity "$work/identity.p12"
rm -f "$work/identity.p12"
until="$(openssl x509 -in "$work/certificate.pem" -noout -enddate | sed 's/^notAfter=//')"
echo "the certificate: $(openssl x509 -in "$work/certificate.pem" -noout -issuer), valid until $until"
in_date "$policy"
if ! openssl x509 -in "$work/certificate.pem" -noout -checkend $((30 * 24 * 3600)) > /dev/null; then
  echo "::warning::the signing certificate of the macOS programs ends on $until"
fi

if ! apple_root; then
  echo "::error::Apple's root certificate could not be downloaded, so no signature can be checked"
  exit 1
fi
for file in "$@"; do
  signed=no
  for attempt in 1 2 3; do
    # Only the timestamp service is asked over the network, and it does not always answer.
    if sign_file "$file" "$MACOS_SIGNING_TEAM" "$timestamp_url" --for-notarization > "$work/attempt.log"; then
      signed=yes
      break
    fi
    sleep $((attempt * 10))
  done
  if [ "$signed" = no ]; then
    cat "$work/attempt.log"
    exit 1
  fi
  verify "$file" "$work/apple-root.pem" "$MACOS_SIGNING_IDENTITY" "$MACOS_SIGNING_TEAM" timestamp
done
rm -f "$work/key.pem"

if [ -z "${FIRE_MACOS_NOTARY_API_KEY:-}" ]; then
  echo "::warning::the macOS programs are signed and not notarised: FIRE_MACOS_NOTARY_API_KEY empty (the pipeline's secret store); this channel is published all the same (RC-4 asks it of stable)"
else
  notarise_or_say "$policy" "$@"
fi
sha256sum "$@"
