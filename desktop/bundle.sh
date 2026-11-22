#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "${1:-}" in
  ""|--with-local-model) ;;
  *) echo "Usage: $0 [--with-local-model]" >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release --locked
app="$PWD/target/release/AF Selector.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 "$CARGO_TARGET_DIR/release/af-desktop" "$app/Contents/MacOS/af-desktop"
cp Info.plist "$app/Contents/Info.plist"
if [ "${1:-}" = "--with-local-model" ]; then
    python3 scripts/pack_local_model.py "$app/Contents/Resources/AIModel"
fi
/usr/bin/codesign --force --sign - "$app"
printf '%s\n' "$app"
