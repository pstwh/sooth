#!/bin/bash
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
VERSION="${VERSION:?VERSION not set}"
PACKAGE="sooth-$VERSION-linux-x86_64"
PREFIX=/tmp/prefix
fail=0

check() {
    if [ "$2" = 0 ]; then
        echo "PASS $1"
    else
        echo "FAIL $1"
        fail=1
    fi
}

apt-get update -qq > /dev/null
apt-get install -y -qq --no-install-recommends libpulse0 libgl1 libegl1 libgl1-mesa-dri libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6 libxcb1 xvfb python3 binutils > /dev/null

echo "system: $(grep -oP "(?<=^PRETTY_NAME=\").*(?=\")" /etc/os-release), $(ldd --version | head -1)"

if ldconfig -p | grep -E 'libpipewire|libspa'; then
    check "libpipewire is not installed" 1
else
    check "libpipewire is not installed" 0
fi

cd /tmp
tar xzf "/dist/$PACKAGE.tar.gz"
PREFIX="$PREFIX" "/tmp/$PACKAGE/install.sh"
ls "$PREFIX/share/sooth/plugins" "$PREFIX/lib/sooth"

for binary in sooth sooth-mcp sooth-asr-server; do
    readelf -d "$PREFIX/bin/$binary" | grep -E 'NEEDED.*(pipewire|libspa)' > /dev/null && status=1 || status=0
    check "$binary has no libpipewire NEEDED entry" "$status"
    ldd "$PREFIX/bin/$binary" | grep 'not found' > /dev/null && status=1 || status=0
    check "$binary resolves every shared library" "$status"
done
readelf -d "$PREFIX/lib/sooth/libsoothpw.so" | grep 'NEEDED'
readelf -d "$PREFIX/lib/sooth/libsoothpw.so" | grep 'NEEDED.*libpipewire-0.3.so.0' > /dev/null && status=0 || status=1
check "libsoothpw.so needs libpipewire-0.3.so.0" "$status"
ldd "$PREFIX/lib/sooth/libsoothpw.so" | grep 'libpipewire' || true

mkdir -p /tmp/vault && echo "# Ola" > /tmp/vault/Teste.md
python3 - "$PREFIX/bin/sooth-mcp" <<'PY' && status=0 || status=1
import json, subprocess, sys
p = subprocess.Popen([sys.argv[1], "--vault", "/tmp/vault"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def call(i, method, params):
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
    p.stdin.flush()
    return json.loads(p.stdout.readline())
info = call(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})["result"]["serverInfo"]
names = [t["name"] for t in call(2, "tools/list", {})["result"]["tools"]]
p.terminate()
print("mcp:", info, "tools:", len(names))
sys.exit(0 if names else 1)
PY
check "sooth-mcp answers initialize and tools/list" "$status"

Xvfb :99 -screen 0 1600x1000x24 > /tmp/xvfb.log 2>&1 &
sleep 2
mkdir -p /tmp/home
DISPLAY=:99 HOME=/tmp/home LIBGL_ALWAYS_SOFTWARE=1 "$PREFIX/bin/sooth" /tmp/vault > /tmp/sooth.log 2>&1 &
app=$!
sleep 20
if kill -0 "$app" 2> /dev/null; then
    check "sooth starts and keeps running" 0
    plugins=$(grep -o 'libsooth_[a-z_]*\.so' "/proc/$app/maps" | sort -u || true)
    echo "plugins mapped: $(echo $plugins)"
    [ "$(echo "$plugins" | grep -c .)" = 3 ] && status=0 || status=1
    check "3 plugins loaded" "$status"
    kill "$app"
else
    check "sooth starts and keeps running" 1
    cat /tmp/sooth.log
fi
grep -iE 'panic' /tmp/sooth.log && check "no panic in the app log" 1 || check "no panic in the app log" 0

[ "$fail" = 0 ] && echo SMOKE_OK || { echo SMOKE_FAILED; exit 1; }
