#!/usr/bin/env bash
# Create the local code-signing identity Dunebot builds use.
#
# Why: macOS TCC stores a permission against the app's *designated requirement*. An ad-hoc
# signature's requirement is a cdhash, so every rebuild looks like a different app and the owner
# has to remove the stale entry and grant Accessibility, Screen Recording, Input Monitoring and
# Automation again after each update. Signed with a stable local certificate, the requirement is
# `identifier "…" and certificate root = H"…"` and every rebuild satisfies it: grant once, keep it
# until the app is uninstalled.
#
# Run once per Mac. Idempotent. No Apple account and no notarisation — Gatekeeper still asks once
# per downloaded build, which is the price the owner already accepted.
set -euo pipefail

NAME="${DUNE_CODESIGN_IDENTITY:-Dunebot Local Code Signing}"
KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"

if security find-identity -p codesigning | grep -qF "$NAME"; then
  echo "identity already present: $NAME"
  exit 0
fi

W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
# LibreSSL's pkcs12 must emit the legacy PBE/MAC algorithms macOS still reads; the default export
# fails at import with "MAC verification failed during PKCS12 import".
openssl req -x509 -newkey rsa:2048 -sha256 -days 3650 -nodes \
  -keyout "$W/key.pem" -out "$W/cert.pem" \
  -subj "/CN=${NAME}/O=Dunebot" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=critical,codeSigning" \
  -addext "basicConstraints=critical,CA:false" >/dev/null 2>&1
openssl pkcs12 -export -macalg sha1 -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES \
  -inkey "$W/key.pem" -in "$W/cert.pem" -out "$W/id.p12" -passout pass:dunebot-local >/dev/null
# -A lets a local process use the key without a keychain prompt, which is what makes unattended
# builds work from the host. The key itself stays in the login keychain.
security import "$W/id.p12" -k "$KEYCHAIN" -P dunebot-local -A >/dev/null
security find-identity -p codesigning "$KEYCHAIN" | grep -F "$NAME" || {
  echo "import reported success but no '$NAME' identity is listed" >&2
  exit 1
}
echo "created: $NAME"
