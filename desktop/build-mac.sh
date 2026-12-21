#!/usr/bin/env bash
# Compila l'app Mac universale e la mette in un archivio Xcode: `xcodebuild -exportArchive`
# la firma e la carica su App Store Connect come l'app iOS.
#
#   desktop/build-mac.sh [archivio]      default: desktop/src-tauri/target/DropLink.xcarchive
#
# VERSION: versione numerica (default: quella di tauri.conf.json).
# APPLE_SIGNING_IDENTITY: identità di firma; se manca, firma adhoc (l'export non funziona).
set -euo pipefail
cd "$(dirname "$0")"
ARCHIVE="${1:-$PWD/src-tauri/target/DropLink.xcarchive}"
VERSION="${VERSION:-$(plutil -extract version raw src-tauri/tauri.conf.json)}"
# Come ios/scripts/set_build_number.sh: millisecondi, sempre crescente.
BUILD="$(date +%s)000"
export APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:--}"

source ../scripts/version.sh
droplink_write_rust_version_file
pnpm install --frozen-lockfile
# I due --target finali fanno compilare a cargo le due architetture insieme, non in sequenza.
pnpm tauri build --target universal-apple-darwin --bundles app \
  --config "{\"version\":\"$VERSION\",\"bundle\":{\"macOS\":{\"bundleVersion\":\"$BUILD\"}}}" \
  -- --target aarch64-apple-darwin --target x86_64-apple-darwin

rm -rf "$ARCHIVE"
mkdir -p "$ARCHIVE/Products/Applications"
ditto src-tauri/target/universal-apple-darwin/release/bundle/macos/DropLink.app "$ARCHIVE/Products/Applications/DropLink.app"
plutil -create xml1 "$ARCHIVE/Info.plist"
plutil -insert ArchiveVersion -integer 2 "$ARCHIVE/Info.plist"
plutil -insert CreationDate -date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$ARCHIVE/Info.plist"
plutil -insert Name -string DropLink "$ARCHIVE/Info.plist"
plutil -insert SchemeName -string DropLink "$ARCHIVE/Info.plist"
plutil -insert ApplicationProperties -dictionary "$ARCHIVE/Info.plist"
plutil -insert ApplicationProperties.ApplicationPath -string Applications/DropLink.app "$ARCHIVE/Info.plist"
plutil -insert ApplicationProperties.CFBundleIdentifier -string it.mabba.DropLink "$ARCHIVE/Info.plist"
plutil -insert ApplicationProperties.CFBundleShortVersionString -string "$VERSION" "$ARCHIVE/Info.plist"
plutil -insert ApplicationProperties.CFBundleVersion -string "$BUILD" "$ARCHIVE/Info.plist"
echo "Archivio: $ARCHIVE ($VERSION, build $BUILD)"
