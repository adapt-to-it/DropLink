#!/bin/bash
# scripts/test-windows.sh
# Compila i test unitari del core per Windows (mingw-w64) e li esegue con
# Wine in un container Docker linux/amd64.
#
# Requisiti: brew install mingw-w64, rustup target add x86_64-pc-windows-gnu,
# Docker Desktop. Su Apple Silicon, Rosetta interrompe i test che avviano un
# server HTTP locale ("rosetta error: invalid gdt selector index 5"): non sono
# fallimenti del codice.
# Uso: ./scripts/test-windows.sh [filtro dei test, es. api::tests]

set -e

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
CORE_DIR="$SCRIPT_DIR/../core"
IMAGE=droplink-wine

if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
    docker build --platform linux/amd64 -t "$IMAGE" - <<'EOF'
FROM ubuntu:24.04
RUN dpkg --add-architecture i386 && apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends wine64 wine \
    && rm -rf /var/lib/apt/lists/*
ENV WINEDEBUG=-all WINEPREFIX=/root/.wine
RUN wineboot -i || true
EOF
fi

# --exclude-all-symbols: senza, il cdylib di iroh-relay supera il limite di
# 65.535 export del linker mingw.
cd "$CORE_DIR"
EXE=$(CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,--exclude-all-symbols" \
    cargo test --target x86_64-pc-windows-gnu --lib --no-run 2>&1 \
    | tee /dev/stderr | sed -n 's/.*Executable unittests src\/lib.rs (\(.*\))/\1/p')

docker run --rm --platform linux/amd64 -v "$CORE_DIR/$(dirname "$EXE"):/t" "$IMAGE" \
    wine "/t/$(basename "$EXE")" "$@"
