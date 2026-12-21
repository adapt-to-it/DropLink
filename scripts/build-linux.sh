#!/bin/bash
# scripts/build-linux.sh
# Da eseguire su Linux. L'app è l'app desktop Tauri unica (cartella desktop/).
# Produce deb, rpm e AppImage in desktop/src-tauri/target/release/bundle/.
# Dipendenze di sistema: https://v2.tauri.app/start/prerequisites/#linux

set -e

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

# shellcheck source=./version.sh
source "$SCRIPT_DIR/version.sh"
droplink_write_rust_version_file

cd "$SCRIPT_DIR/../desktop"
pnpm install --frozen-lockfile
pnpm tauri build
