#!/usr/bin/env bash
# Build the PlayBox Launcher MSI into target/msi/.
#
# Requirements: Rust toolchain, WiX Toolset v6 (`dotnet tool install --global wix`)
# and the WiX UI extension:
#   wix extension add -g WixToolset.UI.wixext/6.0.2
set -euo pipefail
cd "$(dirname "$0")/.."

DEFAULT_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/tombox-launcher/Cargo.toml | head -1)"
VERSION="${1:-$DEFAULT_VERSION}"
EXE="target/release/playbox-launcher.exe"
OUT="target/msi/PlayBoxLauncher-${VERSION}-x64.msi"

cargo build --release -p tombox-launcher

# WiX needs Windows-style paths for SourceFile attributes.
ROOT_WIN="$(pwd -W 2>/dev/null || pwd)"
mkdir -p target/msi
wix build -arch x64 -pdbtype none -ext WixToolset.UI.wixext installer/PlayBoxLauncher.wxs \
  -d Version="$VERSION" \
  -d LauncherExe="$ROOT_WIN/$EXE" \
  -d NoticeRtf="$ROOT_WIN/installer/notice.rtf" \
  -o "$OUT"

echo "Built $OUT"
