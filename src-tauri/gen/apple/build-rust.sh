#!/bin/zsh
# Xcode build phase: builds the Rust library (frontend embedded) for the
# device or the simulator and puts it where the project links it from. Tauri's
# own phase needs `tauri ios build` running beside Xcode; this one archives
# from Xcode alone, like macos/build-rust.sh.
set -euo pipefail
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
# Xcode doesn't read the shell profile: take node from nvm when there is one.
if [[ -s "$HOME/.nvm/nvm.sh" ]]; then source "$HOME/.nvm/nvm.sh" && nvm use --silent default; fi
if [[ "$PLATFORM_NAME" == iphonesimulator ]]; then target=aarch64-apple-ios-sim; else target=aarch64-apple-ios; fi
if [[ "$CONFIGURATION" == release ]]; then profile=(--release); dir=release; else profile=(); dir=debug; fi
# cc builds C code (ring) for the target from Xcode's SDK and deployment target.
unset ARCHS CC CXX LD
export IPHONEOS_DEPLOYMENT_TARGET
cd "$SRCROOT/../../.."
npm run build
cargo build --lib -p basilical-map-enricher --target $target $profile --features tauri/custom-protocol
mkdir -p "$SRCROOT/Externals/arm64/$CONFIGURATION"
cp "target/$target/$dir/libbasilical_map_enricher_lib.a" "$SRCROOT/Externals/arm64/$CONFIGURATION/libapp.a"
