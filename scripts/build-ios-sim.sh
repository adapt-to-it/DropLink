#!/usr/bin/env bash
# build-ios-sim.sh — Compila il core Rust per iOS device + simulator e crea l'XCFramework
# Uso: ./scripts/build-ios-sim.sh [--debug] [--clean]
#
# Richiede:
#   - macOS con Xcode 16+
#   - rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
#
# Output: ios/Libs/DropLinkCore.xcframework (device + simulator)
#
# Differenza con build-ios.sh: questo include anche la slice simulator
# (aarch64-apple-ios-sim + x86_64-apple-ios fusi via lipo) per buildare
# l'app su iOS Simulator. Sovrascrive l'XCFramework prodotto da build-ios.sh.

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

[[ "$PROFILE" == "release" ]] && echo "▶  Build RELEASE (device + simulator)"

if $CLEAN; then
    echo "▶  Clean build richiesto"
    rm -rf "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"
    rm -f "$OUTPUT_DIR/.lib_hash_sim"
fi

export IPHONEOS_DEPLOYMENT_TARGET="16.0"

# shellcheck source=./version.sh
source "$SCRIPT_DIR/version.sh"
droplink_write_rust_version_file
echo "▶  DropLink core version: $DROPLINK_VERSION ($DROPLINK_BRANCH_NAME @ $DROPLINK_COMMIT_SHA)"

echo "▶  Compilazione device (aarch64-apple-ios)..."
(cd "$CORE_DIR" && SDKROOT=$(xcrun -sdk iphoneos --show-sdk-path) \
    cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --features local-network --target aarch64-apple-ios 2>&1)

echo "▶  Compilazione simulator arm64 (aarch64-apple-ios-sim)..."
(cd "$CORE_DIR" && SDKROOT=$(xcrun -sdk iphonesimulator --show-sdk-path) \
    cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --features local-network --target aarch64-apple-ios-sim 2>&1)

echo "▶  Compilazione simulator x86_64 (x86_64-apple-ios)..."
(cd "$CORE_DIR" && SDKROOT=$(xcrun -sdk iphonesimulator --show-sdk-path) \
    cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --features local-network --target x86_64-apple-ios 2>&1)

DEVICE_LIB="$CORE_DIR/target/aarch64-apple-ios/$PROFILE/libdroplink_core.a"
SIM_ARM64_LIB="$CORE_DIR/target/aarch64-apple-ios-sim/$PROFILE/libdroplink_core.a"
SIM_X86_64_LIB="$CORE_DIR/target/x86_64-apple-ios/$PROFILE/libdroplink_core.a"

echo "▶  Verifica output..."
[[ -f "$DEVICE_LIB" ]]    || { echo "❌ Device lib non trovata: $DEVICE_LIB"; exit 1; }
[[ -f "$SIM_ARM64_LIB" ]] || { echo "❌ Simulator arm64 lib non trovata: $SIM_ARM64_LIB"; exit 1; }
[[ -f "$SIM_X86_64_LIB" ]]|| { echo "❌ Simulator x86_64 lib non trovata: $SIM_X86_64_LIB"; exit 1; }

# Hash combinato per rilevare cambiamenti
CURRENT_HASH=$(shasum -a 256 "$DEVICE_LIB" "$SIM_ARM64_LIB" "$SIM_X86_64_LIB" | shasum -a 256 | cut -d' ' -f1)
HASH_FILE="$OUTPUT_DIR/.lib_hash_sim"
PREV_HASH=""
[[ -f "$HASH_FILE" ]] && PREV_HASH=$(cat "$HASH_FILE")

if [[ "$CURRENT_HASH" == "$PREV_HASH" ]] && [[ -d "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework" ]]; then
    # Verifica anche che l'xcframework abbia la slice sim (potrebbe essere stato sovrascritto da build-ios.sh)
    if plutil -p "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework/Info.plist" 2>/dev/null | grep -q "simulator"; then
        echo "✅  Rust libs invariate — skip XCFramework"
        exit 0
    fi
fi

echo "▶  Lib cambiate (o XCFramework senza slice sim) — ricreo XCFramework..."

HEADERS_DIR="$REPO_ROOT/ios/include"
mkdir -p "$HEADERS_DIR"
rm -f "$HEADERS_DIR/module.modulemap"

if [[ ! -f "$HEADERS_DIR/DropLinkCore.h" ]]; then
    echo "❌ $HEADERS_DIR/DropLinkCore.h non trovato."
    exit 1
fi

echo "▶  Rimozione xcframework precedente..."
rm -rf "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"

STAGING="$OUTPUT_DIR/.xcfw-staging-sim"
rm -rf "$STAGING"
mkdir -p "$STAGING/device" "$STAGING/sim"

cp "$DEVICE_LIB" "$STAGING/device/libdroplink_core.a"

echo "▶  Lipo simulator (arm64 + x86_64)..."
lipo -create \
    "$SIM_ARM64_LIB" \
    "$SIM_X86_64_LIB" \
    -output "$STAGING/sim/libdroplink_core.a"

echo "▶  Creazione XCFramework (device + simulator)..."
xcodebuild -create-xcframework \
    -library "$STAGING/device/libdroplink_core.a" -headers "$HEADERS_DIR" \
    -library "$STAGING/sim/libdroplink_core.a"    -headers "$HEADERS_DIR" \
    -output "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"

rm -rf "$STAGING"

echo "✅  XCFramework creato: $OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"
echo ""
echo "Verifica slices:"
plutil -p "$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework/Info.plist" | grep -E "LibraryIdentifier|SupportedArchitectures|SupportedPlatform"

echo "$CURRENT_HASH" > "$HASH_FILE"
# Invalidiamo la cache di build-ios.sh: l'xcframework ora contiene anche la slice sim,
# quindi la prossima esecuzione di build-ios.sh deve ricrearlo (device-only) se richiesto.
rm -f "$OUTPUT_DIR/.lib_hash"

echo ""
echo "✅  Core Rust aggiornato — apri Xcode e fai Clean + Build per ricompilare l'app."
