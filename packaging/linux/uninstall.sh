#!/usr/bin/env bash
set -euo pipefail

if [ "$(id -u)" -ne 0 ] && [ -f "/usr/local/bin/i-alo" ] && command -v sudo >/dev/null 2>&1; then
    exec sudo bash "$0" "$@"
fi

rm -f /usr/local/bin/i-alo \
      /usr/local/share/applications/i-alo.desktop \
      /usr/local/share/icons/hicolor/256x256/apps/i-alo.png \
      "$HOME/.local/bin/i-alo" \
      "$HOME/.local/share/applications/i-alo.desktop" \
      "$HOME/.local/share/icons/hicolor/256x256/apps/i-alo.png"

echo "Đã gỡ cài đặt i-alo."
