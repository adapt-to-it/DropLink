#!/bin/sh
set -e
# Build number: timestamp Unix in millisecondi, crescente a ogni build.
BUILD=$(perl -MTime::HiRes=time -e 'printf "%d", time * 1000')
echo "CURRENT_PROJECT_VERSION = $BUILD" > "$(dirname "$0")/../BuildNumber.xcconfig"
echo "Build number set to $BUILD"
