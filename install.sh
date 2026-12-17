#!/bin/sh
# Install Task Manager (GTK 4) for the current user — no sudo.
# Builds the app and installs the binary, icons, and launcher
# entry under ~/.local (override with PREFIX, e.g.
# PREFIX=/usr/local — the layout is $PREFIX/bin, $PREFIX/share/...).
# No system packages are touched.
set -e
cd "$(dirname "$0")"

# --- Preflight: the build needs cargo and the GTK 4 / libadwaita
# development files. ------------------------------------------------
if ! command -v cargo >/dev/null 2>&1; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "install.sh: cargo not found. Install Rust from https://rustup.rs/ first." >&2
    exit 1
fi
for lib in gtk4 libadwaita-1; do
    if ! pkg-config --exists "$lib" 2>/dev/null; then
        echo "install.sh: development files for $lib not found." >&2
        echo "  Arch:          sudo pacman -S gtk4 libadwaita" >&2
        echo "  Debian/Ubuntu: sudo apt install libgtk-4-dev libadwaita-1-dev" >&2
        exit 1
    fi
done

PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
ICON_THEME_DIR="$PREFIX/share/icons/hicolor"
APPS_DIR="$PREFIX/share/applications"

# --- Build ---------------------------------------------------------------
./build.sh

# --- Install (overwrites whatever it replaces; no backups) ---------------
mkdir -p "$BIN_DIR" "$ICON_THEME_DIR" "$APPS_DIR"

install -m 755 taskmgr-gtk "$BIN_DIR/taskmgr-gtk"

cp -r icons/hicolor/* "$ICON_THEME_DIR/"

install -m 644 com.andrewkordula.taskmgr.gtk.desktop "$APPS_DIR/com.andrewkordula.taskmgr.gtk.desktop"

# Remove a stale launcher an earlier version installed under the old
# binary-derived name.  GNOME matches windows to launchers by the
# application ID, so the launcher file carries that name now.
if [ -e "$APPS_DIR/taskmgr-gtk.desktop" ]; then
   rm -f "$APPS_DIR/taskmgr-gtk.desktop"
   echo "Removed stale launcher: $APPS_DIR/taskmgr-gtk.desktop"
fi

# --- Best-effort cache refreshes (never fail the install) ----------------
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
   # A bare user hicolor dir may lack the index.theme the cache tool
   # wants; borrow the system one if there is one.
   if [ ! -f "$ICON_THEME_DIR/index.theme" ] \
      && [ -f /usr/share/icons/hicolor/index.theme ]; then
      cp /usr/share/icons/hicolor/index.theme "$ICON_THEME_DIR/index.theme" \
         || true
   fi
   gtk-update-icon-cache -q "$ICON_THEME_DIR" || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
   update-desktop-database "$APPS_DIR" || true
fi

# --- Report ----------------------------------------------------------------
echo "Installed:"
echo "  binary:  $BIN_DIR/taskmgr-gtk"
echo "  icons:   $ICON_THEME_DIR (taskmgr-gtk, all sizes)"
echo "  launcher: $APPS_DIR/com.andrewkordula.taskmgr.gtk.desktop"
echo "Note: $BIN_DIR must be on your PATH for the launcher and for"
echo "running 'taskmgr-gtk' from a terminal."
