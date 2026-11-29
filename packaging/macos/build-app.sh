#!/usr/bin/env bash
# Builds featherplay's macOS app bundle from the release binary, for this Mac's architecture
# (`uname -m`: arm64, or x86_64), and a zip of it:
#   target/macos/featherplay.app            the bundle: Contents/MacOS/featherplay, its
#                                           Info.plist and its icon
#   target/macos/featherplay-macos-<arch>.zip  the bundle, zipped as Finder does (ditto): the
#                                           file a macOS release would carry, which the app
#                                           updates itself from (crates/controller/src/updates/install.rs)
#
# Experimental, like the macOS build itself. The bundle is signed with SIGN_IDENTITY when it's
# set, else with this Mac's Apple Development identity when Xcode has made one, else ad hoc
# (codesign -s -). An identity keeps the app the same program to the keychain from one build
# to the next, so the saved sign-in stays readable; an ad hoc signature is new with each
# build, and macOS asks for the login password again. Either way it runs on the Mac that
# built it. Another Mac's Gatekeeper refuses an unsigned or
# ad-hoc-signed app from the internet: right-click > Open, or `xattr -dr
# com.apple.quarantine featherplay.app`, lets it run. A release for everyone would be
# signed with a Developer ID and notarised, which this script doesn't do.
#
# Usage: packaging/macos/build-app.sh [--skip-build]
#   --skip-build  package the binary already at target/release/featherplay
#
# Needs: Xcode's command line tools (swift, codesign, iconutil, sips, ditto); cargo
# unless --skip-build.
#
# Build keys, without --skip-build: LASTFM_API_KEY, LASTFM_API_SECRET and DISCORD_CLIENT_ID
#   in the environment, as for packaging/linux/build-linux.sh; ALLOW_NO_KEYS=1 builds without
#   them. Never printed.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

die() {
    echo "build-app: $*" >&2
    exit 1
}

[ "$(uname -s)" = Darwin ] || die "this builds the macOS bundle: run it on a Mac"

skip_build=0
for arg in "$@"; do
    case "$arg" in
        --skip-build) skip_build=1 ;;
        *) die "unknown argument: $arg" ;;
    esac
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || die "no version in Cargo.toml"
arch=$(uname -m)

if [ "$skip_build" = 0 ]; then
    if [ -z "${LASTFM_API_KEY:-}" ] || [ -z "${LASTFM_API_SECRET:-}" ] || [ -z "${DISCORD_CLIENT_ID:-}" ]; then
        [ "${ALLOW_NO_KEYS:-}" = 1 ] || die "no build keys: set them, or ALLOW_NO_KEYS=1"
        echo "build-app: building without the build keys"
    fi
    cargo build --release --locked -p featherplay
fi
bin=target/release/featherplay
[ -x "$bin" ] || die "no $bin: build it, or drop --skip-build"

out=target/macos
app="$out/featherplay.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/featherplay"

# The icon (packaging/macos/icon.svg: the Tri-vane on Apple's icon grid) at every size an
# .icns holds, drawn by AppKit with its corners transparent (render-icon.swift).
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
big="$work/icon.png"
swift packaging/macos/render-icon.swift packaging/macos/icon.svg "$big" 1024 ||
    die "couldn't draw the icon"
set_dir="$work/featherplay.iconset"
mkdir -p "$set_dir"
for px in 16 32 128 256 512; do
    sips -z "$px" "$px" "$big" --out "$set_dir/icon_${px}x${px}.png" >/dev/null
    double=$((px * 2))
    sips -z "$double" "$double" "$big" --out "$set_dir/icon_${px}x${px}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/featherplay.icns"

# The bundle id is `APP_ID` (crates/platform/src/lib.rs), as the launch agent's label is.
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>featherplay</string>
	<key>CFBundleDisplayName</key>
	<string>featherplay</string>
	<key>CFBundleIdentifier</key>
	<string>dev.candygoogy.featherplay</string>
	<key>CFBundleExecutable</key>
	<string>featherplay</string>
	<key>CFBundleIconFile</key>
	<string>featherplay</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.music</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSHumanReadableCopyright</key>
	<string>MIT licence. Not made, endorsed or supported by Google or YouTube.</string>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" >/dev/null || die "Info.plist doesn't parse"

identity=${SIGN_IDENTITY:-}
if [ -z "$identity" ]; then
    identity=$(security find-identity -v -p codesigning 2>/dev/null |
        sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) "Apple Development: .*"$/\1/p' | head -n 1)
fi
if [ -n "$identity" ]; then
    echo "build-app: signing with identity ${identity:0:8}…"
else
    identity=-
    echo "build-app: no signing identity: signing ad hoc (the keychain asks again after each build)"
fi
codesign --force --sign "$identity" --timestamp=none "$app/Contents/MacOS/featherplay"
codesign --force --sign "$identity" --timestamp=none "$app"
codesign --verify --strict "$app" || die "the bundle's signature doesn't verify"

zip="$out/featherplay-macos-$arch.zip"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"

echo "build-app: $app ($version, $arch)"
echo "build-app: $zip ($(du -h "$zip" | cut -f1))"
