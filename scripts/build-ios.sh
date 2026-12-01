#!/usr/bin/env bash
# Build Eleonora for iPhone and iPad, signed for the App Store, and optionally send it to
# App Store Connect (TestFlight first, then review). The iOS counterpart of build-mac.sh.
#
#   bash scripts/build-ios.sh            builds dist/Eleonora-<version>-ios.ipa
#   bash scripts/build-ios.sh --upload   also checks it with Apple and uploads it
#
# Needs, once per Mac (BUILDING.md § iOS):
#   - Xcode with the iOS platform, Rust's aarch64-apple-ios target, tauri-cli, XcodeGen
#   - an "Apple Distribution: Planet Networks, Inc. (TEAMID1234)" signing identity, and Apple's
#     WWDR G3 intermediate certificate in the keychain (else Xcode calls it "not valid")
#   - an App Store Connect API key (Users and Access ▸ Integrations ▸ Team Keys, role Admin: an App
#     Manager key can upload but can't make the App Store provisioning profile):
#     its .p8 file in ~/.appstoreconnect/private_keys/AuthKey_<KEY ID>.p8, and its key ID and issuer
#     ID in ~/.appstoreconnect/eleonora.env as APPLE_API_KEY=… and APPLE_API_ISSUER=… (not in the
#     project). Xcode uses it to make the provisioning profiles, altool to upload.
# The bundle ID net.planet.eleonora must be registered for team TEAMID1234, and the app must
# exist in App Store Connect before the first upload.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
upload=0
for arg in "$@"; do
  case "$arg" in
    --upload) upload=1 ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

version="$(sed -n 's/^ *"version": *"\(.*\)",*$/\1/p' "$root/crates/eleonora-app/tauri.conf.json" | head -1)"
# App Store Connect wants a build number that only goes up: the number of commits does
build="$(git -C "$root" rev-list --count HEAD)"
apple="$root/crates/eleonora-app/gen/apple"
echo "Eleonora $version (build $build) for iOS"

# step 1 of 4: what signing needs
echo "Step 1 of 4: checking signing"
if ! security find-identity -v -p codesigning | grep -q "Apple Distribution: Planet Networks"; then
  echo "No valid \"Apple Distribution: Planet Networks\" signing identity on this Mac." >&2
  echo "Make one in Xcode ▸ Settings ▸ Accounts ▸ Manage Certificates (and add Apple's WWDR G3" >&2
  echo "intermediate certificate to the keychain if Xcode lists it as not valid)." >&2
  exit 1
fi
env_file="$HOME/.appstoreconnect/eleonora.env"
if [ -f "$env_file" ]; then
  set -a; . "$env_file"; set +a
fi
if [ -n "${APPLE_API_KEY:-}" ]; then
  export APPLE_API_KEY_PATH="${APPLE_API_KEY_PATH:-$HOME/.appstoreconnect/private_keys/AuthKey_$APPLE_API_KEY.p8}"
  [ -f "$APPLE_API_KEY_PATH" ] || { echo "The API key file isn't at $APPLE_API_KEY_PATH" >&2; exit 1; }
elif [ "$upload" = 1 ]; then
  echo "Uploading needs an App Store Connect API key: see the top of this script." >&2
  exit 1
fi

# step 2 of 4: the version in the Xcode project (Tauri writes Info.plist; project.yml for XcodeGen)
echo "Step 2 of 4: version $version in the Xcode project"
plist="$apple/eleonora-app_iOS/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" -c "Set :CFBundleVersion $version" "$plist"
sed -i '' "s/^        CFBundleShortVersionString: .*/        CFBundleShortVersionString: $version/; s/^        CFBundleVersion: .*/        CFBundleVersion: \"$version\"/" "$apple/project.yml"

# step 3 of 4: build, archive, and export for the App Store
echo "Step 3 of 4: building and signing (several minutes)"
rm -rf "$apple/build/arm64"
(cd "$root/crates/eleonora-app" && cargo tauri ios build --ci --target aarch64 \
  --export-method app-store-connect --build-number "$build")
ipa="$(ls -t "$apple"/build/arm64/*.ipa 2>/dev/null | head -1)"
[ -n "$ipa" ] || { echo "The build made no .ipa (look above for Xcode's error)." >&2; exit 1; }
mkdir -p "$root/dist"
out="$root/dist/Eleonora-$version-ios.ipa"
cp "$ipa" "$out"
echo "$out ($(du -h "$out" | cut -f1))"

# step 4 of 4: Apple's check, then the upload
if [ "$upload" = 0 ]; then
  echo "Step 4 of 4: not uploaded (add --upload to send it to App Store Connect)"
  exit 0
fi
echo "Step 4 of 4: Apple checks the app, then it's uploaded"
xcrun altool --validate-app -f "$out" -t ios --apiKey "$APPLE_API_KEY" --apiIssuer "$APPLE_API_ISSUER"
xcrun altool --upload-app -f "$out" -t ios --apiKey "$APPLE_API_KEY" --apiIssuer "$APPLE_API_ISSUER"
echo "Uploaded. It shows in App Store Connect ▸ TestFlight once Apple has processed it (often 10 to 30 minutes)."
