#!/bin/sh
# Installs the launcher entry and icon for the current user only (no root).
# Usage: scripts/install-launcher.sh   (run from the project root, after `cargo build --release`)
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
built="$root/target/release/sticky-linux"
[ -x "$built" ] || { echo "Binary belum ada: jalankan 'cargo build --release' dulu." >&2; exit 1; }
# Install the binary outside target/ so `cargo clean` never breaks the launcher or autostart.
bin_dir="$HOME/.local/bin"
mkdir -p "$bin_dir"
install -m 755 "$built" "$bin_dir/sticky-linux.new" && mv "$bin_dir/sticky-linux.new" "$bin_dir/sticky-linux"
bin="$bin_dir/sticky-linux"

icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
app_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$icon_dir" "$app_dir"
cp "$root/assets/sticky-linux.svg" "$icon_dir/sticky-linux.svg"
sed "s|__EXEC__|$bin|" "$root/packaging/sticky-linux.desktop" > "$app_dir/sticky-linux.desktop"
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$app_dir" 2>/dev/null || true
# Start automatically at login so the notes are always available.
autostart_dir="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
mkdir -p "$autostart_dir"
sed "s|__EXEC__|$bin --autostart|" "$root/packaging/sticky-linux.desktop" > "$autostart_dir/sticky-linux.desktop"
# Global shortcut Ctrl+Alt+N (XFCE): creates a note from any window. Ctrl+N alone is kept for in-app use.
if command -v xfconf-query >/dev/null 2>&1; then
  xfconf-query -c xfce4-keyboard-shortcuts -p "/commands/custom/<Primary><Alt>n" -n -t string -s "$bin --new-note" 2>/dev/null || \
    xfconf-query -c xfce4-keyboard-shortcuts -p "/commands/custom/<Primary><Alt>n" -s "$bin --new-note" 2>/dev/null || true
fi
# File type: *.stickynote opens with Sticky Linux (double-click works, no "Open with").
mime_dir="${XDG_DATA_HOME:-$HOME/.local/share}/mime"
mkdir -p "$mime_dir/packages"
cp "$root/packaging/sticky-linux-mime.xml" "$mime_dir/packages/sticky-linux.xml"
command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$mime_dir" 2>/dev/null || true
command -v xdg-mime >/dev/null 2>&1 && xdg-mime default sticky-linux.desktop application/x-sticky-linux 2>/dev/null || true
echo "Terpasang: $app_dir/sticky-linux.desktop"
echo "Autostart: $autostart_dir/sticky-linux.desktop"
