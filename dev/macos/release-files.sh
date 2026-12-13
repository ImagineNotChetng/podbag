#!/bin/sh
# Build the macOS release files for Apple Silicon in target/release-files:
#   podbag-aarch64-macos              the CLI with its Linux VM guest
#   podbag-desktop-aarch64-macos.dmg  podbag.app with that CLI, installed by drag and drop
#   podbag-desktop-aarch64-macos.zip  the same app, for install.sh and the app's own updates
# Build the guest for the same CPU first (dev/macos/build-guest.sh).
# The files are ad-hoc signed, not notarized: see "Open it the first time" in README.md.
set -eu
cd "$(dirname "$0")/../.."
[ "$(uname -m)" = arm64 ] || { echo "macOS releases require Apple Silicon" >&2; exit 1; }
desktop/bundle-macos.sh release --with-cli
dev/macos/sign.sh target/release/podbag
out=target/release-files
mkdir -p "$out"
cp target/release/podbag "$out/podbag-aarch64-macos"
rm -f "$out/podbag-desktop-aarch64-macos.zip"
ditto -c -k --keepParent target/release/podbag.app "$out/podbag-desktop-aarch64-macos.zip"
dev/macos/dmg.sh target/release/podbag.app "$out/podbag-desktop-aarch64-macos.dmg"
ls -l "$out"
