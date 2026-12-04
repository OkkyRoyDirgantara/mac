#!/usr/bin/env bash
# Builds the macOS app in dist/:
#   MultiAccountClaude_<version>_<arch>.dmg   ("Multi Account Claude.app": mca-app GUI + mca CLI)
#   SHA256SUMS-macos.txt
#
# Usage: scripts/package-macos.sh [universal|arm64|x86_64]      (default: universal)
#
# Requires full Xcode with the Metal Toolchain: GPUI compiles its Metal shaders at build time,
# and the Command Line Tools alone have no `metal` compiler. See docs/09-release.md §8.
#
# Optional environment variables:
#   MACOS_SIGNING_IDENTITY  codesign identity, e.g. "Developer ID Application: Name (TEAMID)".
#                           Default "-" (ad-hoc): a valid signature, but Gatekeeper still asks
#                           the user to allow a downloaded copy once (Privacy & Security).
#   APPLE_CERTIFICATE, APPLE_CERTIFICATE_PASSWORD
#                           base64 .p12 of that identity, imported into a temporary keychain (CI).
#   Notarization, only with a Developer ID identity; one of:
#     APPLE_API_KEY_ID + APPLE_API_ISSUER + APPLE_API_KEY_PATH  (App Store Connect API key, .p8)
#     APPLE_ID + APPLE_PASSWORD + APPLE_TEAM_ID                 (app-specific password)
#     APPLE_KEYCHAIN_PROFILE                                    (`xcrun notarytool store-credentials`)
#   MIN_MACOS               minimum macOS version (default 13.0; GPUI's shaders need 12.0+).
#
# Used locally and by .github/workflows/release.yml. Bash 3.2 compatible (macOS /bin/bash).
set -euo pipefail
cd "$(dirname "$0")/.."

PRODUCT="Multi Account Claude"
ARCH="${1:-universal}"
MIN_MACOS="${MIN_MACOS:-13.0}"
IDENTITY="${MACOS_SIGNING_IDENTITY:-}"
[ -n "$IDENTITY" ] || IDENTITY="-"

die() {
  echo "error: $*" >&2
  exit 1
}
step() { echo "==> $*"; }

VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$VERSION" ] || die "version not found in Cargo.toml"

case "$ARCH" in
  universal) TARGETS="aarch64-apple-darwin x86_64-apple-darwin" ;;
  arm64) TARGETS="aarch64-apple-darwin" ;;
  x86_64) TARGETS="x86_64-apple-darwin" ;;
  *) die "unknown architecture '$ARCH' (universal | arm64 | x86_64)" ;;
esac

xcrun -f metal >/dev/null 2>&1 || die "Metal compiler not found. Install Xcode, select it \
(sudo xcode-select -s /Applications/Xcode.app, or export \
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer), then run \
'xcodebuild -downloadComponent MetalToolchain'."

# --- Build -------------------------------------------------------------------------------
installed=$(rustup target list --installed)
for t in $TARGETS; do
  echo "$installed" | grep -qx "$t" || rustup target add "$t"
done

export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"
for t in $TARGETS; do
  step "Building mca-app + mca for $t (macOS $MIN_MACOS+)"
  cargo build --release --locked -p mca-app -p mca-cli --target "$t"
done

# --- App bundle --------------------------------------------------------------------------
WORK="target/macos-package"
STAGE="$WORK/stage"
APP="$STAGE/$PRODUCT.app"
rm -rf "$WORK"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" dist

step "Assembling $PRODUCT.app ($ARCH)"
for bin in mca-app mca; do
  inputs=""
  for t in $TARGETS; do inputs="$inputs target/$t/release/$bin"; done
  # shellcheck disable=SC2086 # target paths contain no spaces
  lipo -create $inputs -output "$APP/Contents/MacOS/$bin"
done

sed -e "s/@VERSION@/$VERSION/g" -e "s/@MIN_MACOS@/$MIN_MACOS/g" \
  packaging/macos/Info.plist >"$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' >"$APP/Contents/PkgInfo"

ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z "$s" "$s" assets/icons/app-1024.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z "$d" "$d" assets/icons/app-1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

# --- Signing -----------------------------------------------------------------------------
KEYCHAIN=""
OLD_KEYCHAINS=()
cleanup() {
  if [ -n "$KEYCHAIN" ]; then
    security list-keychains -d user -s "${OLD_KEYCHAINS[@]}" || true
    security delete-keychain "$KEYCHAIN" || true
  fi
}
trap cleanup EXIT

if [ -n "${APPLE_CERTIFICATE:-}" ]; then
  [ "$IDENTITY" != "-" ] || die "APPLE_CERTIFICATE is set but MACOS_SIGNING_IDENTITY is not"
  step "Importing the signing certificate into a temporary keychain"
  while IFS= read -r line; do
    line="${line#"${line%%[![:space:]]*}"}"
    line="${line#\"}"
    OLD_KEYCHAINS+=("${line%\"}")
  done < <(security list-keychains -d user)
  KEYCHAIN="$PWD/$WORK/signing.keychain-db"
  kc_pass=$(uuidgen)
  security create-keychain -p "$kc_pass" "$KEYCHAIN"
  security set-keychain-settings -lut 3600 "$KEYCHAIN"
  security unlock-keychain -p "$kc_pass" "$KEYCHAIN"
  printf '%s' "$APPLE_CERTIFICATE" | base64 --decode >"$WORK/cert.p12"
  security import "$WORK/cert.p12" -k "$KEYCHAIN" -P "${APPLE_CERTIFICATE_PASSWORD:-}" \
    -T /usr/bin/codesign >/dev/null
  rm -f "$WORK/cert.p12"
  security set-key-partition-list -S apple-tool:,apple: -s -k "$kc_pass" "$KEYCHAIN" >/dev/null
  security list-keychains -d user -s "$KEYCHAIN" "${OLD_KEYCHAINS[@]}"
fi

# Hardened runtime is required for notarization. No entitlements are needed: quitting Claude
# through NSRunningApplication.terminate() works under the hardened runtime as is.
sign() {
  if [ "$IDENTITY" = "-" ]; then
    codesign --force --sign - --options runtime "$1"
  else
    codesign --force --sign "$IDENTITY" --options runtime --timestamp "$1"
  fi
}

if [ "$IDENTITY" = "-" ]; then
  step "Signing ad-hoc (set MACOS_SIGNING_IDENTITY for a Developer ID signature)"
else
  step "Signing with \"$IDENTITY\""
fi
# Inside out: the nested CLI first, then the bundle (seals the main binary, Info.plist and
# resources).
xattr -cr "$APP"
sign "$APP/Contents/MacOS/mca"
sign "$APP"
codesign --verify --deep --strict "$APP"

# --- Notarization ------------------------------------------------------------------------
NOTARY=()
if [ -n "${APPLE_API_KEY_ID:-}" ] && [ -n "${APPLE_API_ISSUER:-}" ] && [ -n "${APPLE_API_KEY_PATH:-}" ]; then
  NOTARY=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER")
elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
  NOTARY=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
elif [ -n "${APPLE_KEYCHAIN_PROFILE:-}" ]; then
  NOTARY=(--keychain-profile "$APPLE_KEYCHAIN_PROFILE")
fi
NOTARIZE=0
if [ "$IDENTITY" != "-" ] && [ "${#NOTARY[@]}" -gt 0 ]; then
  NOTARIZE=1
elif [ "$IDENTITY" != "-" ]; then
  echo "warning: no notarization credentials; the app is signed but not notarized" >&2
fi

notarize() {
  local file="$1" out="$WORK/notary.json" status id
  step "Notarizing $(basename "$file") (this takes a few minutes)"
  xcrun notarytool submit "$file" --wait --output-format json "${NOTARY[@]}" >"$out" || true
  status=$(plutil -extract status raw -o - "$out" 2>/dev/null || echo "?")
  if [ "$status" != "Accepted" ]; then
    id=$(plutil -extract id raw -o - "$out" 2>/dev/null || echo "")
    cat "$out" >&2
    [ -z "$id" ] || xcrun notarytool log "$id" "${NOTARY[@]}" >&2 || true
    die "notarization failed (status: $status)"
  fi
}

if [ "$NOTARIZE" = 1 ]; then
  ditto -c -k --keepParent "$APP" "$WORK/app.zip"
  notarize "$WORK/app.zip"
  xcrun stapler staple "$APP"
fi

# --- DMG ---------------------------------------------------------------------------------
DMG_NAME="MultiAccountClaude_${VERSION}_${ARCH}.dmg"
DMG="dist/$DMG_NAME"
step "Creating $DMG"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
# hdiutil sometimes fails with "Resource busy" on CI runners; retry a few times.
for attempt in 1 2 3 4 5; do
  if hdiutil create -volname "$PRODUCT" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null; then
    break
  fi
  [ "$attempt" -lt 5 ] || die "hdiutil create failed"
  echo "hdiutil create failed (attempt $attempt), retrying" >&2
  sleep $((attempt * 5))
done
if [ "$IDENTITY" != "-" ]; then
  codesign --force --sign "$IDENTITY" --timestamp "$DMG"
fi
if [ "$NOTARIZE" = 1 ]; then
  notarize "$DMG"
  xcrun stapler staple "$DMG"
fi

(cd dist && shasum -a 256 "$DMG_NAME" >SHA256SUMS-macos.txt)

echo
echo "DMG       : $DMG"
echo "Arch      : $(lipo -archs "$APP/Contents/MacOS/mca-app")"
echo "SHA-256   : $(cut -d ' ' -f 1 dist/SHA256SUMS-macos.txt)"
if [ "$NOTARIZE" = 1 ]; then
  echo "Gatekeeper: $(spctl --assess --type execute "$APP" 2>&1 && echo accepted)"
elif [ "$IDENTITY" = "-" ]; then
  echo "Signature : ad-hoc (users allow the app once in System Settings > Privacy & Security)"
else
  echo "Signature : $IDENTITY (not notarized)"
fi
