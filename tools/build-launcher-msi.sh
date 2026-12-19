#!/usr/bin/env bash
# Build the PlayBox Launcher MSI into target/msi/.
#
# Requirements: Rust toolchain, WiX Toolset v6 (`dotnet tool install --global wix`),
# the WiX UI extension:
#   wix extension add -g WixToolset.UI.wixext/6.0.2
# and signtool.exe (Windows SDK). The launcher exe is signed before WiX
# packages it, and the MSI is signed after the build, both through
# tools/sign-artifact.sh with SHA-256 and an RFC 3161 timestamp.
#
# The signing certificate is the self-signed CN=PlayBox code-signing cert in
# the current user's Personal store. Create and trust it once with:
#   ./tools/create-self-signed-cert.sh
# On a PC without that certificate (or without trusting it) signing fails; set
# PLAYBOX_SKIP_SIGN=1 to build unsigned artifacts instead.
set -euo pipefail
cd "$(dirname "$0")/.."

DEFAULT_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/tombox-launcher/Cargo.toml | head -1)"
VERSION="${1:-$DEFAULT_VERSION}"
EXE="target/release/playbox-launcher.exe"
OUT="target/msi/PlayBoxLauncher-${VERSION}-x64.msi"

cargo build --release -p tombox-launcher --locked

# Sign the launcher exe before WiX packages it into the MSI.
./tools/sign-artifact.sh "$EXE"

# WiX needs Windows-style paths for SourceFile attributes.
ROOT_WIN="$(pwd -W 2>/dev/null || pwd)"
mkdir -p target/msi
wix build -arch x64 -pdbtype none -ext WixToolset.UI.wixext installer/PlayBoxLauncher.wxs \
  -d Version="$VERSION" \
  -d LauncherExe="$ROOT_WIN/$EXE" \
  -d NoticeRtf="$ROOT_WIN/installer/notice.rtf" \
  -o "$OUT"

# Sign the MSI itself.
./tools/sign-artifact.sh "$OUT"

echo "Built $OUT"
