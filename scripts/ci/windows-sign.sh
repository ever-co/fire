#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Authenticode signatures for the Windows files of a build (spec F17, D-F17-19, D-F17-27).
#
#   scripts/ci/windows-sign.sh check <file>...
#       Every run. A certificate made here and thrown away signs a copy of each file with jsign, and
#       each copy must verify against it with osslsigncode. The files themselves are not changed: this
#       proves the signing path, its tools and their pins on every pull request. It proves as well
#       that `sign` stops a build of `stage` or `main` that has no credentials.
#
#   scripts/ci/windows-sign.sh sign <file>...
#       Only where the workflow says the build is signed (FIRE_WINDOWS_SIGN=yes: `stage` and `main`);
#       otherwise it says so and changes nothing. Signs each file in place with the project's
#       publisher identity, a certificate profile of Azure Trusted Signing (WINDOWS_SIGNING_*), with a
#       SHA-256 digest and an RFC 3161 timestamp. Then each file must verify: a signature that chains
#       to the publisher's root, certificates no revocation list names (read online), a signer whose
#       common name is WINDOWS_SIGNING_PUBLISHER, and a timestamp that verifies. A file that does not
#       fails the step, so a signed build never ships an unsigned program. With the credentials empty
#       it fails too, so nothing of such a build is published.
#
# The credentials are AZURE_TENANT_ID, AZURE_CLIENT_ID and AZURE_CLIENT_SECRET, a service principal
# that may sign with the profile. They are exchanged for an access token (the client-credentials grant,
# scope https://codesigning.azure.net/.default); the token is masked and reaches jsign through its
# environment, never a command line, and none of the three is printed.
#
# Tools, each downloaded at the version and SHA-256 the workflow names and verified before it is used
# (D-F17-5): jsign (JSIGN_VERSION, JSIGN_SHA256), the Java runtime it runs on (JRE_VERSION,
# JRE_SHA256: an Eclipse Temurin JRE), osslsigncode, which verifies (OSSLSIGNCODE_VERSION,
# OSSLSIGNCODE_SHA256: the project's own static build; the distribution's 2.8 cannot read the
# timestamp service's tokens, which carry no signing time), and the root certificate the publisher's
# certificate and the timestamp chain to (SIGNING_ROOT_SHA256). openssl comes from the runner's own
# distribution. Run from the top of the repository.
set -euo pipefail

mode="${1:-}"
case "$mode" in
  check | sign) shift ;;
  *)
    echo "usage: $0 check|sign <file>..." >&2
    exit 2
    ;;
esac
if [ "$#" -eq 0 ]; then
  echo "$0 $mode: no file named" >&2
  exit 2
fi
for file in "$@"; do
  if [ ! -f "$file" ]; then
    echo "::error::$file does not exist"
    exit 1
  fi
done

: "${JSIGN_VERSION:?the workflow names the version of jsign}"
: "${JSIGN_SHA256:?the workflow names the digest of the jsign jar}"
: "${JRE_VERSION:?the workflow names the version of the Java runtime}"
: "${JRE_SHA256:?the workflow names the digest of the Java runtime archive}"
: "${OSSLSIGNCODE_VERSION:?the workflow names the version of osslsigncode}"
: "${OSSLSIGNCODE_SHA256:?the workflow names the digest of the osslsigncode archive}"

# A build that has to be signed and was not given the credentials must stop here.
if [ "$mode" = check ]; then
  if FIRE_WINDOWS_SIGN=yes AZURE_TENANT_ID='' AZURE_CLIENT_ID='' AZURE_CLIENT_SECRET='' \
    bash "$0" sign "$1" > /dev/null; then
    echo "::error::$0 sign goes on without the signing credentials"
    exit 1
  fi
  echo "without the signing credentials, a build of stage or main stops"
fi

if [ "$mode" = sign ]; then
  if [ "${FIRE_WINDOWS_SIGN:-no}" != yes ]; then
    echo "not signed: only a build of stage or main is signed (D-F17-19)"
    exit 0
  fi
  if [ -z "${AZURE_TENANT_ID:-}" ] || [ -z "${AZURE_CLIENT_ID:-}" ] || [ -z "${AZURE_CLIENT_SECRET:-}" ]; then
    echo "::error::not signed: AZURE_TENANT_ID, AZURE_CLIENT_ID or AZURE_CLIENT_SECRET is empty (the signing service principal, from the pipeline's secret store); a build of stage or main is not published without it: $*"
    exit 1
  fi
  : "${WINDOWS_SIGNING_ENDPOINT:?the workflow names the signing endpoint}"
  : "${WINDOWS_SIGNING_ACCOUNT:?the workflow names the signing account}"
  : "${WINDOWS_SIGNING_PROFILE:?the workflow names the certificate profile}"
  : "${WINDOWS_SIGNING_PUBLISHER:?the workflow names the publisher}"
  : "${WINDOWS_SIGNING_TIMESTAMP_URL:?the workflow names the timestamp service}"
  : "${SIGNING_ROOT_SHA256:?the workflow names the digest of the root certificate}"
  if [[ ! "$AZURE_TENANT_ID" =~ ^[A-Za-z0-9.-]+$ ]]; then
    echo "::error::AZURE_TENANT_ID is not a tenant id"
    exit 1
  fi
fi

# A script is signed as text. Windows PowerShell reads a script without a byte-order mark in the
# computer's own code page, so a byte outside ASCII would make the text Windows hashes differ from the
# text that was signed on some computers: such a script is refused before anything is signed.
for file in "$@"; do
  case "$file" in
    *.ps1 | *.psm1 | *.psd1)
      if LC_ALL=C grep -q '[^[:print:][:space:]]' "$file"; then
        echo "::error::$file holds a byte that is not ASCII; its signature would not hold on every computer"
        exit 1
      fi
      ;;
  esac
done

as_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi; }
missing=()
command -v openssl > /dev/null || missing+=(openssl)
command -v jq > /dev/null || missing+=(jq)
command -v curl > /dev/null || missing+=(curl ca-certificates)
if [ "${#missing[@]}" -gt 0 ]; then
  as_root apt-get update
  as_root apt-get install -y --no-install-recommends "${missing[@]}"
fi
if [ "$(uname -m)" != x86_64 ]; then
  echo "::error::the pinned Java runtime is for x86-64 Linux, not $(uname -m)"
  exit 1
fi

# fetch <url> <sha256> <file>: download, then verify before anything is used.
fetch() {
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 \
    --output "$3" "$1"
  echo "$2  $3" | sha256sum --check --strict -
}

# The tools, once per job: a second call (the installer script, after the programs) reuses them.
tools="${RUNNER_TEMP:-/tmp}/fire-signing-tools"
ready="$tools/ready-jsign-$JSIGN_VERSION-jre-$JRE_VERSION-osslsigncode-$OSSLSIGNCODE_VERSION"
if [ ! -f "$ready" ]; then
  rm -rf "$tools"
  mkdir -p "$tools/jre" "$tools/osslsigncode"
  # Temurin names its release `jdk-<version>` and its file with `_` for the `+` of the version.
  jre_major="${JRE_VERSION%%[.+]*}"
  jre_tag="jdk-${JRE_VERSION}"
  jre_file="OpenJDK${jre_major}U-jre_x64_linux_hotspot_${JRE_VERSION//+/_}.tar.gz"
  fetch "https://github.com/adoptium/temurin${jre_major}-binaries/releases/download/${jre_tag//+/%2B}/${jre_file}" \
    "$JRE_SHA256" "$tools/jre.tar.gz"
  tar -xzf "$tools/jre.tar.gz" -C "$tools/jre"
  rm -f "$tools/jre.tar.gz"
  fetch "https://github.com/ebourg/jsign/releases/download/${JSIGN_VERSION}/jsign-${JSIGN_VERSION}.jar" \
    "$JSIGN_SHA256" "$tools/jsign.jar"
  fetch "https://github.com/mtrojnar/osslsigncode/releases/download/${OSSLSIGNCODE_VERSION}/osslsigncode-${OSSLSIGNCODE_VERSION}-linux-amd64.tar.gz" \
    "$OSSLSIGNCODE_SHA256" "$tools/osslsigncode.tar.gz"
  tar -xzf "$tools/osslsigncode.tar.gz" -C "$tools/osslsigncode"
  rm -f "$tools/osslsigncode.tar.gz"
  touch "$ready"
fi
java="$(find "$tools/jre" -maxdepth 3 -type f -path '*/bin/java' | sed -n 1p)"
osslsigncode="$(find "$tools/osslsigncode" -maxdepth 2 -type f -name osslsigncode | sed -n 1p)"
test -x "$java" && test -x "$osslsigncode"
jsign=("$java" -jar "$tools/jsign.jar")
"$java" -version 2>&1 | sed -n 1p
"${jsign[@]}" --version 2>&1 | sed -n 1p
"$osslsigncode" --version 2>&1 | sed -n 1p

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
chmod 700 "$work"

# verify <file> <trusted certificates> [publisher]: osslsigncode's verdict; with a publisher, also the
# signer's common name and a timestamp that verifies. Prints one line for the file, or, when it does
# not hold, everything osslsigncode said and why. osslsigncode reads the revocation lists the
# certificates name over the network, so a refusal is asked again twice before it counts.
verify() {
  local file="$1" ca="$2" publisher="${3:-}" out subject issuer fields cn stamp attempt
  local options=(verify -CAfile "$ca")
  if [ -n "$publisher" ]; then
    options+=(-TSA-CAfile "$ca")
  fi
  for attempt in 1 2 3; do
    if out="$("$osslsigncode" "${options[@]}" -in "$file" 2>&1)"; then
      break
    fi
    if [ "$attempt" = 3 ]; then
      printf '%s\n' "$out"
      echo "::error::$file: its signature does not verify"
      return 1
    fi
    sleep 10
  done
  if ! grep -q '^Signature verification: ok' <<< "$out"; then
    printf '%s\n' "$out"
    echo "::error::$file: osslsigncode did not say the signature verifies"
    return 1
  fi
  subject="$(sed -n "/^Signer's certificate:/,/Subject:/s/^[[:space:]]*Subject: //p" <<< "$out" | sed -n 1p)"
  issuer="$(sed -n "/^Signer's certificate:/,/Issuer *:/s/^[[:space:]]*Issuer *: //p" <<< "$out" | sed -n 1p)"
  if [ -z "$publisher" ]; then
    echo "signature ok; signer $subject"
    return 0
  fi
  # The subject as RFC 2253 writes it (CN=...,O=...) or as older versions did (/C=.../CN=...).
  fields="${subject//,/$'\n'}"
  fields="${fields//\//$'\n'}"
  cn="$(sed -n 's/^[[:space:]]*CN[[:space:]]*=[[:space:]]*//p' <<< "$fields" | sed -n 1p)"
  if [ "$cn" != "$publisher" ]; then
    printf '%s\n' "$out"
    echo "::error::$file: signed by '$cn', not '$publisher'"
    return 1
  fi
  if ! grep -q '^Timestamp Server Signature verification: ok' <<< "$out"; then
    printf '%s\n' "$out"
    echo "::error::$file: no timestamp that verifies"
    return 1
  fi
  stamp="$(sed -n 's/^[[:space:]]*Timestamp time: //p' <<< "$out" | sed -n 1p)"
  echo "$file: signature ok; signer $subject; issuer $issuer; timestamp $stamp, verified"
}

if [ "$mode" = check ]; then
  # A certificate made here, for code signing, thrown away at the end.
  openssl req -x509 -newkey rsa:3072 -nodes -days 1 -subj "/CN=Ever Fire build check" \
    -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=codeSigning" \
    -keyout "$work/key.pem" -out "$work/cert.pem" 2> /dev/null
  index=0
  for file in "$@"; do
    index=$((index + 1))
    copy="$work/$index-$(basename "$file")"
    cp "$file" "$copy"
    "${jsign[@]}" --keyfile "$work/key.pem" --certfile "$work/cert.pem" --alg SHA-256 \
      --name "Ever Fire" --replace --quiet "$copy"
    verdict="$(verify "$copy" "$work/cert.pem")" || {
      printf '%s\n' "$verdict"
      echo "::error::$file signed with the job's certificate does not verify"
      exit 1
    }
    echo "$file: the signing path holds ($verdict; jsign with a certificate made in this job)"
  done
  exit 0
fi

# sign: the root the publisher's certificate and the timestamp chain to.
fetch "https://www.microsoft.com/pkiops/certs/Microsoft%20Identity%20Verification%20Root%20Certificate%20Authority%202020.crt" \
  "$SIGNING_ROOT_SHA256" "$work/root.crt"
openssl x509 -inform DER -in "$work/root.crt" -out "$work/root.pem"
openssl x509 -in "$work/root.pem" -noout -subject

# The access token: the form is built from the environment by jq and sent on curl's standard input, so
# the client secret is never an argument of a process. The answer goes to a file only this job reads.
umask 077
status="$(
  jq -rn '"grant_type=client_credentials&client_id=\(env.AZURE_CLIENT_ID | @uri)&client_secret=\(env.AZURE_CLIENT_SECRET | @uri)&scope=\("https://codesigning.azure.net/.default" | @uri)"' |
    curl --proto '=https' --tlsv1.2 --silent --show-error --retry 3 --max-time 60 \
      --header 'Content-Type: application/x-www-form-urlencoded' --data-binary @- \
      --output "$work/token.json" --write-out '%{http_code}' \
      "https://login.microsoftonline.com/${AZURE_TENANT_ID}/oauth2/v2.0/token"
)" || status="curl failed"
if [ "$status" != 200 ]; then
  # Only the error's name and codes: never the request, never the answer as a whole.
  reason="$(jq -r '"\(.error // "no error named"), codes \(.error_codes // [] | map(tostring) | join(","))"' "$work/token.json" 2> /dev/null || echo "no answer")"
  rm -f "$work/token.json"
  echo "::error::the access token for signing was refused ($status: $reason)"
  exit 1
fi
token="$(jq -r '.access_token // empty' "$work/token.json")"
rm -f "$work/token.json"
if [ -z "$token" ]; then
  echo "::error::the token endpoint answered without an access token"
  exit 1
fi
echo "::add-mask::$token"

endpoint="${WINDOWS_SIGNING_ENDPOINT#https://}"
endpoint="${endpoint%/}"
echo "signing $# file(s) as $WINDOWS_SIGNING_ACCOUNT/$WINDOWS_SIGNING_PROFILE at $endpoint, timestamp $WINDOWS_SIGNING_TIMESTAMP_URL"
FIRE_SIGNING_TOKEN="$token" "${jsign[@]}" \
  --storetype TRUSTEDSIGNING \
  --keystore "$endpoint" \
  --storepass env:FIRE_SIGNING_TOKEN \
  --alias "$WINDOWS_SIGNING_ACCOUNT/$WINDOWS_SIGNING_PROFILE" \
  --alg SHA-256 \
  --tsaurl "$WINDOWS_SIGNING_TIMESTAMP_URL" --tsmode RFC3161 --tsretries 3 --tsretrywait 10 \
  --name "Ever Fire" \
  --replace \
  "$@"
unset token

failed=0
for file in "$@"; do
  verify "$file" "$work/root.pem" "$WINDOWS_SIGNING_PUBLISHER" || failed=1
done
if [ "$failed" != 0 ]; then
  echo "::error::a file meant to be signed is not signed by $WINDOWS_SIGNING_PUBLISHER (above)"
  exit 1
fi
sha256sum "$@"
