#!/bin/sh
set -eu
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked
app="$CARGO_TARGET_DIR/release/AF Selector.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 "$CARGO_TARGET_DIR/release/af-desktop" "$app/Contents/MacOS/af-desktop"
cp Info.plist "$app/Contents/Info.plist"
/usr/bin/codesign --force --sign - "$app"
printf '%s\n' "$app"
