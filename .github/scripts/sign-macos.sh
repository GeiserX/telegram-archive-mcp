#!/usr/bin/env bash
# Usage: sign-macos.sh <binary>...
#
# Signs the binaries with the Developer ID certificate and has Apple notarize
# them. A bare executable cannot carry the notarization ticket, so macOS looks
# it up online the first time the binary runs.
set -euo pipefail

missing=0
for name in MACOS_SIGN_P12 MACOS_SIGN_PASSWORD MACOS_NOTARY_ISSUER_ID MACOS_NOTARY_KEY_ID MACOS_NOTARY_KEY; do
  if [ -z "${!name:-}" ]; then
    echo "::error::secret $name is empty or not set"
    missing=1
  fi
done
[ "$missing" = 0 ]

work=$(mktemp -d)
keychain="$work/sign.keychain-db"
trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -rf "$work"' EXIT

# A keychain of its own, so the certificate goes away with the job.
password=$(openssl rand -hex 16)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings "$keychain"
security unlock-keychain -p "$password" "$keychain"
base64 -D <<< "$MACOS_SIGN_P12" > "$work/sign.p12"
security import "$work/sign.p12" -k "$keychain" -P "$MACOS_SIGN_PASSWORD" -T /usr/bin/codesign > /dev/null
security set-key-partition-list -S apple-tool:,apple: -k "$password" "$keychain" > /dev/null
# codesign builds the certificate chain from the search list.
security list-keychains -d user -s "$keychain" /Library/Keychains/System.keychain
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Developer ID Application/ { print $2; exit }')
[ -n "$identity" ] || { echo "::error::MACOS_SIGN_P12 holds no valid Developer ID Application identity"; exit 1; }

base64 -D <<< "$MACOS_NOTARY_KEY" > "$work/notary.p8"
mkdir "$work/submit"
for binary in "$@"; do
  codesign --force --options runtime --timestamp --keychain "$keychain" --sign "$identity" "$binary"
  codesign --verify --strict --verbose=2 "$binary"
  mkdir -p "$work/submit/$(dirname "$binary")"
  cp "$binary" "$work/submit/$binary"
done

ditto -c -k "$work/submit" "$work/submit.zip"
# notarytool exits 0 for a refused submission too: read its verdict.
xcrun notarytool submit "$work/submit.zip" --wait --timeout 20m --output-format json \
  --key "$work/notary.p8" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER_ID" \
  | tee "$work/verdict.json"
if [ "$(jq -r .status "$work/verdict.json")" != Accepted ]; then
  xcrun notarytool log "$(jq -r .id "$work/verdict.json")" \
    --key "$work/notary.p8" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER_ID" || true
  echo "::error::Apple did not accept the binaries"
  exit 1
fi
