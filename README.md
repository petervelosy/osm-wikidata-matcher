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

The rules below are explained, with their reasons and the cases that made them,
in [docs/BUSINESS-LOGIC.md](docs/BUSINESS-LOGIC.md).

Wikidata items are collected three ways. The first two always run:

1. **With coordinates:** every item whose coordinates fall inside the boundary.
2. **Without coordinates, but placed here:** items Wikidata links to the
   settlement, or to anything in it (a district, a building, a street). The
   links are located in (P131), location (P276), part of (P361), located on
   street (P669) and headquarters (P159). Bus lines, quarters, companies and
   rooms of a building arrive this way.
3. **By name only** (optional, the *Search by name* box or `--by-name`): every
   OSM name in the area is looked up on Wikidata, to find items with no location
   claims at all. This takes about a minute per town. In Sopron and Pécs it found
   only homonyms (films, people, companies), all of which the rules below
   discard.

For each item the app fetches its labels and aliases, classes (P31), Wikipedia
sitelinks, Commons category (P373), image (P18), street address (P6375),
heritage designation (P1435), demolition date (P576), and any OSM IDs
(P402/P10689/P11693). Each class's OSM tags come from P1282, read along the P279
subclass chain.

- **Items set aside:** an item is shown as *Linked* when its Q-id is already
  tagged on any element in the extract.
- **Excluded items:** these go under *Other*:
  - people, paintings, films and other works;
  - teams, periodicals, seasons and terms;
  - brands and retail chains, which go into `brand:wikidata` on OSM;
  - names and disambiguation pages;
  - items recorded as dissolved or demolished (P576), unless the place lives
    on: a village that is now a suburb, a monastery that is now a ruin. Those
    are matched as usual but never suggested outright.
- **Ruins:** `historic=ruins` or `historic=archaeological_site` with
  `ruins=church` (or monastery, castle...) fits the item of a building.
- **Events:** Wikidata files services such as bus routes under "occurrence"
  (event). A class that has OSM tags (P1282) is treated as mappable anyway.
- **Candidates for items with coordinates:** objects within 300 m (1.5 km for
  rivers, forests and parks), scored on name, type fit and distance.
- **Candidates for items without coordinates:** objects anywhere in the area
  that share a rare name word, a `ref`, or the street address. They are scored
  on name, type fit and address, and need a closer name match.
- **Candidates for name-only items:** the name must be identical and the class
  must fit the object's tags specifically. These are never auto-suggested, and
  organizations are not matched this way.
- **Scoring:** names are compared with words weighted by rarity in the area. A
  matching `wikipedia` tag or an OSM ID on Wikidata gives a strong bonus. Objects
  that already have a `wikidata` tag are never candidates.
- **Lines:** a line on Wikidata (`route=bus`) is matched to its `route_master`.
  Where OSM has no master, the line's direction routes (same `route` and `ref`)
  are offered together. A `ref` that appears in the item's name counts as a name
  match. Same-named connected street and river pieces are grouped too.
- **Companies:** an item under business or government agency (Wikidata
  P279*), with no class tags but `office=*` and no heritage designation, is
  linked as `operator:wikidata` (and `operator:wikipedia`), never as
  `wikidata`: the company works from the building, it is not the building
  (Key:wikidata). Buildings with an item of their own can still get it. An
  object already carrying `operator:wikidata` counts as linked; one with the
  company in `wikidata` is pointed out for fixing in JOSM.
- **`start_date`:** from inception (P571) with its precision, per
  Key:start_date: `1876-08-20`, `1848-07`, `1905`, `1850s`, `C18`; day and
  month only from 1583. Ticked when Wikidata has one date. Not for
  institutions (an organisation's inception is its founding, not its
  building's) nor for companies.
- **Coarse coordinates:** an item whose points all lie on whole arc minutes,
  or whose coordinate is referenced to GeoNames (Lsjbot's hills), can be a
  kilometre or more off; its radius widens and the distance counts only beyond
  that error (Isten-hegy, Bercel: 923 m; Homlajt-hegy, Nőtincs: 1,359 m). Such
  points up to 1.5 km over the boundary are fetched too, and kept when an
  object here has the same name and a fitting type.
- **Likely Wikidata duplicates:** when an object nearby whose `name` equals
  the item's label already carries another item, the item is never
  suggested: Wikidata most likely has the thing twice (Várhely, Sopron: the
  hill Q26230587 on the OSM peak, Q25468488 with the Hungarian article, so the
  item was matched to the earthwork's ruin area instead). The detail panel
  links Wikidata's merge page, newer item into the older one. Only the label
  and `name` are compared: Sopron's node has `name:la=Scarbantia`. Items with
  no class (P31) are matched as before; the panel says the type was not
  checked.
- **Street relations:** where a street is mapped as a `type=street` relation
  (as the Hungarian community does, e.g. Andrássy út, r18747738), the relation
  is the street: it is the candidate, and tags added to a linked street go to
  it, never to its ways. Its members with role `street` (or none) are its ways;
  houses and addresses are members too and are ignored.
- **Secondary tags:** these come from the item's claims. Each starts ticked
  unless noted:

  | OSM key | Wikidata source |
  |---|---|
  | `name:etymology:wikidata` | named after (P138); unticked when it equals `subject:wikidata` |
  | `artist:wikidata` | creator (P170) |
  | `architect:wikidata` | architect (P84) |
  | `subject:wikidata` | commemorates (P547), else depicts (P180), else main subject (P921) |
  | `buried:wikidata` | people whose place of burial (P119) is this item; tombs and graves only, never cemeteries |
  | `operator:wikidata` | operator (P137); unticked, because historical values linger on Wikidata, unless start/end times (P580/P582) show which operators are current: then those are ticked |
  | `owner:wikidata` | owned by (P127); the same as operators |
  | `network:wikidata` | lines only (class tags `route=*`/`route_master=*`): transport network (P16), else part of (P361), keeping only values that are transport networks (Q924286); P361 also names boulevards and World Heritage sites |

  `operator:wikidata`, `owner:wikidata` and `network:wikidata` each come with
  their `*:wikipedia` row: the articles, in the primary language, of the items
  ticked above it. It is ticked with them when every one has an article, and
  left out when one has none. A company matched as an operator gets
  `operator:wikipedia` from its own article, ticked the same way as
  `wikipedia`.

  A tag with several Wikidata items shows one checkbox per item, each linked to
  its Wikidata page, with the years it held the role; ended ones are greyed.
  Lists of more than three values start unticked. Items that are already linked
  but whose OSM object lacks some of these tags (or `wikipedia` /
  `wikimedia_commons`) appear under **Add tags**.
- **Tags from OSM names** (the second list mode): the app also works from
  the OSM side.
  - **What it reads:** text tags (`name:etymology`, `architect`,
    `artist_name`/`artist`, `subject`, `buried`, `operator`, `owner`) and names.
  - **Street names:** the street words are stripped ("Petőfi Sándor utca" →
    Petőfi Sándor, "Johann-Sebastian-Bach-Straße" → Johann Sebastian Bach). A
    lone surname ("Kossuth utca") goes through Wikidata family-name items and is
    never marked sure.
  - **Other names:** a run of two or three capitalised words can be a person
    ("Petőfi Sándor Általános Iskola"). On a statue or memorial this means
    `subject:wikidata`, on a tomb `buried:wikidata`, otherwise
    `name:etymology:wikidata`.
  - **Not read:** bus stops, routes and stations, whose names come from a
    street.
  - **Lookup and ranking:** exact labels are looked up on Wikidata. Candidates
    are ranked by fitting occupation (architect, artist), citizenship of the
    area's country, being dead (for namesakes) and the number of Wikipedia
    articles.
  - **One decision per object:** the same text can mean different things on
    different objects (not every Schmiedgasse honours a Mr Schmied). A street
    counts as one object: its same-named ways within about 60 m of each other.
    When part of a street already has `name:etymology:wikidata`, the rest are
    offered the same value. A street relation is one object on its own: its
    ways get no rows, and if they carry an etymology the relation lacks, the
    relation is offered it. Same-named ways right next to a street relation
    but missing from it get nothing new either.
  - **Saints and other aliases:** names are looked up among Wikidata's
    aliases as well as its labels, and a capitalised name followed by
    lowercase words is tried as it stands: "Szent András apostol templom"
    finds St Andrew, labelled "András apostol" with "Szent András" (a
    disambiguation page's label) as an alias. No language's words are listed:
    such runs and alias hits count only for a person (Q5) or a saint (P411,
    canonization status, which takes in archangel Michael). An alias sharing
    no word with the label (a nickname: "Da Vinci") is never sure.
    Operators and owners are not looked up among aliases: those of "BCA" or
    "One" are concepts and songs.
  - **Stable rows:** a street is keyed by its lowest OSM id, so a decision
    finds its row again although the extract is read in parallel.
  - **Names borrowed from a street are skipped:** "Kodály Zoltán Utcai Óvoda"
    is the kindergarten of Kodály Zoltán Street.
  - **Linked tab:** objects that already carry one of these keys, with the
    value's name.
  - **Export:** all ticks from both modes go into the same file. An object
    getting both a `wikidata` match and an `operator:wikidata` gets both.
- **Update status from OSM:** reads the edits made since the extract was cut
  and saves them next to the `.pbf` (`hungary-latest.osm.pbf` →
  `hungary-latest.status.json`). Every analysis of that extract then applies
  them: newly linked items show as Linked, removed links reopen, and deleted
  objects disappear.
  - **Update feed:** the extract's own update feed (named in the `.pbf`
    header; Geofabrik publishes one change file a day), covering every mapper's
    edits. It runs about a day behind.
  - **Your own exports:** the OSM API is asked about the objects you exported
    from this app, so your uploads show at once.
  - `owm status <pbf>` does the same from the command line.
- **Wikipedia language:** the country's official language whose `name:xx` most
  often equals `name` in the area. You can override it in the toolbar.
- **Tag values:** these follow the OSM wiki. `wikipedia` uses the local-language
  article. `wikimedia_commons` prefers the item's own Commons category over a
  single file. When Wikidata has only an image, opening the item lists the
  image's Commons categories as choices, each with an **Open on Commons**
  button; pick one if it is about this item only. Existing values on the element are never overwritten.

## Command line

`owm` uses the same core, which is handy for testing and batch runs:

```
cargo build --release -p matcher-cli
./target/release/owm boundaries hungary-latest.osm.pbf sopron
./target/release/owm match hungary-latest.osm.pbf 1491393 [--lang hu] [--by-name] [--json out.json]
./target/release/owm features hungary-latest.osm.pbf 1491393 route_master=bus   # what the extract has
./target/release/owm export hungary-latest.osm.pbf 1491393 out.osm --min-score 0.9 --limit 10
./target/release/owm export hungary-latest.osm.pbf 1491393 out.osm --enrich      # missing tags on linked objects
./target/release/owm export hungary-latest.osm.pbf 1491393 out.osm --secondary   # sure tags from OSM names
./target/release/owm match hungary-latest.osm.pbf 1491393 --tags                 # list tags from OSM names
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
