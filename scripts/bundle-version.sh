#!/bin/zsh
# Writes the app's version and build number from the root Cargo.toml, their
# one source, into a built Info.plist: the one given, or in an Xcode build phase
# (macOS and iOS) the target's, after it is made; Xcode signs after it.
set -euo pipefail
cargo_toml="${0:A:h}/../Cargo.toml"
section() { awk -v s="[$1]" '$0==s{on=1;next} /^\[/{on=0} on' "$cargo_toml"; }
version=$(section workspace.package | sed -n 's/^version *= *"\(.*\)".*/\1/p')
build=$(section workspace.metadata.app | sed -n 's/^build *= *\([0-9][0-9]*\).*/\1/p')
[[ -n "$version" && -n "$build" ]] || { echo "error: no version or build in $cargo_toml" >&2; exit 1; }
plist="${1:-$TARGET_BUILD_DIR/$INFOPLIST_PATH}"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" -c "Set :CFBundleVersion $build" "$plist"
echo "$plist: $version ($build)"
