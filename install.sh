#!/bin/sh
set -eu

REPO="pstwh/sooth"
VERSION="${SOOTH_VERSION:-}"
PACKAGE="${SOOTH_PACKAGE:-}"
APP_DIR="${SOOTH_APP_DIR:-$HOME/Applications}"
BIN_DIR="${SOOTH_BIN_DIR:-$HOME/.local/bin}"

fail() {
    echo "sooth: $1" >&2
    exit 1
}

case "$(uname -s)" in
    Linux) platform=linux ;;
    Darwin) platform=macos ;;
    *) fail "unsupported system $(uname -s); on Windows use install.ps1" ;;
esac

case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "unsupported architecture $(uname -m)" ;;
esac

if [ "$platform" = linux ] && [ "$arch" != x86_64 ]; then
    fail "only x86_64 builds are available for Linux"
fi

sha256() {
    if command -v sha256sum > /dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ -z "$PACKAGE" ]; then
    command -v curl > /dev/null 2>&1 || fail "curl is required"
    if [ -z "$VERSION" ]; then
        latest="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest")"
        VERSION="${latest##*/v}"
        [ -n "$VERSION" ] && [ "$VERSION" != "$latest" ] || fail "could not find the latest release"
    fi
    name="sooth-$VERSION-$platform-$arch"
    url="https://github.com/$REPO/releases/download/v$VERSION/$name.tar.gz"
    echo "Downloading $name"
    curl -fSL --progress-bar -o "$tmp/$name.tar.gz" "$url" || fail "download failed: $url"
    curl -fsSL -o "$tmp/$name.tar.gz.sha256" "$url.sha256" || fail "checksum download failed"
    expected="$(cut -d ' ' -f 1 < "$tmp/$name.tar.gz.sha256")"
    [ "$(sha256 "$tmp/$name.tar.gz")" = "$expected" ] || fail "checksum mismatch"
    PACKAGE="$tmp/$name.tar.gz"
fi

mkdir -p "$tmp/package"
tar -xzf "$PACKAGE" -C "$tmp/package"
root="$(find "$tmp/package" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
[ -n "$root" ] || fail "empty package"

if [ "$platform" = linux ]; then
    "$root/install.sh"
else
    mkdir -p "$APP_DIR" "$BIN_DIR"
    rm -rf "$APP_DIR/sooth.app"
    cp -R "$root/sooth.app" "$APP_DIR/"
    xattr -dr com.apple.quarantine "$APP_DIR/sooth.app" 2> /dev/null || true
    ln -sf "$APP_DIR/sooth.app/Contents/MacOS/sooth-mcp" "$BIN_DIR/sooth-mcp"
    echo "Installed sooth.app in $APP_DIR and sooth-mcp in $BIN_DIR"
fi
