# Basilical Map Enricher

Matches Wikidata items to OSM objects from a local `.pbf` and exports JOSM files. It produces OSM data for the
Basilical Heritage app (`../basilical_explorer`), a separate project: do not change or build that app from here.

- Rules, reasons, Peter's decisions and the anomaly catalogue: `docs/BUSINESS-LOGIC.md`. Every rule change and
  anomaly gets its section update and catalogue row in the same commit; a rule change also updates the Rules table
  shown in the app (`src/rules.ts`). Name words per language are in `core/src/names.json`;
  a new word or language gets an example there, which runs as a test. Usage: `README.md`.
- Layout: `core` (matcher-core), `cli` (`bme`), `src-tauri`; UI in `src/main.ts`, `src/types.ts`, `src/styles.css`.

## Building and checking

cargo is not on the default PATH; without this a piped grep hides "command not found" and the old binary runs:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --release -p matcher-core
cargo build --release -p matcher-cli
npx tsc --noEmit
npm test                       # the UI's logic kept out of main.ts (src/decided.ts), with Node's test runner
npx tauri build --bundles app
./target/release/bme check ~/Downloads/hungary-261208.osm.pbf   # before every commit: past fixes still hold
```

`bme check` runs the test areas as the app does and checks `regressions.json`, the anomaly catalogue's concrete
outcomes; a new catalogue row with an outcome on a test area gets its expectation there in the same commit.

The version and the App Store build number are set in one place, the root `Cargo.toml` (`[workspace.package]
version`, `[workspace.metadata.app] build`); raise the build for every upload. The crates, Tauri, the User-Agent
and, through `scripts/bundle-version.sh`, the macOS and iOS bundles read them from there: never put a version in
`tauri.conf.json`, `package.json`, the Info.plists or `project.yml`.

Install on this Mac only with `scripts/install-mac.sh`: it builds, replaces `/Applications/Basilical Map Enricher.app`,
removes the build output and unregisters every other copy (old builds, the old name "OSM Wikidata Matcher"), so
Spotlight and Launchpad offer one app, the latest.

App Store / TestFlight build (sandboxed, signed by Xcode for team 57NQ47JRP2; edit `macos/project.yml`, then
run `xcodegen` in `macos/`):

```sh
cd macos && xcodebuild -project BasilicalMapEnricher.xcodeproj -scheme BasilicalMapEnricher -configuration Release \
  -derivedDataPath ../target/xcode -allowProvisioningUpdates build
```

After each Xcode build check the signature: `codesign -dvv "target/xcode/Build/Products/Release/OSM Wikidata
Matcher.app"` must show `Authority=Apple Development` and `TeamIdentifier=57NQ47JRP2`; `adhoc` means Xcode skipped
signing and the app runs without its sandbox (the build step declares its output to prevent this).

iPhone and iPad: `src-tauri/gen/apple/` (edit `project.yml`, then `xcodegen` there). Its build phase is our own
`build-rust.sh`, not Tauri's (that one needs `tauri ios build` running beside Xcode). Check a change in the
simulator with a release build, which embeds the web UI:

```sh
cd src-tauri/gen/apple && xcodebuild -project basilical-map-enricher.xcodeproj -scheme basilical-map-enricher_iOS \
  -configuration release -sdk iphonesimulator -derivedDataPath ../../../target/ios-sim build
```

Install with `xcrun simctl install`, launch with `SIMCTL_CHILD_BME_AUTORUN=1|nocoords|review|tags|create|commons|menu|area|about|rules|names xcrun simctl launch`
(a `settings.json` with `last_pbf` in the app's data container opens the extract). Leave the simulators the Heritage
sessions have booted alone. iOS icons must have no alpha channel: `tauri icon` adds one, flatten them after it.

Sandbox denials while the installed app runs:
`/usr/bin/log stream --style compact --predicate 'eventMessage CONTAINS "basilical-map-enricher" AND eventMessage CONTAINS[c] "deny"'`

Check changes on real data with the CLI, which runs the same core as the app:

```sh
P=~/Downloads/hungary-261208.osm.pbf   # the current extract
./target/release/bme match $P r1491393 --json out.json   # also: --tags, export, features, streets, commons
```

Test areas: Sopron r1491393, Pécs r575380, Veszprém r1078442, Budapest VI r1606101, VIII r1606100, XI r221998,
Salgótarján r1372090, Hegyeshalom r1492745, Bercel r1370504, Nőtincs r1373916, Ludányhalászi r1370512.

Services: QLever is slow on UNION queries; Commons answers bursts with 429, so it is asked only when the user opens
an item.

Uploads: `core/src/oauth.rs` has the OAuth 2 client ids for openstreetmap.org and the test server
(master.apis.dev.openstreetmap.org); try upload changes on the test server first.
