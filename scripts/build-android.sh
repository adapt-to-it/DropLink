#!/usr/bin/env bash
# scripts/build-android.sh
# Build del core Rust per Android via cargo-ndk → produce .so per ABI multiple
# e li copia in app/src/main/jniLibs/ del modulo core-bridge.
#
# Requisiti:
#   - rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
#   - cargo install cargo-ndk
#   - $ANDROID_NDK_HOME settato (es. ~/Library/Android/sdk/ndk/26.2.11394342)
#
# Uso:
#   ./scripts/build-android.sh                 # release tutti gli ABI
#   ./scripts/build-android.sh --debug         # debug
#   ./scripts/build-android.sh --abi arm64-v8a # solo arm64

set -euo pipefail

PROFILE="release"
ABIS=("arm64-v8a" "armeabi-v7a" "x86_64")
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
CORE_DIR="$ROOT/core"
OUT_DIR="$ROOT/android/core-bridge/src/main/jniLibs"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug) PROFILE="debug"; shift ;;
    --abi) ABIS=("$2"); shift 2 ;;
    --help) sed -n '1,20p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1"; exit 1 ;;
  esac
done

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  SDK_DIR="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
  if [[ -d "$SDK_DIR/ndk" ]]; then
    NDK_VER="$(ls -1 "$SDK_DIR/ndk" | sort -V | tail -1)"
    export ANDROID_NDK_HOME="$SDK_DIR/ndk/$NDK_VER"
    echo "[android] auto ANDROID_NDK_HOME=$ANDROID_NDK_HOME"
  else
    echo "ERROR: ANDROID_NDK_HOME not set and no NDK found in standard location"
    exit 1
  fi
fi

if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "ERROR: cargo-ndk not installed. Run: cargo install cargo-ndk"
  exit 1
fi

PROFILE_FLAG=""
RUST_TARGET_SUBDIR="$PROFILE"
if [[ "$PROFILE" == "release" ]]; then
  # Usa profilo Cargo dedicato che mantiene i simboli DWARF (vedi core/Cargo.toml).
  # Necessario per Play Console "native debug symbols".
  PROFILE_FLAG="--profile android-release"
  RUST_TARGET_SUBDIR="android-release"
fi

# Genera core/src/build_version.rs (incluso da lib.rs)
# shellcheck source=./version.sh
source "$SCRIPT_DIR/version.sh"
droplink_write_rust_version_file
echo "[android] DropLink core version: $DROPLINK_VERSION ($DROPLINK_BRANCH_NAME @ $DROPLINK_COMMIT_SHA)"

echo "[android] building core ($PROFILE) for: ${ABIS[*]}"
cd "$CORE_DIR"

# Un cargo per ABI in parallelo, ognuno con il suo target dir: su quello comune si bloccano a vicenda.
# Output cargo-ndk: target/<abi>/<rust-triple>/<profile>/libdroplink_core.so
# `cargo-ndk -o <dir>` copia automaticamente i .so in <dir>/<abi>/libdroplink_core.so
mkdir -p "$OUT_DIR"

printf '%s\n' "${ABIS[@]}" | xargs -P0 -I{} \
  cargo ndk -t {} -o "$OUT_DIR" rustc --crate-type cdylib $PROFILE_FLAG --no-default-features --target-dir target/{}

# Split debug symbols → .so.dbg, poi strip .so. AGP rileva i .so.dbg
# accanto alle .so e li impacchetta in BUNDLE-METADATA dell'AAB
# (Play Console crash symbolicator). Skippa se profilo debug.
if [[ "$PROFILE" == "release" ]]; then
  # Trova llvm-objcopy/llvm-strip nel toolchain NDK
  HOST_TAG=""
  case "$(uname -s)" in
    Darwin) HOST_TAG="darwin-x86_64" ;;
    Linux)  HOST_TAG="linux-x86_64" ;;
    *)      echo "[android] WARN: host non gestito per strip — skip" ;;
  esac
  if [[ -n "$HOST_TAG" ]]; then
    LLVM_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
    if [[ -x "$LLVM_BIN/llvm-objcopy" && -x "$LLVM_BIN/llvm-strip" ]]; then
      echo "[android] splitting debug symbols → .so.dbg"
      # Anche le dipendenze Rust con crate-type cdylib (iroh, irpc, redb)
      # finiscono in jniLibs come .so separate — vanno strippate tutte.
      for abi in "${ABIS[@]}"; do
        for SO in "$OUT_DIR/$abi"/*.so; do
          [[ -f "$SO" ]] || continue
          DBG="$SO.dbg"
          "$LLVM_BIN/llvm-objcopy" --only-keep-debug "$SO" "$DBG"
          "$LLVM_BIN/llvm-strip" --strip-debug --strip-unneeded "$SO"
          "$LLVM_BIN/llvm-objcopy" --add-gnu-debuglink="$DBG" "$SO"
        done
      done
    else
      echo "[android] WARN: llvm-objcopy non trovato in $LLVM_BIN — skip split simboli"
    fi
  fi
fi

echo "[android] done. Libraries in $OUT_DIR:"
find "$OUT_DIR" -name "libdroplink_core.so*" -exec ls -lh {} \;
