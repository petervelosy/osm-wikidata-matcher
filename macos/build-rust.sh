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
# Debug info stays in the object files (unpacked) so dsymutil can gather it
# into the dSYM App Store Connect asks for; the app itself ships stripped.
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=none \
  CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=unpacked
npx tauri build --target universal-apple-darwin --no-bundle
mkdir -p "$TARGET_BUILD_DIR/$EXECUTABLE_FOLDER_PATH"
cp target/universal-apple-darwin/release/basilical-map-enricher "$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
rm -rf "$DWARF_DSYM_FOLDER_PATH/$DWARF_DSYM_FILE_NAME"
dsymutil "$TARGET_BUILD_DIR/$EXECUTABLE_PATH" -o "$DWARF_DSYM_FOLDER_PATH/$DWARF_DSYM_FILE_NAME"
strip -x "$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
