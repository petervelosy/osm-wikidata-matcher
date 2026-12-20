# Basilical Map Enricher

A desktop app that finds Wikidata items in a settlement (or other boundary
relation) and matches them with OpenStreetMap objects. You review each match,
then review every change before saving: it either writes a JOSM file or uploads
the changes to OSM itself. It adds only links: `wikidata`, `wikipedia`,
`wikimedia_commons` and the `*:wikidata` keys.

It does the same job as [osm.wikidata.link](https://osm.wikidata.link) without
Overpass. OSM data comes from a local `.osm.pbf` extract (Geofabrik or planet).
Wikidata data comes from [QLever](https://qlever.dev/wikidata), with the
official query service as a fallback.

## Use

The setup (extract, area, options) shows until an area is analysed; afterwards
the area's name at the top left brings it back. On a phone it is a screen of its
own.

1. **Open OSM extract…** and pick a `.osm.pbf` file. The first time you open a file,
   the app indexes its boundaries, the places mapped only as a node and every
   existing `wikidata=*` tag (under a second for Hungary). The index is cached.
2. Type a town, district or county, pick its boundary, then press **Find
   matches** (about 5 s for a town). A town, village, suburb, quarter or
   hamlet mapped only as a node is found too (Keflavík, inside Reykjanesbær):
   the smallest administrative boundary around it is analysed, and the app
   says which. A hiking, cycling, riding or ski route
   can be picked instead: everything within the distance you set (1 km by
   default) of its ways is searched, across every municipality it passes
   (about a minute the first time for a 100 km trail, 10 s after). **Options** sets the Wikipedia language and
   *Also match Wikidata items to OSM by name*.
3. Work through the seven tasks, in order. The button at the top of the list
   shows the current task and opens the others; each task has *To do* and
   *Done*.
   1. **Create Wikidata items from Commons:** Commons categories of things
      here that no Wikidata item knows: houses, streets, statues, plaques,
      schools. *On OSM* (an OSM object matches), *Not on OSM*, *Opened*. Set
      the labels and descriptions in English and in the area's language (the
      title starts in English; move it when it is the local name) and the
      class; **Create on Wikidata** makes the item with your Wikidata account,
      in one edit, filled in from Commons (label, Commons sitelink and
      category, the photos' object locations as coordinates, the area, the
      street address). The first time, the app asks you to log in to
      Wikidata. When Wikidata is busy the app waits and tries again.
      Where a photo was taken from is never used as the item's coordinates;
      the map shows object locations as a filled dot and camera locations as
      hollow rings. Nothing from OSM goes into Wikidata.
   2. **Link Commons categories to Wikidata:** categories whose item exists
      but is not connected: an item naming the category as its Commons
      category, or one with the same address or a like name near the photos.
      **Connect on Wikidata** adds the category to the chosen item, in one
      edit; **None of these** sends the category to task 1.
   3. **Identify mappable things from Wikipedia:** **Read the area's
      articles…** lets an OpenAI model read the town's article, its quarters'
      and lists about it (you tick which), and lists the named things standing
      here: buildings, monuments, parks, natural features. People, companies
      and the town itself are left out. Each thing is checked by its sort
      (building, monument, park, water…), its name and its place: an item is
      it only with the same name (kind words such as "templom" aside), a class
      of that sort and a place here, never on the name alone. A thing whose
      item Wikidata has is done at once: *Already mapped* (an OSM object
      carries the item), *On Wikidata* (an object named like it has no
      `wikidata` yet: it is offered under task 5) or on Wikidata only; **Not
      this item** (`N`) turns the item down. To do: *Check* (an item or a
      Commons category may be it: **This is it**) and *New*. *Check* comes
      first, so nothing is created twice. Set the labels and pick the class,
      tick the facts from the text that are right, and **Create on Wikidata**
      (`L`), or **Not an item** (`N`). The item is located in the area, its
      class, address and facts referenced to the article. OSM objects named
      like it are offered in task 5. Saved finds are checked again when the
      area is opened, without asking OpenAI again.
   4. **Create items for house and vehicle types:** `building:design` values
      here (the Wekerletelep house types: `Á.K.III.`, `F.V.`…) and models of
      vehicles on display that have no Wikidata item. Set the labels and
      descriptions; a house type is an instance of *type of building* and a
      subclass of *building* (or a narrower class you pick), with its OSM tag
      (P1282) and the area. **Create on Wikidata** (`L`), or **Not an item**
      (`N`). Every object of the type then gets `building:design:wikidata` or
      `model:wikidata` in task 6, as do objects of types whose item exists
      already.
   5. **Link OSM to Wikidata:** Wikidata items no OSM object carries yet.
      *Likely match* (one object clearly fits) and *Check*; under them *Not on
      OSM* and *Not mappable* (people, events, things that are gone). Items
      made or connected in tasks 1, 2 and 3 come here too, marked *new*. An
      item not yet on OSM can also be linked to an object you enter by type and
      id, or by its openstreetmap.org link.
   6. **Fill secondary wiki tags on OSM:** links missing on objects already
      linked (Wikipedia, Commons…), and the people, saints and models named
      in OSM names and tags (`name:etymology:wikidata`, `subject:wikidata`,
      `model:wikidata`, `building:design:wikidata`…).
   7. **Extend Wikidata from text:** items with an article or a Commons
      description, including those made from Commons categories in task 1
      (each shows its category). Before anything is read, the item shows
      *what is there now*: its statements on Wikidata and its OSM object's
      tags, and *the texts* (the Wikipedia articles and the Commons
      description), with their size, so you can judge whether a reading can
      add anything. **Extend it from its text** in the other tasks jumps here.
      **Read with OpenAI** (`R`; your key and model, under ⋯ → *OpenAI key…*)
      proposes statements from them: dates, architect, creator, style,
      material, size, address, former names… each with the sentence it comes
      from. Several people or materials become one statement each; a value
      the item already has is shown as present and preselected. Tick the right
      ones and **Add N statements** (`L`), each referenced as imported from
      that Wikipedia or Commons, or **Nothing to add** (`N`).
      - **Model:** `gpt-5.4-mini` by default. It misses facts from one reading
        to the next; `gpt-5.5` found every fact in the measured cases, at a
        higher price. A model OpenAI has withdrawn gives way to the newest
        `gpt-X.Y-mini` the key offers, and the dialog lists the key's models.
      - **Checks:** a measure counts only with its unit in the quote, a date
        named without its year takes the quote's year, and the thing's own
        name or a value the text doubts ("rézlemez?") is never offered.

   Categories opened in QuickStatements by an earlier version stay *Opened*:
   **Check Wikidata now** (`C`) asks Wikidata which item has the category as
   its Commons sitelink (the app also asks when it comes back to the front),
   and **Create on Wikidata** makes the item when the batch never ran.

   Under each item: **Link**, **Not this one**, **Skip**. Keys: `↓`/`↑` move,
   `1`–`8` pick an object or a person, `L` links, `N` not this one, `S` skips,
   `U` undoes, `J` loads the object in JOSM through remote control.
4. **Save… changes** fetches the current version of each element from the OSM API and
   adds only the tags the element doesn't have yet. The review shows every
   changed object with all its tags before and after, and, under **Upload
   XML**, the changeset and the osmChange exactly as they would be uploaded.
   From there:
   - **Save for JOSM…** writes a `.osm` file with `action='modify'` to check
     and upload in JOSM.
   - **Upload to OSM** needs a changeset comment and a login (OAuth 2: the
     browser opens OSM's login, and you paste the code it shows). Just before
     uploading, the versions are read again; if anyone edited an object since
     the review, nothing is uploaded and the review opens with the new state.
     **Test server (copies)** uploads to master.apis.dev.openstreetmap.org
     instead. That server has its own database, so the objects are created
     there as copies, and your decisions stay pending.

Your decisions are kept in `decisions.json` in the app's data folder
(`~/Library/Containers/com.basilical.mapenricher/Data/Library/Application Support/com.basilical.mapenricher/`
for the App Store build) and survive restarts. Once a decision is saved or
uploaded, it isn't offered again. The OSM login is kept in the Keychain.

## How matching works

The rules below are explained, with their reasons and the cases that made them,
in [docs/BUSINESS-LOGIC.md](docs/BUSINESS-LOGIC.md).
In the app, **Rules** in the toolbar shows them as a table.

Wikidata items are collected four ways. The first three always run:

1. **With coordinates:** every item whose coordinates fall inside the boundary.
2. **Without coordinates, but placed here:** items Wikidata links to the
   settlement, or to anything in it (a district, a building, a street). The
   links are located in (P131), location (P276), part of (P361), located on
   street (P669) and headquarters (P159). Bus lines, quarters, companies and
   rooms of a building arrive this way.
3. **Point only on Wikipedia:** articles in the area's Wikipedia whose
   coordinates lie inside the boundary, while their item has none. Only places
   count: buildings, ruins, settlements, natural features, protected areas and
   embassies, not companies, ministries or events. The article's point stands in
   for the item's (*Coordinates only on Wikipedia* in the location filter); an
   item with no class at all is never suggested.
4. **By name only** (optional, the *Also match Wikidata items to OSM by name* box or `--by-name`): every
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
- **Excluded items:** these go under *Not mappable*:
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
- **Candidates for items without coordinates:** objects that share a rare name
  word, a `ref`, or the street address. They must lie inside the place that
  puts the item here: inside its OSM outline (a village, a suburb), within
  300 m of it when it is a street or a building. A point says nothing of how
  far a place reaches, so a place known only by its point (a neighbourhood, a
  town outside the extract) or not in OSM at all (a parish, a museum) hands over
  to the place that contains it on Wikidata (P131). When nothing with a known
  extent contains it (a county's point, a mountain range's line) or it is the
  analysed area itself, all of the area counts. An object counts when any of its points lies there, so a bus route
  through the village is the village's too. They are scored on name, type fit and address, and need a closer name
  match.
- **Candidates for name-only items:** the name must be identical and the class
  must fit the object's tags specifically. These are never auto-suggested, and
  organizations are not matched this way.
- **Scoring:** names are compared with words weighted by rarity in the area. A
  matching `wikipedia` tag or an OSM ID on Wikidata gives a strong bonus. Objects
  that already have a `wikidata` tag are never candidates.
- **Stops:** a stop mapped once per direction is one candidate: the item goes
  on each direction's stop position (as in Budapest and Vienna). The other
  directions are ticked and can be left out; a stop linked in one direction is
  offered the others under *Add links*. Stops of another mode with the same
  name (a bus stop beside a tram stop) are left alone.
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
- **Links only:** the proposed tags are links to Wikidata items, Wikipedia
  articles and Commons files or categories. Wikidata's values (dates, heights,
  names) are never copied into OSM.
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
  and `name` are compared: Sopron's node has `name:la=Scarbantia`; or, whatever
  the names, the other item names the same Commons category. Items with
  no class (P31) are matched as before; the panel says the type was not
  checked.
- **Street relations:** where a street is mapped as a `type=street` relation
  (as the Hungarian community does, e.g. Andrássy út, r18747738), the relation
  is the street: it is the candidate, and tags added to a linked street go to
  it, never to its ways. Its members with role `street` (or none) are its ways;
  houses and addresses are members too and are ignored.
- **Waterway relations:** a `type=waterway` relation stands for its main stream
  (members with role `main_stream` or none) in the same way: the item goes on
  the relation, as the OSM wiki says, never on its ways. Side streams, and ways
  named otherwise than the relation, stay candidates of their own.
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
  `wikimedia_commons`) appear under **Add links**.
- **Links from OSM names** (also under **Add links**): the app also works from
  the OSM side.
  - **What it reads:** text tags (`name:etymology`, `architect`,
    `artist_name`/`artist`, `subject`, `buried`, `operator`, `owner`) and names.
  - **Street names:** the street words are stripped ("Petőfi Sándor utca" →
    Petőfi Sándor, "Johann-Sebastian-Bach-Straße" → Johann Sebastian Bach,
    "Rue Victor Hugo" → Victor Hugo, "Van Goghstraat" → Van Gogh,
    "Strindbergsgatan" → Strindberg). Street words are listed for the major
    European languages, Russian, Ukrainian, Turkish and Greek; a single word
    after a preposition ("Rue de la Gare") is a place, not a person. A lone
    surname ("Kossuth utca") goes through Wikidata family-name items and is
    never marked sure.
  - **Other names:** a run of two or three capitalised words can be a person
    ("Petőfi Sándor Általános Iskola"). On a statue or memorial this means
    `subject:wikidata`, on a tomb `buried:wikidata`, otherwise
    `name:etymology:wikidata`. A museum whose name is a person and museum
    words only ("Varga Imre Gyűjtemény", "Maison natale de Victor Hugo",
    "Musée Rodin") is about that person: `subject:wikidata`. One with a topic
    word ("Kresz Géza Mentőmúzeum") is only named after someone.
  - **Not read:** bus stops, routes and stations, whose names come from a
    street.
  - **Vehicle models:** an aircraft, locomotive, tank or other vehicle on
    display gets `model:wikidata` from `model=*` or a name holding a
    designation (`MiG-21 "Fishbed"`, "MÁV 375 gőzmozdony"), looked up by
    Wikidata label and alias among models of its kind. A `wikidata` that is
    the model rather than the vehicle is offered as `model:wikidata`.
  - **Commons categories without a Wikidata item:** many houses, busts,
    memorials, streets and schools have a Commons category that no Wikidata
    item knows (Sopron: 957 under the town's category). PetScan lists them in
    one request; each is placed by its photos' coordinates (one Commons request
    each, kept 30 days) and offered as `wikimedia_commons=Category:…` for
    the OSM object it shows: a house by its address ("Ógabona tér 28
    (Sopron)"), a street by name, anything else by name nearby. Objects that
    have `wikimedia_commons` or `wikidata` already are left alone. The first
    run in a town takes a minute or two more (Wikimedia allows 200 requests a
    minute). The same categories, placed inside the area, are listed under
    **Create items**.
  - **Lookup and ranking:** exact labels are looked up on Wikidata. Candidates
    are ranked by fitting occupation (architect, artist), citizenship of the
    area's country, being dead (for namesakes) and the number of Wikipedia
    articles.
  - **Several names on one object:** a building with several architects or a
    church with several patron saints has one row per name. Each row lists
    the object's other names for the same key under *Also on this object*;
    the ticked ones are accepted with it, and the export writes them as one
    list (`architect:wikidata=Q1;Q2`).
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
- **Check OSM for new edits** (in the ⋯ menu): reads the edits made since the extract was cut
  and saves them as `hungary-latest.status.json` for `hungary-latest.osm.pbf`:
  in the app's data folder (`status/`), next to the `.pbf` for `bme status`.
  The app takes over a file already next to the extract. Every analysis of
  that extract then applies
  them: newly linked items show as Linked, removed links reopen, and deleted
  objects disappear. The file records which extract it belongs to: a newer
  download under the same name (`-latest`) ignores it and starts afresh at its
  own place in the update feed.
  - **Update feed:** the extract's own update feed (named in the `.pbf`
    header; Geofabrik publishes one change file a day), covering every mapper's
    edits. It runs about a day behind.
  - **Since the feed:** OSM's own hourly and minutely change files fill the
    time from the feed's end to now (about 5 MB an hour, worldwide; kept only
    until the feed catches up).
  - **On opening:** the update also runs when an extract is opened, so edits
    made since it was cut count from the start, from whichever computer.
  - **Your own exports:** the OSM API is asked about the objects you exported
    from this app, so your uploads show at once.
  - `bme status <pbf>` does the same from the command line.
- **Wikipedia language:** the country's official language whose `name:xx` most
  often equals `name` in the area. You can override it in the toolbar.
- **Tag values:** these follow the OSM wiki. `wikipedia` uses the local-language
  article. Without one it offers the article in the most read Wikipedia that
  has one (English first, then German, French, Spanish, Italian and so on),
  ticked when it is English, with the other languages to pick from. `wikimedia_commons` prefers the item's own Commons category over a
  single file. When Wikidata has only an image, opening the item lists the
  image's Commons categories as choices; pick one if it is about this item
  only. Existing values on the element are never overwritten.

## Command line

`bme` uses the same core, which is handy for testing and batch runs:

```
cargo build --release -p matcher-cli
./target/release/bme boundaries hungary-latest.osm.pbf sopron   # also places mapped as a node, with the boundaries around them
./target/release/bme match hungary-latest.osm.pbf 1491393 [--lang hu] [--by-name] [--json out.json]
./target/release/bme match hungary-latest.osm.pbf 2195579 --radius 1000         # along a route relation
./target/release/bme features hungary-latest.osm.pbf 1491393 route_master=bus   # what the extract has
./target/release/bme export hungary-latest.osm.pbf 1491393 out.osm --min-score 0.9 --limit 10
./target/release/bme export hungary-latest.osm.pbf 1491393 out.osm --enrich      # missing tags on linked objects
./target/release/bme export hungary-latest.osm.pbf 1491393 out.osm --secondary   # sure tags from OSM names
./target/release/bme match hungary-latest.osm.pbf 1491393 --tags                 # list tags from OSM names
./target/release/bme check hungary-latest.osm.pbf                                # past fixes still hold (regressions.json)
./target/release/bme status hungary-latest.osm.pbf                               # OSM edits since the extract
./target/release/bme streets hungary-latest.osm.pbf 1606101                      # street relations and their ways' tags
./target/release/bme articles hungary-latest.osm.pbf 1491393 [--lang hu]         # articles in the area without an item
./target/release/bme finds hungary-latest.osm.pbf 1372090 [--read "Title"]       # task 3: the articles, what one names
./target/release/bme finds hungary-latest.osm.pbf 1372090 --recheck finds.json   # the app's saved finds checked again
./target/release/bme facts Q118411873 [--lang hu] [--model gpt-5.5]              # task 7: the texts, what is there now, the facts read
./target/release/bme commons "File:Example.jpg"                                  # an image's visible Commons categories
```

`finds --read` and `facts` read with OpenAI, with the key in `OPENAI_API_KEY`;
without it `facts` shows only the texts and what the item has now.

Note that `export` takes the top suggestions without review; use it only to
test the export.

## Build

Requirements: Rust (rustup) and Node 22.

```
npm install
npm run tauri dev                    # development
npx tauri build                      # release .app and .dmg in target/release/bundle
scripts/install-mac.sh               # build and install in /Applications, replacing every older copy
cargo test --release -p matcher-core
npx tsc --noEmit
npm test                             # the UI's logic kept out of main.ts (src/decided.ts, src/facts.ts)
./target/release/bme check <pbf>     # before every commit
```

The version and the App Store build number are set in one place, the root
`Cargo.toml` (`[workspace.package] version`, `[workspace.metadata.app] build`).
The crates, Tauri, the User-Agent and, through `scripts/bundle-version.sh`, the
macOS and iOS bundles read them from there. Raise the build for every upload.

### Mac App Store and TestFlight

`macos/BasilicalMapEnricher.xcodeproj` wraps the Tauri build for the App Store:
its one build phase (`macos/build-rust.sh`) runs
`tauri build --target universal-apple-darwin --no-bundle` and puts the program
into the app; Xcode adds the icon, the sandbox entitlements and the signature.
Archive and upload it like any Mac app (Product → Archive → Distribute App).
The project is generated from `macos/project.yml` with `xcodegen`; the
version comes from `Cargo.toml`. The sandboxed app keeps its data in
`~/Library/Containers/com.basilical.mapenricher`.

### iPhone and iPad

`src-tauri/gen/apple/basilical-map-enricher.xcodeproj` (scheme
`basilical-map-enricher_iOS`) builds the same app for iPhone and iPad. Its build
phase (`src-tauri/gen/apple/build-rust.sh`) builds the web UI and the Rust
library for the device or the simulator, so Xcode archives it on its own:
choose "Any iOS Device", then Product → Archive → Distribute App. The project is
generated from `src-tauri/gen/apple/project.yml` with `xcodegen`; the version
and build number come from `Cargo.toml`. The bundle ID is the Mac app's, so both are
one App Store Connect record.

On iPhone and iPad:

- **Open extract** picks the `.pbf` in Files (iCloud Drive, On My iPhone…). It
  stays where it is and reopens on the next start.
- **Share JOSM file…** in the review hands the file to the Share sheet: AirDrop
  it to a Mac, or save it to iCloud Drive and open it in JOSM there.
- iPad in portrait shows the list beside the map, with the detail below it. The
  iPhone shows the list, and a tapped item opens with its map; **‹ List** goes
  back.

### Icon

`macos/icon-layers/` holds the icon as three white layers on a 1024 px canvas
(map, pin, link, back to front) for Icon Composer. `macos/icon.svg` and the
icon sets are an interim icon drawn from the same layers on green.

Linux and Windows builds use the same code. `.github/workflows/build.yml`
builds all three platforms on GitHub.

## Layout

- `core/`: the matching library.
  - Reading and matching: PBF reading and the index (`pbf.rs`), Wikidata (`wikidata.rs`), scoring
    (`matching.rs`), tags from OSM names (`secondary.rs`, name words per language in `names.json`).
  - Commons and Wikidata edits: Commons categories (`commons.rs`), creating and editing items
    (`wikimedia.rs`), house and vehicle types (`designs.rs`, `models.rs`).
  - Reading texts with OpenAI: things named in articles (`finds.rs`), facts from texts (`facts.rs`).
  - OSM: edits since the extract (`status.rs`, `live.rs`), saving and uploading (`export.rs`) and
    the OSM login (`oauth.rs`).
- `cli/`: the `bme` command; `check.rs` runs `regressions.json`.
- `src-tauri/`: the app's Tauri commands and decision storage.
- `src/`: the UI, written in TypeScript with MapLibre (basemap from OpenFreeMap). `rules.ts` is the
  Rules table; `decided.ts` and `facts.ts` hold logic tested in `tests/`.
- `docs/BUSINESS-LOGIC.md`: every rule with its reason, Peter's decisions and the anomaly catalogue.
