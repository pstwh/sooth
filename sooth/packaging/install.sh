#!/bin/sh
set -e
PREFIX="${PREFIX:-$HOME/.local}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$PREFIX/bin"
APPS="$PREFIX/share/applications"
ICONS="$PREFIX/share/icons/hicolor/256x256/apps"
PLUGINS="$PREFIX/share/sooth/plugins"
LIBS="$PREFIX/lib/sooth"

if [ "$1" = "--uninstall" ]; then
    rm -f "$BIN/sooth" "$BIN/sooth-mcp" "$BIN/sooth-asr-server" "$APPS/sooth.desktop" "$ICONS/sooth.png"
    rm -f "$PLUGINS"/libsooth_*.so "$LIBS/libsoothpw.so" "$PREFIX/share/sooth/source.tar.gz"
    echo "sooth removido de $PREFIX"
    exit 0
fi

rm -f "$BIN/truth" "$BIN/truth-asr-server" "$BIN/truth-mcp" "$APPS/truth.desktop" "$ICONS/truth.png"
mkdir -p "$BIN" "$APPS" "$ICONS" "$PLUGINS" "$LIBS"
install -m 755 "$HERE/bin/sooth" "$HERE/bin/sooth-mcp" "$HERE/bin/sooth-asr-server" "$BIN/"
install -m 644 "$HERE"/bin/plugins/libsooth_*.so "$PLUGINS/"
install -m 644 "$HERE/lib/sooth/libsoothpw.so" "$LIBS/"
install -m 644 "$HERE/share/sooth.png" "$ICONS/sooth.png"
install -m 644 "$HERE/share/source.tar.gz" "$PREFIX/share/sooth/source.tar.gz"
sed "s|@BIN@|$BIN|g" "$HERE/share/sooth.desktop" > "$APPS/sooth.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPS" >/dev/null 2>&1 || true
fi
echo "sooth instalado em $BIN (plugins em $PLUGINS)"
