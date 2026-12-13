#!/usr/bin/env bash
# Builds the six release archives on a Mac, with no CI:
#   macOS arm64 and x86_64 (native), Linux x86_64 and arm64 (cargo-zigbuild), Windows x86_64 and arm64 (cargo-xwin).
#
# Needs: rustup, zig, cargo-zigbuild, cargo-xwin (see the README, "Release builds").
#   brew install zig
#   cargo install --locked cargo-zigbuild cargo-xwin
#
# Usage: scripts/release.sh [version]      (default: the workspace version in Cargo.toml)
# Output: dist/pcbcraft-<version>-<target>.{tar.gz,zip} and dist/SHA256SUMS.txt
#
# Each target is built, packed and then cleaned (cargo clean --target), so the disk never holds more than one
# target's build (about 1 GB). At the end the host build scripts are cleaned too.
set -euo pipefail

cd "$(dirname "$0")/.."
VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
# Oldest glibc the Linux builds run on (2.31: Ubuntu 20.04, Debian 11 and later).
GLIBC="${GLIBC:-2.31}"
DIST="dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

TARGETS=(
  aarch64-apple-darwin
  x86_64-apple-darwin
  aarch64-unknown-linux-gnu
  x86_64-unknown-linux-gnu
  aarch64-pc-windows-msvc
  x86_64-pc-windows-msvc
)
if [[ -n "${ONLY:-}" ]]; then
  read -r -a TARGETS <<<"$ONLY"
fi

rm -rf "$DIST"
mkdir -p "$DIST"
rustup target add "${TARGETS[@]}" >/dev/null

mac_bundle() {
  local bin="$1" app="$2"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$bin" "$app/Contents/MacOS/pcbcraft"
  chmod +x "$app/Contents/MacOS/pcbcraft"
  cp crates/pcbcraft-ui/assets/pcbcraft.icns "$app/Contents/Resources/pcbcraft.icns"
  cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>PCBCraft</string>
    <key>CFBundleDisplayName</key>
    <string>PCBCraft</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.pcbcraft</string>
    <key>CFBundleExecutable</key>
    <string>pcbcraft</string>
    <key>CFBundleIconFile</key>
    <string>pcbcraft</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF
  # An ad-hoc signature, so Apple Silicon runs the bundle once the quarantine flag is removed.
  codesign --force --deep --sign - "$app" >/dev/null 2>&1 || true
}

for target in "${TARGETS[@]}"; do
  echo "==> $target"
  name="pcbcraft-${VERSION}-${target}"
  stage="$STAGE/$target"
  mkdir -p "$stage"
  case "$target" in
    *-apple-darwin)
      cargo build --release --locked --target "$target" --bin pcbcraft
      mac_bundle "target/$target/release/pcbcraft" "$stage/PCBCraft.app"
      cp LICENSE README.md "$stage/"
      tar -czf "$DIST/$name.tar.gz" -C "$stage" PCBCraft.app LICENSE README.md
      ;;
    *-linux-gnu)
      cargo zigbuild --release --locked --target "$target.$GLIBC" --bin pcbcraft
      cp "target/$target/release/pcbcraft" LICENSE README.md "$stage/"
      tar -czf "$DIST/$name.tar.gz" -C "$stage" pcbcraft LICENSE README.md
      ;;
    *-windows-msvc)
      cargo xwin build --release --locked --target "$target" --bin pcbcraft
      cp "target/$target/release/pcbcraft.exe" LICENSE README.md "$stage/"
      (cd "$stage" && zip -q -X "$OLDPWD/$DIST/$name.zip" pcbcraft.exe LICENSE README.md)
      ;;
    *)
      echo "unknown target $target" >&2
      exit 1
      ;;
  esac
  rm -rf "target/$target"
done

# Host build scripts and proc macros of the release builds.
rm -rf target/release

(cd "$DIST" && shopt -s nullglob && shasum -a 256 -- *.tar.gz *.zip >SHA256SUMS.txt)
echo "==> done"
ls -l "$DIST"
