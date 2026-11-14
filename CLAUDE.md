# OSM Wikidata Matcher

Matches Wikidata items to OSM objects from a local `.pbf` and exports JOSM files. It produces OSM data for the
Basilical Heritage app (`../basilical_explorer`), a separate project: do not change or build that app from here.

- Rules, reasons, Peter's decisions and the anomaly catalogue: `docs/BUSINESS-LOGIC.md`. Every rule change and
  anomaly gets its section update and catalogue row in the same commit. Usage: `README.md`.
- Layout: `core` (matcher-core), `cli` (`owm`), `src-tauri`; UI in `src/main.ts`, `src/types.ts`, `src/styles.css`.

## Building and checking

cargo is not on the default PATH; without this a piped grep hides "command not found" and the old binary runs:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --release -p matcher-core
cargo build --release -p matcher-cli
npx tsc --noEmit
npx tauri build --bundles app
```

Check changes on real data with the CLI, which runs the same core as the app:

```sh
P=../basilical_osm_wikidata_matcher_data/hungary-latest.osm.pbf
./target/release/owm match $P r1491393 --json out.json   # also: --tags, export, features, streets, commons
```

Test areas: Sopron r1491393, Pécs r575380, Veszprém r1078442, Budapest VI r1606101, VIII r1606100, XI r221998,
Salgótarján r1372090, Hegyeshalom r1492745, Bercel r1370504, Nőtincs r1373916, Ludányhalászi r1370512.

Services: QLever is slow on UNION queries; Commons answers bursts with 429, so it is asked only when the user opens
an item.
