#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-$(uname -m)}" in
  arm64|aarch64) arch=arm64; cpu=arm64; target=aarch64-apple-darwin ;;
  x64|x86_64) arch=x64; cpu=x86_64; target=x86_64-apple-darwin ;;
  *) echo 'Usage: bash build-macos.sh [arm64|x64]' >&2; exit 2 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=14.0
version=$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)
cargo build --locked --release -p fourdm --bin 4dm --target "$target"
out="$PWD/dist-macos"
mkdir -p "$out"
work=$(mktemp -d "$out/.stage.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
app="$work/volume/4dm.app"
mkdir -p "$app/Contents/"{MacOS,Resources}
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/4dm" "$app/Contents/MacOS/"
sed "s/@VERSION@/$version/g" installer/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp LICENSE LICENSE-LUCIDE native-audio/LICENSE-AUDIO "$app/Contents/Resources/"
# Reuse the PNG representations already in the desktop icon.
python3 - "$app/Contents/Resources/4dm.icns" <<'PY'
import struct, sys
from pathlib import Path
ico = Path("assets/4dm.ico").read_bytes()
icons = bytearray()
for i in range(struct.unpack_from("<H", ico, 4)[0]):
    pos = 6 + 16 * i
    kind = {0: b"ic08", 128: b"ic07"}.get(ico[pos])
    if kind:
        size, offset = struct.unpack_from("<II", ico, pos + 8)
        png = ico[offset:offset+size]
        assert png.startswith(b"\x89PNG")
        icons += struct.pack(">4sI", kind, size + 8) + png
assert icons
Path(sys.argv[1]).write_bytes(struct.pack(">4sI", b"icns", len(icons) + 8) + icons)
PY
codesign --force --sign "${MACOS_SIGN_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
ln -s /Applications "$work/volume/Applications"
dmg="4dm-macOS-$arch.dmg"
hdiutil create -ov -format UDZO -volname 4dm -srcfolder "$work/volume" "$out/$dmg"
hdiutil verify "$out/$dmg"
# Validate the actual download, including the executable and privacy keys.
(
  mount="$work/mounted"
  mkdir "$mount"
  hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$out/$dmg"
  trap 'hdiutil detach "$mount"' EXIT
  bundle="$mount/4dm.app"
  plist="$bundle/Contents/Info.plist"
  binary="$bundle/Contents/MacOS/4dm"
  test -x "$binary"
  test "$(readlink "$mount/Applications")" = /Applications
  test "$(lipo -archs "$binary")" = "$cpu"
  for field in CFBundleVersion CFBundleShortVersionString; do
    test "$(plutil -extract "$field" raw "$plist")" = "$version"
  done
  for field in NSMicrophoneUsageDescription NSLocalNetworkUsageDescription NSScreenCaptureUsageDescription; do
    test -n "$(plutil -extract "$field" raw "$plist")"
  done
  codesign --verify --strict --verbose=2 "$bundle"
  echo "Verified 4dm $version ($(lipo -archs "$binary")) inside $dmg"
)
(cd "$out" && shasum -a 256 "$dmg" > "$dmg.sha256")
