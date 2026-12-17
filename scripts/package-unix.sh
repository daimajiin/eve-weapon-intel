#!/usr/bin/env bash
# Package the release binaries built by Cargo. No compilation or installation.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
if [[ $# != 2 ]]; then
    echo "Usage: $0 <target-triple> <version>" >&2
    exit 2
fi
target="$1"
version="$2"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Expected a stable version such as 0.6.1." >&2
    exit 2
fi

case "$target" in
    x86_64-unknown-linux-gnu) platform=linux-x86_64 ;;
    aarch64-apple-darwin) platform=macos-arm64 ;;
    *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac

name="eve-weapon-intel-v${version}-${platform}"
bin_dir="target/${target}/release"
dist_dir="$PWD/dist"
mkdir -p "$dist_dir"
work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT
stage="$work_dir/$name"
mkdir -p "$stage"
cp README.md LICENSE "$stage/"
install -m 755 "$bin_dir/eve-log-parser-cli" "$stage/eve-log-parser-cli"

if [[ "$platform" == "macos-arm64" ]]; then
    app="$stage/EVE Weapon Intel.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    install -m 755 "$bin_dir/eve-log-parser" "$app/Contents/MacOS/eve-weapon-intel"
    sed "s/__VERSION__/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
    cp LICENSE "$app/Contents/Resources/LICENSE"
    install -m 644 assets/eve-weapon-intel.icns "$app/Contents/Resources/eve-weapon-intel.icns"
    plutil -lint "$app/Contents/Info.plist"

    # Fail the build rather than accidentally publishing an Intel macOS binary.
    for binary in "$app/Contents/MacOS/eve-weapon-intel" "$stage/eve-log-parser-cli"; do
        [[ "$(lipo -archs "$binary")" == "arm64" ]]
    done
    # Ad-hoc signing only. A Developer ID and notarization are separate steps.
    codesign --force --sign - "$stage/eve-log-parser-cli"
    codesign --force --sign - "$app"
    codesign --verify --strict "$stage/eve-log-parser-cli"
    codesign --verify --strict "$app"
    archive="$dist_dir/$name.zip"
    rm -f "$archive"
    ditto -c -k --keepParent "$stage" "$archive"
else
    install -m 755 "$bin_dir/eve-log-parser" "$stage/eve-weapon-intel"
    install -m 644 assets/eve-weapon-intel.png "$stage/eve-weapon-intel.png"
    install -m 644 packaging/linux/eve-weapon-intel.desktop "$stage/eve-weapon-intel.desktop"
    install -m 755 packaging/linux/install-desktop.sh "$stage/install-desktop.sh"
    archive="$dist_dir/$name.tar.gz"
    tar -C "$work_dir" -czf "$archive" "$name"
fi
echo "Created $archive"
