#!/bin/sh
set -eu
cd "$(dirname "$0")"
bin=${1:-target/release/sshift}
if [ "$#" = 0 ]; then
    if [ -f Cargo.toml ]; then
        cargo build --release --locked
    else
        bin=./sshift
    fi
fi
test -x "$bin"
mod="${HERDR_APP_HOME:-$HOME/.config/herdr-app}/mods/sshift"
dst="$HOME/.local/bin/sshift"
if [ -e "$dst" ] || [ -L "$dst" ] || [ -e "$mod" ] || [ -L "$mod" ]; then
    echo "Existing sshift installation found. Back it up before reinstalling." >&2
    exit 1
fi
mkdir -p "$HOME/.local/bin" "$HOME/.config/sshift" "$mod"
install -m 755 "$bin" "$dst"
install -m 644 herdr/sshift/main.js "$mod/main.js"
install -m 644 herdr/sshift/mod.json "$mod/mod.json"
echo "Open the Herdr command palette and search for sshift."
