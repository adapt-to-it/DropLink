#!/usr/bin/env bash
# build-ios.sh — Compila il core Rust per iOS device e crea l'XCFramework
# Uso: ./scripts/build-ios.sh [--debug] [--clean]
# DROPLINK_FEATURES=dev-tuning aggiunge feature cargo, come in build-mac.sh.
#
# Richiede:
#   - macOS con Xcode 16+
#   - rustup target add aarch64-apple-ios
#
# Output: ios/Libs/DropLinkCore.xcframework (slice device only)
#
# Cache: salta la ricreazione di XCFramework se la .a non è cambiata.
# Xcode va lanciato manualmente dall'utente (Cmd+R / Cmd+B) dopo la build.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
CORE_DIR="$REPO_ROOT/core"
OUTPUT_DIR="$REPO_ROOT/ios/Libs"
FRAMEWORK_NAME="DropLinkCore"

PROFILE="release"
CARGO_FLAGS=(--release)
CLEAN=false

for arg in "$@"; do
    case "$arg" in
        --debug)  PROFILE="debug"; CARGO_FLAGS=(); echo "⚠️  Build DEBUG" ;;
        --clean)  CLEAN=true ;;
    esac
done

[[ "$PROFILE" == "release" ]] && echo "▶  Build RELEASE"

if $CLEAN; then
    echo "▶  Clean build richiesto"
    rm -rf "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"
    rm -f "$OUTPUT_DIR/.lib_hash"
fi

# Deployment target
export IPHONEOS_DEPLOYMENT_TARGET="16.0"

# Calcola la versione derivata da git e scrive core/src/build_version.rs
# prima di invocare cargo, così le costanti sono disponibili tramite `mod`.
# shellcheck source=./version.sh
source "$SCRIPT_DIR/version.sh"
droplink_write_rust_version_file
echo "▶  DropLink core version: $DROPLINK_VERSION ($DROPLINK_BRANCH_NAME @ $DROPLINK_COMMIT_SHA)"

echo "▶  Compilazione device (aarch64-apple-ios)..."
(cd "$CORE_DIR" && SDKROOT=$(xcrun -sdk iphoneos --show-sdk-path) cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --features "local-network${DROPLINK_FEATURES:+,$DROPLINK_FEATURES}" --target aarch64-apple-ios 2>&1)

DEVICE_LIB="$CORE_DIR/target/aarch64-apple-ios/$PROFILE/libdroplink_core.a"

echo "▶  Verifica output..."
[[ -f "$DEVICE_LIB" ]] || { echo "❌ Device lib non trovata: $DEVICE_LIB"; exit 1; }

# Hash della .a per rilevare cambiamenti
CURRENT_HASH=$(shasum -a 256 "$DEVICE_LIB" | cut -d' ' -f1)
HASH_FILE="$OUTPUT_DIR/.lib_hash"
PREV_HASH=""
[[ -f "$HASH_FILE" ]] && PREV_HASH=$(cat "$HASH_FILE")

if [[ "$CURRENT_HASH" == "$PREV_HASH" ]] && [[ -d "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework" ]]; then
    echo "✅  Rust lib invariata — skip XCFramework"
    exit 0
fi

echo "▶  Lib cambiata — ricreo XCFramework..."

# Copia la flat .a (utile per debug rapido)
mkdir -p "$OUTPUT_DIR"
cp "$DEVICE_LIB" "$OUTPUT_DIR/libdroplink_core_device.a"

# Headers directory
HEADERS_DIR="$REPO_ROOT/ios/include"
mkdir -p "$HEADERS_DIR"
rm -f "$HEADERS_DIR/module.modulemap"

if [[ ! -f "$HEADERS_DIR/DropLinkCore.h" ]]; then
    echo "❌ $HEADERS_DIR/DropLinkCore.h non trovato."
    exit 1
fi

echo "▶  Rimozione xcframework precedente..."
rm -rf "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"

STAGING="$OUTPUT_DIR/.xcfw-staging"
rm -rf "$STAGING"
mkdir -p "$STAGING/device"
cp "$DEVICE_LIB" "$STAGING/device/libdroplink_core.a"

echo "▶  Creazione XCFramework (device only)..."
xcodebuild -create-xcframework \
    -library "$STAGING/device/libdroplink_core.a" \
    -headers "$HEADERS_DIR" \
    -output "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"

rm -rf "$STAGING"

echo "✅  XCFramework creato: $OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"
echo ""
echo "Verifica slices:"
plutil -p "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework/Info.plist" | grep -E "LibraryIdentifier|SupportedArchitectures"

# Salva hash per prossimo build
echo "$CURRENT_HASH" > "$HASH_FILE"

echo ""
echo "✅  Core Rust aggiornato — apri Xcode e fai Clean + Build per ricompilare l'app."
