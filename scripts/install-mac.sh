#!/bin/sh
# Builds the Mac app and installs it as the only copy: /Applications gets the
# new build, and the build output is removed afterwards, so Spotlight,
# Launchpad and "Open With" never offer an older or second copy.
set -e
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

APP="Basilical Map Enricher.app"
DEST="/Applications/$APP"
OUT="target/release/bundle/macos"
LSR=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

npx tauri build --bundles app
# Tauri takes the version from Cargo.toml but uses it as the build number too:
# the build number comes from there as well, and the changed bundle is signed again.
scripts/bundle-version.sh "$OUT/$APP/Contents/Info.plist"
codesign --force --sign - "$OUT/$APP"

# Quit the running copy, so the new one is what opens next.
osascript -e 'quit app id "com.basilical.mapenricher"' 2>/dev/null || true

rm -rf "$DEST"
ditto "$OUT/$APP" "$DEST"

# Everything else that ever registered as this app: build outputs, the app's
# old name, archives and mounted disk images that are gone.
"$LSR" -dump 2>/dev/null |
  grep -E '^path: .*(Basilical Map Enricher|OSM Wikidata Matcher)\.app \(0x[0-9a-f]+\)$' |
  sed -E 's/^path: +//; s/ \(0x[0-9a-f]+\)$//' |
  sort -u | while IFS= read -r p; do
    [ "$p" = "$DEST" ] && continue
    "$LSR" -u "$p" 2>/dev/null || true
  done
rm -rf "$OUT/$APP" "$OUT/OSM Wikidata Matcher.app" "target/xcode/Build/Products/Release/OSM Wikidata Matcher.app"
"$LSR" -f "$DEST"

echo "Installed $DEST ($(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$DEST/Contents/Info.plist"), build $(/usr/libexec/PlistBuddy -c 'Print CFBundleVersion' "$DEST/Contents/Info.plist"))"
