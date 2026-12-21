#!/usr/bin/env bash
# xcode-prebuild-ios.sh — Pre-build script per Xcode (Run Script phase)
#
# Riceve le variabili d'ambiente di Xcode (SRCROOT, PLATFORM_NAME, CONFIGURATION, ...).
# Ricompila il core Rust e ricrea la XCFramework solo se i sorgenti sono cambiati
# rispetto alla libreria già presente.
#
# Come aggiungere in Xcode:
#   Target → Build Phases → "+" → New Run Script Phase
#   Shell: /bin/bash
#   Script:
#       "$SRCROOT/../scripts/xcode-prebuild-ios.sh"
#   Input Files:   (vuoto — usiamo il confronto timestamp interno)
#   Output Files:  (vuoto)
#   ☑ Show environment variables in build log   (opzionale)
#   ☑ Based on dependency analysis → deselezionare (Always run this script)
#
# Lo script usa cargo, che gestisce internamente l'incremental build:
# se nessun .rs è cambiato, cargo termina in <1s senza ricompilare nulla.

set -euo pipefail

# ─── Localizza il repo ────────────────────────────────────────────────────────
# SRCROOT è impostato da Xcode al percorso della cartella del progetto.xcodeproj.
# La struttura è: <repo>/ios/DropLinkiOS.xcodeproj → SRCROOT = <repo>/ios
if [[ -n "${SRCROOT:-}" ]]; then
    REPO_ROOT="$(cd "$SRCROOT/.." && pwd)"
else
    # Invocazione diretta da terminale (test/debug)
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
fi

CORE_DIR="$REPO_ROOT/core"
OUTPUT_DIR="$REPO_ROOT/ios/Libs"
HEADERS_DIR="$REPO_ROOT/ios/include"
FRAMEWORK_NAME="DropLinkCore"
XCFW="$OUTPUT_DIR/$FRAMEWORK_NAME.xcframework"

# ─── Determina profilo build ──────────────────────────────────────────────────
# CONFIGURATION è "Debug" o "Release" (impostato da Xcode)
CONFIGURATION="${CONFIGURATION:-Release}"
if [[ "$CONFIGURATION" == "Debug" ]]; then
    PROFILE="debug"
    CARGO_FLAGS=()
else
    PROFILE="release"
    CARGO_FLAGS=(--release)
fi

DEVICE_LIB="$CORE_DIR/target/aarch64-apple-ios/$PROFILE/libdroplink_core.a"
SIM_LIB="$CORE_DIR/target/aarch64-apple-ios-sim/$PROFILE/libdroplink_core.a"

# ─── Controlla se la piattaforma richiede il build ───────────────────────────
# Su macOS Catalyst o watchOS/tvOS questo script non si applica — esci subito.
PLATFORM="${PLATFORM_NAME:-iphoneos}"
case "$PLATFORM" in
    iphoneos|iphonesimulator|xrsimulator|xros) ;;  # OK
    *)
        echo "ℹ  xcode-prebuild-ios.sh: piattaforma '$PLATFORM' non supportata — skip"
        exit 0
        ;;
esac

# ─── Trova rustup / cargo ────────────────────────────────────────────────────
# Xcode lancia script con PATH ridotto — aggiunge i path comuni di rustup.
export PATH="$HOME/.cargo/bin:/usr/local/bin:/opt/homebrew/bin:$PATH"

if ! command -v cargo &>/dev/null; then
    echo "❌ cargo non trovato. Installa Rust: https://rustup.rs"
    echo "   Poi: rustup target add aarch64-apple-ios aarch64-apple-ios-sim"
    exit 1
fi

# ─── Verifica se la XCFramework è obsoleta ───────────────────────────────────
# Raccoglie il timestamp più recente tra tutti i file sorgente Rust (.rs, Cargo.toml/lock, build.rs)
# e il timestamp della lib nella xcframework.
# Se la lib è più recente di tutti i sorgenti, skip della build.

needs_build=false

if [[ ! -f "$XCFW/ios-arm64/libdroplink_core.a" ]]; then
    echo "▶  XCFramework assente — build necessaria"
    needs_build=true
else
    # Timestamp xcframework (lib device come riferimento)
    xcfw_mtime=$(stat -f "%m" "$XCFW/ios-arm64/libdroplink_core.a" 2>/dev/null || echo 0)

    # Timestamp sorgente più recente in core/
    newest_src=0
    while IFS= read -r -d '' f; do
        mtime=$(stat -f "%m" "$f" 2>/dev/null || echo 0)
        if (( mtime > newest_src )); then
            newest_src=$mtime
        fi
    done < <(find "$CORE_DIR/src" "$CORE_DIR/Cargo.toml" "$CORE_DIR/Cargo.lock" \
                  -type f \( -name "*.rs" -o -name "Cargo.toml" -o -name "Cargo.lock" \) \
                  -print0 2>/dev/null)

    # Controlla anche l'header C — se cambia, serve ricreare la xcframework
    header_mtime=$(stat -f "%m" "$HEADERS_DIR/DropLinkCore.h" 2>/dev/null || echo 0)
    if (( header_mtime > newest_src )); then
        newest_src=$header_mtime
    fi

    if (( newest_src > xcfw_mtime )); then
        echo "▶  Sorgenti Rust modificati (src: $newest_src > xcfw: $xcfw_mtime) — rebuild"
        needs_build=true
    else
        echo "✅ XCFramework aggiornata — skip build Rust"
        exit 0
    fi
fi

# ─── Build ───────────────────────────────────────────────────────────────────
export IPHONEOS_DEPLOYMENT_TARGET="16.0"

# Determina SDK path in base alla piattaforma corrente
# (Xcode può chiamarci sia per device che per simulator)
echo "▶  Compilazione device (aarch64-apple-ios) [$PROFILE]..."
(
    cd "$CORE_DIR"
    SDKROOT=$(xcrun -sdk iphoneos --show-sdk-path)
    export SDKROOT
    cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --target aarch64-apple-ios 2>&1
)

echo "▶  Compilazione simulator (aarch64-apple-ios-sim) [$PROFILE]..."
(
    cd "$CORE_DIR"
    SDKROOT=$(xcrun -sdk iphonesimulator --show-sdk-path)
    export SDKROOT
    cargo rustc --crate-type staticlib "${CARGO_FLAGS[@]}" --target aarch64-apple-ios-sim 2>&1
)

[[ -f "$DEVICE_LIB" ]] || { echo "❌ Device lib non trovata: $DEVICE_LIB"; exit 1; }
[[ -f "$SIM_LIB" ]]   || { echo "❌ Simulator lib non trovata: $SIM_LIB"; exit 1; }

# ─── Aggiorna copie flat (opzionale, utile per debug) ────────────────────────
mkdir -p "$OUTPUT_DIR"
cp "$DEVICE_LIB" "$OUTPUT_DIR/libdroplink_core_device.a"
cp "$SIM_LIB"    "$OUTPUT_DIR/libdroplink_core_sim.a"

# ─── Ricrea XCFramework ──────────────────────────────────────────────────────
rm -f "$HEADERS_DIR/module.modulemap"  # evita "redefinition of module"

echo "▶  Ricreazione XCFramework..."
rm -rf "$XCFW"

STAGING="$OUTPUT_DIR/.xcfw-staging"
rm -rf "$STAGING"
mkdir -p "$STAGING/device" "$STAGING/sim"
cp "$DEVICE_LIB" "$STAGING/device/libdroplink_core.a"
cp "$SIM_LIB"    "$STAGING/sim/libdroplink_core.a"

xcodebuild -create-xcframework \
    -library "$STAGING/device/libdroplink_core.a" \
    -headers "$HEADERS_DIR" \
    -library "$STAGING/sim/libdroplink_core.a" \
    -headers "$HEADERS_DIR" \
    -output "$XCFW"

rm -rf "$STAGING"

echo "✅  XCFramework aggiornata: $XCFW"
