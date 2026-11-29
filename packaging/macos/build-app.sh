#!/usr/bin/env bash
# Builds featherplay's macOS app bundle from the release binary, for this Mac's architecture
# (`uname -m`: arm64, or x86_64), and a zip of it:
#   target/macos/featherplay.app            the bundle: Contents/MacOS/featherplay, its
#                                           Info.plist and its icon
#   target/macos/featherplay-<arch>.zip     the bundle, zipped as Finder does (ditto)
#
# Experimental, like the macOS build itself. The bundle is signed ad hoc (codesign -s -), so
# it runs on the Mac that built it. Another Mac's Gatekeeper refuses an unsigned or
# ad-hoc-signed app from the internet: right-click > Open, or `xattr -dr
# com.apple.quarantine featherplay.app`, lets it run. A release for everyone would be
# signed with a Developer ID and notarised, which this script doesn't do.
#
# Usage: packaging/macos/build-app.sh [--skip-build]
#   --skip-build  package the binary already at target/release/featherplay
#
# Needs: Xcode's command line tools (codesign, iconutil, sips, qlmanage, ditto); cargo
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
# .icns holds, rasterised by Quick Look.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
qlmanage -t -s 1024 -o "$work" packaging/macos/icon.svg >/dev/null 2>&1 ||
    die "qlmanage couldn't draw the icon"
big="$work/icon.svg.png"
[ -f "$big" ] || die "qlmanage drew no logo"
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

codesign --force --sign - --timestamp=none "$app/Contents/MacOS/featherplay"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$app" || die "the bundle's signature doesn't verify"

zip="$out/featherplay-$arch.zip"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"

echo "build-app: $app ($version, $arch)"
echo "build-app: $zip ($(du -h "$zip" | cut -f1))"
