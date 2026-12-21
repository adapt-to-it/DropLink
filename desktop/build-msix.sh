#!/usr/bin/env bash
# ──────────────────────────────────────────────────────────────
# build-msix.sh — Build DropLink MSIX packages for Microsoft Store
# Produces: x64 MSIX + ARM64 MSIX (if toolchain available) + MSIX bundle
# ──────────────────────────────────────────────────────────────
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
TAURI_DIR="$SCRIPT_DIR/src-tauri"
ICONS_DIR="$TAURI_DIR/icons"
VERSION="${VERSION:-3.0.0}"
# Ultima versione installata del Windows Kit.
MAKEAPPX="$(ls "/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64/makeappx.exe 2>/dev/null | tail -1)"
OUTPUT_DIR="$SCRIPT_DIR/msix-output"

# ── Colors ────────────────────────────────────────────────────
RED='\033[0;31m'; GREEN='\033[0;32m'; CYAN='\033[0;36m'; YELLOW='\033[0;33m'; NC='\033[0m'
info()  { echo -e "${CYAN}[INFO]${NC} $1"; }
ok()    { echo -e "${GREEN}[OK]${NC} $1"; }
warn()  { echo -e "${YELLOW}[WARN]${NC} $1"; }
fail()  { echo -e "${RED}[FAIL]${NC} $1"; exit 1; }

# ── Prerequisite checks ──────────────────────────────────────
export PATH="$USERPROFILE/.cargo/bin:$PATH"
command -v cargo >/dev/null 2>&1 || fail "cargo not found"
[ -f "$MAKEAPPX" ] || fail "makeappx.exe not found at $MAKEAPPX"

# ── Generate MSIX icon assets from icon.png (256x256) ────────
info "Generating MSIX icon assets..."
generate_icon() {
  local size=$1 name=$2
  if [ -f "$ICONS_DIR/$name" ]; then
    info "  $name already exists, skipping"
    return
  fi
  powershell.exe -NoProfile -Command "
    Add-Type -AssemblyName System.Drawing
    \$src = [System.Drawing.Image]::FromFile('$(cygpath -w "$ICONS_DIR/icon.png")')
    \$dst = New-Object System.Drawing.Bitmap($size, $size)
    \$g = [System.Drawing.Graphics]::FromImage(\$dst)
    \$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    \$g.DrawImage(\$src, 0, 0, $size, $size)
    \$dst.Save('$(cygpath -w "$ICONS_DIR/$name")', [System.Drawing.Imaging.ImageFormat]::Png)
    \$g.Dispose(); \$dst.Dispose(); \$src.Dispose()
  " || fail "Failed to generate $name"
  ok "  Generated $name (${size}x${size})"
}

generate_icon 50  "StoreLogo.png"
generate_icon 150 "Square150x150Logo.png"
generate_icon 44  "Square44x44Logo.png"

# Wide310x150 with centered icon
if [ ! -f "$ICONS_DIR/Wide310x150Logo.png" ]; then
  powershell.exe -NoProfile -Command "
    Add-Type -AssemblyName System.Drawing
    \$src = [System.Drawing.Image]::FromFile('$(cygpath -w "$ICONS_DIR/icon.png")')
    \$dst = New-Object System.Drawing.Bitmap(310, 150)
    \$g = [System.Drawing.Graphics]::FromImage(\$dst)
    \$g.Clear([System.Drawing.Color]::Transparent)
    \$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    \$g.DrawImage(\$src, 105, 5, 100, 100)
    \$dst.Save('$(cygpath -w "$ICONS_DIR/Wide310x150Logo.png")', [System.Drawing.Imaging.ImageFormat]::Png)
    \$g.Dispose(); \$dst.Dispose(); \$src.Dispose()
  " 2>/dev/null
  ok "  Generated Wide310x150Logo.png (310x150)"
else
  info "  Wide310x150Logo.png already exists, skipping"
fi

# ── Clean output ─────────────────────────────────────────────
rm -rf "$OUTPUT_DIR"
mkdir -p "$OUTPUT_DIR"

# ── Build + package for each target ──────────────────────────
MSIX_FILES=()

build_arch() {
  local TARGET="$1" ARCH="$2" MSIX_ARCH="$3"

  info "════════════════════════════════════════"
  info "Building Tauri app for $TARGET ($ARCH)..."

  # Activate the VS x64 dev environment via a temp .bat (avoids MSYS quote
  # mangling of `cmd.exe //C "..."`). LLVM is prepended so `clang-cl` is on
  # PATH for any crate (e.g. aws-lc-sys) that requires it.
  # vswhere trova Visual Studio o i Build Tools, in qualunque edizione.
  local VCVARSALL
  VCVARSALL="$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' -property installationPath)\\VC\\Auxiliary\\Build\\vcvarsall.bat"
  local LLVM_BIN="C:\\Program Files\\LLVM\\bin"
  local VCARCH
  case "$ARCH" in
    x64)
      VCARCH="x64"
      ;;
    arm64)
      # NOTE: arm64 cross-build is currently NOT supported by this script.
      # `vcvarsall x64_arm64` overwrites LIB with arm64 paths, breaking
      # cargo's host-x64 build-script link step (__CxxFrameHandler3, msvcrt
      # not found for the host arch). A working ARM64 build needs either:
      #   - cargo-xwin / cargo-zigbuild for split host/target envs, or
      #   - per-target `.cargo/config.toml` with rust-lld + explicit lib
      #     paths for aarch64-pc-windows-msvc, plus clang-cl for aws-lc-sys.
      # Until that is wired up, Windows ARM64 devices run the x64 MSIX via
      # the Prism translation layer (auto-served by the Microsoft Store).
      warn "ARM64 cross-build not supported here — ARM64 Windows runs x64 via Prism. Skipping."
      return 1
      ;;
    *)
      fail "unknown arch: $ARCH"
      ;;
  esac

  cd "$SCRIPT_DIR"
  local SCRIPT_DIR_WIN BAT_FILE BAT_FILE_WIN
  SCRIPT_DIR_WIN="$(cygpath -w "$SCRIPT_DIR")"
  BAT_FILE="$(mktemp --suffix=.bat)"
  BAT_FILE_WIN="$(cygpath -w "$BAT_FILE")"

  {
    echo "@echo on"
    echo "set \"PATH=$LLVM_BIN;%PATH%\""
    echo "call \"$VCVARSALL\" $VCARCH"
    echo "cd /d \"$SCRIPT_DIR_WIN\""
    # Use Tauri CLI (not plain `cargo build`) so the frontend assets are
    # correctly embedded in the binary. Plain cargo doesn't invalidate
    # tauri-build on dist/ changes — the resulting exe falls back to devUrl.
    echo "pnpm tauri build --no-bundle --target $TARGET"
    echo "exit /b %errorlevel%"
  } > "$BAT_FILE"

  # Do NOT set MSYS_NO_PATHCONV here: that flag suppresses MSYS's `//C` → `/C`
  # rewrite, leaving cmd.exe with `//C` which it does not recognize as a flag
  # (it falls back to interactive mode and the .bat never runs).
  if ! cmd.exe //C "$BAT_FILE_WIN" 2>&1; then
    rm -f "$BAT_FILE"
    warn "Build failed for $TARGET"
    return 1
  fi
  rm -f "$BAT_FILE"
  ok "Tauri build complete for $ARCH"

  # ── Prepare MSIX staging directory ───────────────────────
  local STAGE="$OUTPUT_DIR/stage-$ARCH"
  rm -rf "$STAGE"
  mkdir -p "$STAGE/icons"

  # Copy executable
  cp "$TAURI_DIR/target/$TARGET/release/droplink-tauri.exe" "$STAGE/"

  # Copy web bundle (LAN link UI served by core's axum on port 7878).
  # Required because `tauri build --no-bundle` skips the bundler `resources`
  # mapping in tauri.conf.json; the core falls back to looking for `web/`
  # next to the executable.
  cp -r "$SCRIPT_DIR/../web" "$STAGE/web"

  # Copy icons
  for icon in StoreLogo.png Square150x150Logo.png Square44x44Logo.png Wide310x150Logo.png; do
    cp "$ICONS_DIR/$icon" "$STAGE/icons/"
  done

  # Generate AppxManifest with correct arch
  sed -e "s/ARCH_PLACEHOLDER/$MSIX_ARCH/" -e "s/^    Version=\"[^\"]*\"/    Version=\"$VERSION.0\"/" "$TAURI_DIR/bundle/windows/AppxManifest.xml" > "$STAGE/AppxManifest.xml"

  # ── Create MSIX ──────────────────────────────────────────
  local MSIX_NAME="DropLink_${VERSION}_${ARCH}.msix"
  local STAGE_WIN MSIX_WIN
  STAGE_WIN="$(cygpath -w "$STAGE")"
  MSIX_WIN="$(cygpath -w "$OUTPUT_DIR/$MSIX_NAME")"
  info "Packaging $MSIX_NAME..."
  MSYS_NO_PATHCONV=1 "$MAKEAPPX" pack /d "$STAGE_WIN" /p "$MSIX_WIN" /o 2>&1 || fail "makeappx failed for $ARCH"
  ok "Created $MSIX_NAME"
  MSIX_FILES+=("$OUTPUT_DIR/$MSIX_NAME")
}

# x64 (required)
build_arch "x86_64-pc-windows-msvc" "x64" "x64"

# ARM64 (optional — needs VS ARM64 build tools)
if rustup target list --installed 2>/dev/null | grep -q "aarch64-pc-windows-msvc"; then
  build_arch "aarch64-pc-windows-msvc" "arm64" "arm64" || true
else
  warn "aarch64-pc-windows-msvc not installed. Run: rustup target add aarch64-pc-windows-msvc"
  warn "Also install 'MSVC v143 - VS 2022 C++ ARM64 build tools' from VS Installer"
fi

# ── Create MSIX Bundle (if multiple architectures) ───────────
if [ ${#MSIX_FILES[@]} -gt 1 ]; then
  BUNDLE_NAME="DropLink_${VERSION}_bundle.msixbundle"
  info "Creating MSIX bundle: $BUNDLE_NAME..."

  BUNDLE_STAGE="$OUTPUT_DIR/bundle-stage"
  mkdir -p "$BUNDLE_STAGE"
  for f in "${MSIX_FILES[@]}"; do
    cp "$f" "$BUNDLE_STAGE/"
  done

  MSYS_NO_PATHCONV=1 "$MAKEAPPX" bundle /d "$(cygpath -w "$BUNDLE_STAGE")" /p "$(cygpath -w "$OUTPUT_DIR/$BUNDLE_NAME")" /o 2>&1 || fail "makeappx bundle failed"
  ok "Created $BUNDLE_NAME"
  rm -rf "$BUNDLE_STAGE"
fi

# ── Cleanup staging ──────────────────────────────────────────
rm -rf "$OUTPUT_DIR"/stage-*

# ── Summary ──────────────────────────────────────────────────
echo ""
info "════════════════════════════════════════"
ok "Build complete! Output:"
echo ""
ls -lh "$OUTPUT_DIR"/*.msix* 2>/dev/null
echo ""
info "Next steps for Microsoft Store:"
info "  1. Upload to Microsoft Partner Center (Partner Center signs it for you)"
info "  2. Or sign locally: signtool sign /fd SHA256 /a /f cert.pfx /p PASSWORD *.msix"
info ""
info "For ARM64 support, install:"
info "  rustup target add aarch64-pc-windows-msvc"
info "  VS Installer → 'MSVC v143 ARM64 build tools' + 'Windows SDK ARM64'"
