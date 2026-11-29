#!/bin/bash
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
trap 'chown -R "${HOST_UID:-0}:${HOST_GID:-0}" /out' EXIT

sed -i 's|deb.debian.org/debian-security|archive.debian.org/debian-security|g; s|deb.debian.org/debian|archive.debian.org/debian|g' /etc/apt/sources.list /etc/apt/sources.list.d/* 2>/dev/null || true
echo 'deb http://archive.debian.org/debian bullseye-backports main' > /etc/apt/sources.list.d/backports.list
apt-get update -qq
apt-get install -y -qq --no-install-recommends pkg-config libpulse-dev libasound2-dev libopus-dev libxcb1-dev libxcb-shm0-dev libxcb-randr0-dev libxkbcommon-dev libx11-dev libssl-dev libdbus-1-dev libclang-dev cmake clang binutils > /dev/null
apt-get install -y -qq --no-install-recommends -t bullseye-backports libpipewire-0.3-dev libspa-0.2-dev > /dev/null
echo "libpipewire $(pkg-config --modversion libpipewire-0.3)"

export CARGO_TARGET_DIR=/out/target
cd /src
cargo build --release --workspace --locked

RELEASE=/out/target/release
mkdir -p /out/bin
rm -f /out/bin/*
cp "$RELEASE/sooth" "$RELEASE/sooth-mcp" "$RELEASE/sooth-asr-server" "$RELEASE"/libsooth_*.so "$RELEASE/libsoothpw.so" /out/bin/

fail=0
for binary in sooth sooth-mcp sooth-asr-server; do
    if readelf -d "/out/bin/$binary" | grep -E 'NEEDED.*(pipewire|libspa)'; then
        echo "$binary links libpipewire"
        fail=1
    fi
done
if ! readelf -d /out/bin/libsoothpw.so | grep -q 'NEEDED.*libpipewire-0.3'; then
    echo "libsoothpw.so does not link libpipewire"
    fail=1
fi
glibc=$(objdump -T /out/bin/* | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
echo "max glibc: $glibc"
if [ "$(printf '%s\nGLIBC_2.31\n' "$glibc" | sort -V | tail -1)" != "GLIBC_2.31" ]; then
    echo "binaries need $glibc, newer than GLIBC_2.31"
    fail=1
fi
[ "$fail" = 0 ]
echo BUILD_OK
