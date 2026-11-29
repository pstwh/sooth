#!/bin/sh
set -e
PREFIX="${PREFIX:-$HOME/.local}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$PREFIX/bin"
APPS="$PREFIX/share/applications"
HICOLOR="$PREFIX/share/icons/hicolor"
ICONS="$HICOLOR/512x512/apps"
OLD_ICON="$HICOLOR/256x256/apps/sooth.png"

refresh_icons() {
    touch "$HICOLOR" 2>/dev/null || true
    if [ -f "$HICOLOR/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t -q "$HICOLOR" >/dev/null 2>&1 || true
    fi
}
PLUGINS="$PREFIX/share/sooth/plugins"
LIBS="$PREFIX/lib/sooth"

if [ "$1" = "--uninstall" ]; then
    rm -f "$BIN/sooth" "$BIN/sooth-mcp" "$BIN/sooth-asr-server" "$APPS/sooth.desktop" "$ICONS/sooth.png" "$OLD_ICON"
    refresh_icons
    rm -f "$PLUGINS"/libsooth_*.so "$LIBS/libsoothpw.so" "$PREFIX/share/sooth/source.tar.gz"
    echo "sooth removido de $PREFIX"
    exit 0
fi

rm -f "$BIN/truth" "$BIN/truth-asr-server" "$BIN/truth-mcp" "$APPS/truth.desktop" "$HICOLOR/256x256/apps/truth.png"
mkdir -p "$BIN" "$APPS" "$ICONS" "$PLUGINS" "$LIBS"
install -m 755 "$HERE/bin/sooth" "$HERE/bin/sooth-mcp" "$HERE/bin/sooth-asr-server" "$BIN/"
install -m 644 "$HERE"/bin/plugins/libsooth_*.so "$PLUGINS/"
install -m 644 "$HERE/lib/sooth/libsoothpw.so" "$LIBS/"
install -m 644 "$HERE/share/sooth.png" "$ICONS/sooth.png"
rm -f "$OLD_ICON"
refresh_icons
install -m 644 "$HERE/share/source.tar.gz" "$PREFIX/share/sooth/source.tar.gz"
sed "s|@BIN@|$BIN|g" "$HERE/share/sooth.desktop" > "$APPS/sooth.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPS" >/dev/null 2>&1 || true
fi
echo "sooth instalado em $BIN (plugins em $PLUGINS)"
