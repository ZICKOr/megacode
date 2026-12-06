#!/usr/bin/env bash
# uninstall.sh — remove MegaCode installed by install.sh
set -euo pipefail

# --- Determine paths (mirrors install.sh and launcher_dir() in Rust) ---
PREFIX="${MEGACODE_PREFIX:-${ALPHACODE_PREFIX:-$HOME/.local}}"
BIN_DIR="${MEGACODE_BIN_DIR:-${ALPHACODE_BIN_DIR:-$PREFIX/bin}}"
TARGET="$BIN_DIR/megacode"

# Custom install dir overrides everything.
INSTALL_OVERRIDE="${MEGACODE_INSTALL_DIR:-${ALPHACODE_INSTALL_DIR:-}}"
if [ -n "$INSTALL_OVERRIDE" ]; then
  BIN_DIR="$INSTALL_OVERRIDE"
  TARGET="$BIN_DIR/megacode"
fi

# MEGACODE_HOME / ALPHACODE_HOME sandboxed layout.
HOME_OVERRIDE="${MEGACODE_HOME:-${ALPHACODE_HOME:-}}"
if [ -n "$HOME_OVERRIDE" ]; then
  BIN_DIR="$HOME_OVERRIDE/bin"
  TARGET="$BIN_DIR/megacode"
fi

HOME_DIR="${HOME_OVERRIDE:-$HOME/.megacode}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/megacode"

# --- Remove launcher binary ---
found_any=false
for candidate in \
  "$TARGET" \
  "$BIN_DIR/alphacode" \
  "$HOME/.local/bin/megacode" \
  "$HOME/.local/bin/megacode.exe" \
  "$HOME/.local/bin/alphacode" \
  "$HOME/.local/bin/alphacode.exe" \
; do
  if [ -e "$candidate" ] || [ -L "$candidate" ]; then
    rm -f "$candidate"
    echo "Removed $candidate"
    found_any=true
  fi
done

if [ "$found_any" = false ]; then
  echo "No megacode binary found — nothing to do." >&2
  exit 0
fi

# --- Remove data & config directories ---
for dir_path in \
  "$HOME_DIR" \
  "$CONFIG_DIR" \
  "$HOME/.alphacode" \
  "${XDG_CONFIG_HOME:-$HOME/.config}/alphacode" \
; do
  if [ -d "$dir_path" ]; then
    rm -rf "$dir_path"
    echo "Removed $dir_path"
  fi
done

# --- macOS hotkey LaunchAgent ---
for plist_name in com.megacode.hotkey.plist com.alphacode.hotkey.plist; do
  PLIST="$HOME/Library/LaunchAgents/$plist_name"
  if [ -f "$PLIST" ]; then
    launchctl unload "$PLIST" 2>/dev/null || true
    rm -f "$PLIST"
    echo "Removed $PLIST"
  fi
done

echo ""
echo "MegaCode has been uninstalled."
