#!/bin/sh
# Installs Godrays for the current user: the binary in ~/.local/bin, the
# icon and a menu entry. Kyber itself must be built from source on Linux:
# https://gitlab.com/kyber/kyber
set -e
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/256x256/apps"
install -m 755 "$here/godrays" "$HOME/.local/bin/godrays"
install -m 644 "$here/godrays.png" "$HOME/.local/share/icons/hicolor/256x256/apps/godrays.png"
install -m 644 "$here/godrays.desktop" "$HOME/.local/share/applications/godrays.desktop"
echo "Godrays installed. Start it from your app menu, or run: godrays"
