# OSM Wikidata Matcher

A desktop app that finds Wikidata items in a settlement and matches them with
OpenStreetMap objects. You review each match, and it writes a JOSM file that
adds `wikidata`, `wikipedia` and `wikimedia_commons` tags. You check that file
in JOSM and upload it from there. The app never edits OSM itself.

It does the same job as [osm.wikidata.link](https://osm.wikidata.link) without
Overpass. OSM data comes from a local `.osm.pbf` extract (Geofabrik or planet).
Wikidata data comes from [QLever](https://qlever.dev/wikidata), with the
official query service as a fallback.

## Use

1. **Open extract…** and pick a `.osm.pbf` file. The first time you open a file,
   the app indexes its boundaries and every existing `wikidata=*` tag (under a
   second for Hungary). The index is cached.
2. Type a settlement name, pick its boundary, then press **Find matches**
   (about 5 s for a town).
3. Work through **To review**. Keys: `↓`/`↑` move between items, `1`–`8` pick a
   candidate, `A` accepts it, `X` rejects the item, `U` undoes, `J` loads the
   candidate in JOSM through remote control.
4. **Export for JOSM…** fetches the current version of each element from the OSM
   API, adds only the tags the element doesn't have yet, and writes a `.osm`
   file with `action='modify'`. The result dialog suggests a changeset comment
   and can open the file in JOSM.

Your decisions are kept in `~/Library/Application Support/com.basilical.osmwikidatamatcher/decisions.json`
and survive restarts. Once a decision is exported, it isn't offered for export again.

## How matching works

- **Wikidata side:** every item whose coordinates fall inside the boundary.
  For each item the app fetches its labels and aliases, classes (P31), Wikipedia
  sitelinks, Commons category (P373), image (P18), heritage designation (P1435),
  demolition date (P576), and any OSM IDs (P402/P10689/P11693). Each class's OSM
  tags come from P1282, read along the P279 subclass chain.
- **Items set aside:** an item is shown as *Linked* when its Q-id is already
  tagged on any element in the extract. It goes under *Other* when it is a
  person, event, painting and the like, or is recorded as demolished.
- **Candidates:** OSM objects within 300 m (1.5 km for rivers, forests and
  parks) that don't already carry a `wikidata` tag. Each is scored on:
  - name similarity, where words that are common in the area count for less;
  - whether the object's tags fit the item's class tags;
  - distance;
  - a strong bonus for a matching `wikipedia` tag or an OSM ID on Wikidata.
- **Streets and rivers:** the connected pieces that share a name are grouped,
  so one acceptance tags all of them.
- **Wikipedia language:** the country's official language whose `name:xx` most
  often equals `name` in the area. You can override it in the toolbar.
- **Tag values:** these follow the OSM wiki. `wikipedia` uses the local-language
  article. `wikimedia_commons` prefers the item's own Commons category over a
  single file. Existing values on the element are never overwritten.

## Command line

`owm` uses the same core, which is handy for testing and batch runs:

```
cargo build --release -p matcher-cli
./target/release/owm boundaries hungary-latest.osm.pbf sopron
./target/release/owm match hungary-latest.osm.pbf 1491393 [--lang hu] [--json out.json]
./target/release/owm export hungary-latest.osm.pbf 1491393 out.osm --min-score 0.9 --limit 10
```

Note that `export` takes the top suggestions without review; use it only to
test the export.

## Build

Requirements: Rust (rustup) and Node 22.

```
npm install
npm run tauri dev          # development
npx tauri build            # release .app and .dmg in target/release/bundle
cargo test -p matcher-core
```

Linux and Windows builds use the same code. `.github/workflows/build.yml`
builds all three platforms once the repo is pushed to GitHub.

## Layout

- `core/`: the matching library. It covers PBF reading (`pbf.rs`), Wikidata
  (`wikidata.rs`), scoring (`matching.rs`) and the JOSM export (`export.rs`).
- `cli/`: the `owm` command.
- `src-tauri/`: the app's Tauri commands and decision storage.
- `src/`: the UI, written in TypeScript with MapLibre (basemap from OpenFreeMap).
