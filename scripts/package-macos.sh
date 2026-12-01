#!/bin/bash
# SPDX-License-Identifier: Apache-2.0 OR AGPL-3.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[[ $(uname -s) == Darwin ]] || fail "macOS is required for app and DMG packaging."

mode=${1:-}
case "$mode" in
  local)
    export APPLE_SIGNING_IDENTITY=-
    formats=app,dmg
    ;;
  release)
    [[ ${APPLE_SIGNING_IDENTITY:-} == "Developer ID Application: "* ]] ||
      fail "Set APPLE_SIGNING_IDENTITY to the full Developer ID Application identity in your Keychain."
    identities=$(security find-identity -v -p codesigning)
    [[ "$identities" == *"\"$APPLE_SIGNING_IDENTITY\""* ]] ||
      fail "The selected Developer ID Application certificate and private key must be available in an unlocked Keychain."
    if [[ -n ${APPLE_NOTARY_PROFILE:-} ]]; then
      notary_auth=(--keychain-profile "$APPLE_NOTARY_PROFILE")
    else
      : "${APPLE_API_KEY:?Set APPLE_NOTARY_PROFILE or supply an App Store Connect team API Key ID, Issuer ID and key file}"
      : "${APPLE_API_ISSUER:?Set the App Store Connect API Issuer ID}"
      : "${APPLE_API_KEY_PATH:?Set the path to the App Store Connect private .p8 file}"
      [[ -f "$APPLE_API_KEY_PATH" && -r "$APPLE_API_KEY_PATH" ]] || fail "APPLE_API_KEY_PATH must point to a readable .p8 file."
      notary_auth=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
    fi
    xcrun --find stapler >/dev/null
    xcrun notarytool history "${notary_auth[@]}" >/dev/null
    formats=app
    ;;
  *) fail "Usage: bash scripts/package-macos.sh local|release" ;;
esac

# Tauri signs nested code and seals the bundle. Keep all notarization in
# this script so both kinds of notary credentials follow the same workflow.
unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
npm run tauri -- build --bundles "$formats" -- --locked

config=src-tauri/tauri.conf.json
product=$(plutil -extract productName raw -o - "$config")
version=$(plutil -extract version raw -o - "$config")
target=$(cd src-tauri && cargo metadata --no-deps --format-version 1 --locked |
  node -p "JSON.parse(require('fs').readFileSync(0, 'utf8')).target_directory")
bundle="$target/release/bundle"
app="$bundle/macos/$product.app"
executable=$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")
case "$(lipo -archs "$app/Contents/MacOS/$executable")" in
  arm64) arch=aarch64 ;;
  x86_64) arch=x64 ;;
  "arm64 x86_64"|"x86_64 arm64") arch=universal ;;
  *) fail "Unrecognized macOS executable architecture." ;;
esac
filename="${product}_${version}_${arch}.dmg"
work=$(mktemp -d "$bundle/.package.XXXXXX")
mount_dir="$work/mounted"
mounted=false
cleanup() {
  if [[ "$mounted" == true ]]; then hdiutil detach "$mount_dir" || return 1; fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir "$mount_dir"

notarize() {
  local archive=$1 target_to_staple=$2 receipt submit_status=0
  receipt=$(xcrun notarytool submit "$archive" "${notary_auth[@]}" --wait --output-format json) || submit_status=$?
  printf '%s\n' "$receipt"
  [[ "$submit_status" == 0 ]] || exit "$submit_status"
  [[ $(plutil -extract status raw -o - - <<< "$receipt") == Accepted ]] || fail "Apple did not accept $archive."
  xcrun stapler staple "$target_to_staple"
  xcrun stapler validate "$target_to_staple"
}

verify_app() {
  local path=$1 details
  codesign --verify --deep --strict --verbose=2 "$path"
  [[ -s "$path/Contents/_CodeSignature/CodeResources" ]] || fail "Missing signed resource envelope in $path"
  details=$(codesign --display --verbose=4 "$path" 2>&1)
  if [[ "$mode" == release ]]; then
    grep -Fxq "Authority=$APPLE_SIGNING_IDENTITY" <<< "$details" || fail "Unexpected signing identity on $path"
    grep -Eq '^CodeDirectory .*flags=.*\([^)]*runtime' <<< "$details" || fail "Missing hardened runtime on $path"
    grep -q '^Timestamp=' <<< "$details" || fail "Missing secure timestamp on $path"
  else
    grep -Fxq 'Signature=adhoc' <<< "$details" || fail "Expected an ad-hoc signature on $path"
  fi
}

verify_app "$app"
if [[ "$mode" == release ]]; then
  ditto -c -k --keepParent --sequesterRsrc "$app" "$work/app.zip"
  notarize "$work/app.zip" "$app"
  codesign --verify --deep --strict --verbose=2 "$app"
  spctl --assess --type execute --verbose=2 "$app"

  dmg="$work/$filename"
  mkdir "$work/payload"
  ditto "$app" "$work/payload/$product.app"
  ln -s /Applications "$work/payload/Applications"
  hdiutil create -fs HFS+ -format UDZO -volname "$product" -srcfolder "$work/payload" "$dmg"
  codesign --force --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$dmg"
  codesign --verify --strict --verbose=2 "$dmg"
  notarize "$dmg" "$dmg"
  codesign --verify --strict --verbose=2 "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
else
  dmg="$bundle/dmg/$filename"
fi

hdiutil verify "$dmg"
hdiutil attach -readonly -nobrowse -mountpoint "$mount_dir" "$dmg"
mounted=true
verify_app "$mount_dir/$product.app"
if [[ "$mode" == release ]]; then
  xcrun stapler validate "$mount_dir/$product.app"
  spctl --assess --type execute --verbose=2 "$mount_dir/$product.app"
fi
cmp "$app/Contents/MacOS/$executable" "$mount_dir/$product.app/Contents/MacOS/$executable"
hdiutil detach "$mount_dir"
mounted=false

if [[ "$mode" == release ]]; then
  mkdir -p "$bundle/distribution"
  mv -f "$dmg" "$bundle/distribution/$filename"
  dmg="$bundle/distribution/$filename"
fi
printf 'Verified %s macOS packages:\n%s\n%s\n' "$mode" "$app" "$dmg"
