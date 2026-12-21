#!/usr/bin/env sh
# Install KeePassZ desktop entry, AppStream metadata, and hicolor icons on Linux.
# Defaults to the per-user XDG data directory (~/.local/share). Override with PREFIX=/usr/local.
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
DATA_DIR="${PREFIX:+${PREFIX}/share}"
DATA_DIR="${DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}}"

install -Dm644 \
  "$REPO_ROOT/data/linux/org.keepassz.KeePassZ.desktop" \
  "$DATA_DIR/applications/org.keepassz.KeePassZ.desktop"

install -Dm644 \
  "$REPO_ROOT/data/linux/org.keepassz.KeePassZ.metainfo.xml" \
  "$DATA_DIR/metainfo/org.keepassz.KeePassZ.metainfo.xml"

install -Dm644 \
  "$REPO_ROOT/data/icons/linux/hicolor/scalable/apps/org.keepassz.KeePassZ.svg" \
  "$DATA_DIR/icons/hicolor/scalable/apps/org.keepassz.KeePassZ.svg"

for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 \
    "$REPO_ROOT/data/icons/linux/hicolor/${size}x${size}/apps/org.keepassz.KeePassZ.png" \
    "$DATA_DIR/icons/hicolor/${size}x${size}/apps/org.keepassz.KeePassZ.png"
done

for size in 16 24 32; do
  icon="${size}x${size}@2/apps/org.keepassz.KeePassZ.png"
  install -Dm644 "$REPO_ROOT/data/icons/linux/hicolor/$icon" "$DATA_DIR/icons/hicolor/$icon"
done

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DATA_DIR/applications" >/dev/null 2>&1 || true
fi

echo "Installed KeePassZ desktop integration into $DATA_DIR"
