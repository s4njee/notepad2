#!/bin/sh
# Install Notepad2 for the current user: the release binary in ~/.local/bin, the
# launcher and icon in ~/.local/share. Run from the repository root. `--uninstall` removes them.
set -eu
BIN="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS="$DATA/applications"
ICONS="$DATA/icons/hicolor/scalable/apps"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN/notepad2" "$APPS/notepad2.desktop" "$ICONS/notepad2.svg"
    echo "Removed Notepad2. Your notes are still in $DATA/notepad2."
    exit 0
fi

cargo build --release
install -Dm755 target/release/notepad2 "$BIN/notepad2"
install -Dm644 data/notepad2.desktop "$APPS/notepad2.desktop"
install -Dm644 data/icons/notepad2.svg "$ICONS/notepad2.svg"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$APPS" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$DATA/icons/hicolor" || true
echo "Installed Notepad2 to $BIN/notepad2."
case ":$PATH:" in *":$BIN:"*) ;; *) echo "Note: $BIN is not on your PATH." ;; esac
