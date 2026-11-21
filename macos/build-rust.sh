#!/bin/zsh
# Xcode build phase: builds the universal program with Tauri (frontend
# embedded) and puts it where Xcode expects the app's executable.
set -euo pipefail
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
# Xcode doesn't read the shell profile: take node from nvm when there is one.
if [[ -s "$HOME/.nvm/nvm.sh" ]]; then source "$HOME/.nvm/nvm.sh" && nvm use --silent default; fi
# cargo builds both architectures itself; C code (ring) gets Xcode's SDK and
# the app's deployment target.
unset ARCHS CC CXX LD
export MACOSX_DEPLOYMENT_TARGET
cd "$SRCROOT/.."
npx tauri build --target universal-apple-darwin --no-bundle
mkdir -p "$TARGET_BUILD_DIR/$EXECUTABLE_FOLDER_PATH"
cp target/universal-apple-darwin/release/basilical-map-enricher "$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
