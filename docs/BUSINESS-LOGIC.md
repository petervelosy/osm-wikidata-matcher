# Business logic and decisions

What the matcher does, why, and the cases that made each rule. The README says how to use the tool; this file
says why it behaves as it does, so that a rule is not undone without knowing what it was for.

**Standing rule:** every anomaly found in use becomes an entry in the catalogue below, with the change it led to
and the test or measurement that pins it, in the same commit as the fix. A rule changed here is also changed in
the app's Rules table (`src/rules.ts`), a short form of sections 2 to 6 for the mapper.

Sources of truth, in order: the OSM wiki for what a tag means and how its value is written; Wikidata's own
statements for what an item is; measurement on real extracts (Sopron r1491393, Pécs r575380, Veszprém r1078442,
Budapest districts VI r1606101, VIII r1606100, XI r221998) before a heuristic is added or changed.

## 1. Decisions made by Peter

| Decision | Why |
|---|---|
| Named Basilical Map Enricher, bundle `com.basilical.mapenricher` (from 19 November; before: OSM Wikidata Matcher) | OpenStreetMap and Wikidata are trademarks of the OSM Foundation and the Wikimedia Foundation; a product name must not suggest it is theirs |
| Without a local article, `wikipedia` is still offered in the most read language first; English is ticked, other languages not | an English, German, French or Italian article helps many readers, and a foreign one nudges mappers to translate it |
| iPhone and iPad from the same code, with the Mac app's bundle ID (from 19 November) | one App Store Connect record for Mac, iPhone and iPad |
| On iPhone and iPad the extract is picked from Files; the JOSM file goes to the Share sheet | JOSM does not run there: most mappers AirDrop the file to a Mac or keep it in iCloud Drive; no file juggling inside the app |
| The iPhone layout is reworked now, not after the iPad | both ship to TestFlight together |
| About box with the version and the Basilical e.U. imprint (as in the Heritage app), and a note that the app is not affiliated with the OSM or Wikimedia foundations | the company is named wherever the app is |
| Local `.pbf` extract instead of Overpass | Overpass is unresponsive to large queries, even for one town |
| Tauri (Rust core, web UI) | a Mac app now, Linux and Windows later from the same code |
| QLever first, WDQS as fallback | QLever answers bulk queries WDQS times out on |
| Every change is reviewed in the app (all tags before and after, and the upload XML), then saved for JOSM or uploaded directly (from 15 November; before: JOSM only) | Peter wants to see everything that is saved; a direct upload also works where JOSM does not, such as on an iPad |
| The changeset comment starts empty and must be written | each upload is described by the mapper |
| A test-server switch (master.apis.dev) | the upload is tried where nothing is real; that server has its own database, so it gets copies |
| Match *everything that can be localized* | bus lines, quarters, companies, not only items with coordinates |
| One decision per OSM object for tags from names | the same text can mean different people ("not every Schmiedgasse honours Stephan Schmied") |
| Street relations carry the street's tags, never their ways | the Hungarian community maps streets as `type=street` relations (Andrássy út, r18747738) |
| Status of the extract kept in `<name>.status.json` (app: data folder; CLI: next to the extract) | edits made since the extract was cut show up as linked |
| Classless items are matched like any other | many Wikidata items have no P31; holding them all back cost good matches |
| Patron saints go to `name:etymology:wikidata` | `patron_saint:wikidata` is rare (152 uses); the Heritage app reads saints through Wikidata P825 and `name:etymology:wikidata` |
| Language independence | rules must not list words of one language where Wikidata's data can decide |
| Only links are written to OSM, never Wikidata's values (`start_date` was dropped) | Wikidata is CC0, but much of it comes from sources whose terms OSM cannot accept, so OSM does not copy data from it |
| TestFlight and the Mac App Store through an Xcode project wrapping the Tauri build (`macos/`) | Xcode's automatic signing and Organizer upload, as for the Heritage app; the store requires the App Sandbox |
| No Overpass, for anything | its slowness is why this tool exists; the status uses OSM's replication diffs instead |
| One stop item may go on several stops: its other directions are offered, ticked, and can be left out (21 November) | Budapest and Vienna map a stop once per direction and put the item on each stop position, hardly ever on the `stop_area` (§ 2.9) |
| `model:wikidata` for vehicles on display (21 November) | the OSM wiki approves it for aircraft, locomotives and tanks; their `wikidata` belongs to the one vehicle, and is often the model by mistake (§ 4.5) |
| A vehicle's `wikidata` holding its model is not moved to `model:wikidata` (22 November) | exports never remove or overwrite tags; the model is only added beside it (§ 4.5) |
| The rules are shown in the app as a table (Rules, beside About; 22 November), with every language's name words and examples | the mapper sees why a match is suggested or a tag offered; all languages are listed, as the area's language need not be the mapper's |
| Name words are kept per language in one data file (22 November) | the table shows exactly what the matcher uses, and the rules can later be extended per language |
| The image's Commons categories are offered, the mapper picks | checking whose a category is cost 4–5 rate-limited requests per analysis and was still wrong one time in four; a person sees it at a glance |

## 2. Wikidata items to OSM objects

### 2.1 Which items are fetched

- **With coordinates:** items whose P625 lies in the area's bounding box.
- **Without coordinates:** items tied to the settlement or to anything in it through P131 (located in), P276
  (location), P361 (part of), P669 (street), P159 (headquarters). This is how bus lines, quarters and companies
  come in. Their candidates must lie inside the place that puts them here (`located_via`): inside its OSM outline;
  within 300 m of it when it is mapped as a street or a building. Any other place (only a `place` point, a point on
  Wikidata, nothing at all) hands over to its own P131: a point says nothing of how far a place reaches, and villages
  and neighbourhoods can be large (Peter rejected radii by place type as too strict). Where nothing of known extent
  contains it (a county's point, a boundary the extract cuts, a mountain range's line) or the place is the analysed
  area itself, anywhere in the area. Any point of an object counts: bus routes and streams run through villages.
- **By name only (optional, slow):** items with no location claim whose label equals an OSM name in the area.
  Measured in Sopron and Pécs it yields mostly homonyms (films, companies' branches), so it is off by default and
  never auto-suggested.

### 2.2 Which items are set aside

- **Linked:** the Q-id is already on an OSM object (`wikidata=*`, or `operator:wikidata=*` for companies).
- **Excluded** (`EXCLUDED_ROOTS` in `wikidata.rs`): humans, paintings, taxa, literary and audiovisual works,
  periodicals, brands, chains and trademarks (they go in `brand:wikidata`), Wikimedia pages, names.
- **"Occurrence"** is excluded only when the class has no OSM tags (P1282): Wikidata files bus routes under it.
- **"Organization"** is excluded only for items found by name: a company of that name is the brand of the branch
  here, not the branch.
- **Dissolved or demolished (P576):** shown under *Other*, unless the place lives on in what OSM maps today.
  P576 on a village is the year it joined the town; on a monastery, the year the order left. The village is now a
  suburb (`place=quarter`), the monastery a ruin. So an item under settlement (Q486972), architectural structure
  (Q811979), archaeological site (Q839954) or ruins (Q109607) is matched like any other item. A destroyed building
  (Q19860854) is gone, unless it is also a ruin (Wikidata files church ruins under destroyed building). Companies,
  routes, electoral units, counties and districts stay under *Other*: their roots are none of these (an electoral
  district is a "geographic location", so that root is too broad). Items that live on are never *Suggested*:
  whether the suburb, the ruin or the successor building is the same thing is for a person to say, and the detail
  panel shows the P576 year with that question. With no candidate, they stay under *Other*.

### 2.3 Item kinds

`item_kind()` in `matching.rs`:

- **Company:** under business (Q4830453) or government agency (Q327333), no class tags but `office=*`, no
  heritage designation. Linked as `operator:wikidata` (+ `operator:wikipedia`), never `wikidata`: the company
  works from the building, it is not the building (Key:wikidata, "the tag is about the feature"). The Heritage
  app reads a company's item in `wikidata` as the building's (its anomaly #15, Bundesrechenzentrum). Hotels,
  restaurants and shops are businesses too but have tags of their own, so they stay things; a listed building of
  a company is the building.
- **Organisation:** under organization (Q43229): schools, museums, universities. `wikidata` on their amenity is
  right.
- **Thing:** everything else.

### 2.4 Candidates and scoring

- **Pool, with coordinates:** objects within 300 m, 1.5 km for big things (peaks, lakes, parks...).
- **Pool, without coordinates:** objects anywhere in the area sharing a rare name word, the `ref`, or the street
  address (P6375); objects Wikidata points at (P402, P10689, P11693).
- **Skipped:** objects already carrying the link key for another item ("not ours to change"); a building with
  its own item can still get its operator.
- **Name:** IDF-weighted word similarity, common words of the area weigh less (`NameScorer`). Measured fix for
  "Soproni Múzeum" matching the wrong museum.
- **Type:** the item's class tags (P1282 along P279*) against the object's tags. Any `place=*` fits any place;
  hill and peak are one; `route=bus` matches `route_master=bus`.
- **Ruins:** Hungary maps a ruined church or monastery as `historic=ruins` or `historic=archaeological_site` with
  `ruins=church|monastery|castle` (taginfo, Nov 2026: 2,238 `ruins=*`, 944 `historic=ruins`, 710
  `historic=archaeological_site`; only 3 `ruins:amenity`). For items of structures, archaeological sites, ruins,
  and dissolved settlements, such an object fits fully when `ruins=*` names the item's kind (`ruins=church` for
  `building=church`), otherwise like a generic building (0.6). A living quarter does not fit a ruin (Tettye,
  Pécs, picked up "Tettyei rom").
- **Score:** with a distance `0.55 name + 0.25 type + 0.20 exp(-d/80 m)`; without, `0.6 name + 0.25 type
  + 0.15 address`. Wikidata pointing at the object scores 1; the same Wikipedia article adds 0.4.
- **Suggested** when the best is ≥ 0.7 and leads the second by ≥ 0.12, the item was not found by name only, and
  no likely duplicate stands nearby (§ 2.6). Otherwise *Unsure*.
- **Shared suggestions:** when one object is the clear pick for several items (two statues of the same saint),
  only the far better item stays suggested (`demote_shared_suggestions`).

### 2.5 Coarse coordinates

Lsjbot imported thousands of hill items from GeoNames. Their points are off in two ways:

- **Rounded** to whole arc minutes: up to half a minute in each axis, about 1.1 km at 47° N (Isten-hegy, Bercel:
  923 m). When every coordinate of an item lies on the minute grid in both axes (a precise point does so once in
  millions), `coarse_slack_m()` gives that error.
- **Misplaced** at arc-second precision (Homlajt-hegy, Nőtincs: 1,359 m east). Caught by the source: the P625
  statement is referenced to GeoNames (stated in or imported from Q1194038); the error allowed is
  `GEONAMES_SLACK_M`, 1.5 km.

Either way the search radius becomes at least the error + 400 m and distance counts only beyond the error; the
reason shown keeps the real distance and names the cause.

**Over the boundary:** such a point can lie in the neighbouring settlement (Homlajt-hegy's does). Items are
therefore fetched from the area widened by 1.5 km; a point outside the boundary is kept only when it comes from
GeoNames, and then only with a candidate inside the area of the same name (≥ 0.9) and a fitting type. Without the
last condition Szanda's item found Szanda's postal-code boundary from Bercel.

### 2.6 Likely Wikidata duplicates

When an object nearby whose `name` equals the item's label (similarity ≥ 0.9) already carries another item,
Wikidata most likely has the thing twice. The item is held back from *Suggested* and the panel links Wikidata's
merge page, newer item into the older one. Only the label and `name` are compared: aliases and `name:xx` bring
the Roman town onto the modern one (Sopron's node has `name:la=Scarbantia`).

### 2.7 Lines

- A line is matched to its `route_master`; the direction routes under a matched master are dropped from the
  candidates (`drop_routes_under_masters`).
- Where OSM has no master (Pécs), the direction routes with the same `route` and `ref` are offered together.
- A `ref` appearing in the item's name ("13-as busz", `ref=13`) counts as a 0.85 name match, only with a fitting
  type. One-character refs ("7") are allowed.

### 2.8 Street relations

A `type=street` relation stands for its street: it replaces its ways in the candidate pool, its type is judged by
its ways' `highway=*`, and tags added to a linked street go to it (`targets`), never to its ways. Members with role
`street` or none are its ways; houses and addresses are members too (roles `house`, `address`) and are ignored, or
a school's tags went to the street. Measured in Budapest: 601 street relations, 399 with `wikidata`; 98 with
`wikidata` on some ways as well, 6 only on the ways (then the relation is offered it).

### 2.9 Stops in both directions

A stop is mapped once per direction, and Wikidata's item for it goes on each. Measured on the 19 November
extracts: in Hungary 107 stop items sit on two or more stop positions or platforms of one kind (Budapest: 54 with
a `stop_area` per direction, so no relation holds both; 19 with one shared `stop_area`); in Vienna 392 (302 on
two, up to seven), against 11 `stop_area` relations carrying `wikidata` although 1,374 hold both directions.
The directions lie a median 39 m apart in Hungary (90 % within 90 m) and 49 m in Vienna (all within 195 m).

- **One candidate:** a stop position or platform takes in the same-named stops of the same kind and modes within
  200 m (`STOP_SPREAD_M`); each extra one is optional, shown ticked, and can be left out. More than 8 are a
  terminus's bays (Népliget: 25 platforms), not directions, and stay apart.
- **Same modes only:** Vienna's tram stop items leave the bus and U-Bahn stops of the same name alone (308 of 313
  untagged same-named stops beside a linked one were another mode).
- **Stop positions first:** when the best candidate is a stop position, the same stop's platforms and `stop_area`
  are no rival for the lead (Budapest IX: 7 stop items from ambiguous to suggested).
- **Linked in one direction only:** the stop's other directions without the item join the targets of *Add tags*,
  ticked and optional (Hungary 24 such items, Vienna 5).

## 3. Tags proposed for an item

| Key | From | Ticked |
|---|---|---|
| `wikidata` | the item (`operator:wikidata` for a company) | always |
| `wikipedia` | the sitelink in the area's language (OSM wiki: local language); without one, the most read Wikipedias first (en, de, fr, es, it, ru, ja, zh, pt, pl, nl), then the rest alphabetically; the other languages as alternatives | when the local article exists, or else an English one |
| `wikimedia_commons` | Commons category (P373), else image (P18): the wiki prefers the object's category. Without P373, opening the item asks Commons for the image's visible categories (one cached request, `commons.rs`) and adds them as choices; the file stays the default | yes |
| `name:etymology:wikidata` | named after (P138) | yes, unless equal to `subject:wikidata` |
| `artist:wikidata` | creator (P170) | yes |
| `architect:wikidata` | architect (P84) | yes |
| `subject:wikidata` | commemorates (P547), else depicts (P180), else main subject (P921) | yes |
| `buried:wikidata` | people whose place of burial (P119) is the item; tombs and graves only, never cemeteries | yes |
| `operator:wikidata` | operator (P137) | only when start/end times tell the current ones |
| `owner:wikidata` | owned by (P127) | as operators |
| `network:wikidata` | lines only: transport network (P16), else part of (P361) | yes |
| `operator:`/`owner:`/`network:wikipedia` | the articles of the items ticked above, in the area's language | when every ticked item has one |

- **Lists:** more than three values start unticked (a catalogue more than a subject).
- **Several items in one tag** are ticked one by one, each linked to Wikidata, with the years it held the role
  (P580/P582 qualifiers); ended ones are greyed. Veszprém's bus lines list Balaton Volán (–2014), ÉNYKK
  (2015–2018) and V-Busz (2019–): only V-Busz starts ticked.
- **Networks:** only values that are transport networks (P31/P279* Q924286). Both P16 and P361 also name bus
  companies, boulevards a tram runs along (Nagykörút) and World Heritage sites.
- **Links only:** every key above is a link (an item, an article, a Commons file or category). Wikidata's values,
  such as dates, heights or names, are never proposed, and the export drops any other key (`export::is_link_key`).
- **Never overwritten:** an existing OSM value is kept and shown; the export adds only what is missing.
- **Linked items lacking tags** appear under *Add tags*; the tags go to their `targets`.

## 4. Tags from OSM names (secondary tags)

The second mode works from the OSM side: names and text tags become `*:wikidata` tags.

### 4.1 What is read

- `architect=*`, `artist_name=*`/`artist=*`, `subject=*`, `buried=*`, `operator=*`, `owner=*`, `name:etymology=*`.
- Names: a street's name without its street word gives the namesake; other names are searched for runs of two
  to four words that may be a person (§ 4.3). Graves give `buried:wikidata`, memorials and artworks
  `subject:wikidata`, everything else `name:etymology:wikidata`.
- **Museums about a person** give `subject:wikidata` (the OSM wiki lists `tourism=museum` under
  Key:subject:wikidata; Hungarian museums carrying either key: 15 `subject:wikidata`, 5 `name:etymology:wikidata`).
  The name must be the person and museum words only (`museum_words`: múzeum, gyűjtemény, emlékház, Haus, musée,
  maison natale, casa museo, дом-музей…), with fillers between them ("és", "national", "de"): "Varga Imre
  Gyűjtemény", "Maison natale de Victor Hugo", "Beethoven-Haus". A topic word means the museum is only named after
  someone and keeps `name:etymology:wikidata`: "Kresz Géza Mentőmúzeum" (ambulances), "Völgyes Ferenc
  Helytörténeti Gyűjtemény" (local history). A single word after a preposition is a place or a thing ("Museo del
  Prado", "Musée du Louvre"); without one it is a surname ("Musée Rodin"). A museum linked under either key gets
  nothing new. Glued German names ("Goethehaus") are not split: "Stadtmuseum" and "Bergbaumuseum" would become
  surnames.
- Existing `*:wikidata` keys give *Linked* rows.

### 4.2 Objects

- **One row per object:** a street counts as one object: its same-named ways whose bounding boxes, widened by 30
  m, touch (shared end nodes over-split dual carriageways and roundabouts). Two "Kossuth utca" in merged villages
  stay two.
- **Street relations** are one object on their own; their ways get no rows. Same-named ways within 30 m of a
  street relation but not in it belong to that street: they get nothing new (a stray Váci út way was offered the
  surname "Váci"; the relation names the town Vác).
- **Partly tagged streets:** when some ways have `name:etymology:wikidata`, the rest are offered the same value.
- **Several names, one key:** each name on an object is its own row (`architect=A;B`, "Szent Péter és Szent Pál
  Székesegyház"). A row lists the object's other open rows for the same key, ticked when confident, each with its
  own candidate; accepting the row accepts the ticked ones too, each as its own decision. Not every sibling is
  right ("Pécsi József" beside "József Nádor"), so they can be unticked.
- **Stable keys:** a street is keyed by its lowest OSM id; the extract is read in parallel and decisions are keyed
  by `primary|key|text`.
- **Names borrowed from a street are skipped:** bus stops, routes, highways, objects named like their
  `addr:street`, and names holding a street adjective ("Kodály Zoltán Utcai Óvoda" is the kindergarten of Kodály
  Zoltán Street).

### 4.3 Lookups

- **Labels and aliases** in the area's language and `mul`. Aliases matter for saints: "Szent András" is a
  disambiguation page's label and St Andrew's alias; his label is "András apostol".
- **Capitalised runs** ("Petőfi Sándor"), and a capitalised name followed by lowercase words as it stands
  ("András apostol", "Mihály arkangyal"). No language's words are listed.
- **Who counts:** names (and runs with lowercase words) count only for a person (Q5) or a saint (P411,
  canonization status, which takes in archangel Michael; a painting titled "Mihály arkangyal" does not).
- **Aliases sharing no word with the label** (nicknames: "Da Vinci" for a Ukrainian soldier) lose 0.25 and are
  never sure.
- **Operators and owners** are not looked up among aliases: those of "BCA" and "One" are a concept and a song.
- **Surnames** go through family-name items (P734), top 5 people by sitelinks; never sure.
- **Excluded:** disambiguation pages, categories, family and given names.
- **Architects and artists:** the person's occupations are checked against architect (Q42973) and the artist
  roots (Q483501, Q3391743, Q108289408, Q1294787; sculptors were missing before the last two).
- **Sure** when not a surname, score ≥ 0.55 and a single candidate or a lead ≥ 0.15.

### 4.4 Languages

The word lists are kept per language in `core/src/names.json` (`names.rs`), which the matcher and the app's Rules
table both read; each language's examples there are tests (`language_examples`), and the table shows them with
what is looked up. They cover Hungarian, German, English, Dutch, the Scandinavian languages, Finnish,
French, Spanish, Catalan, Italian, Portuguese, Romanian, Polish, Czech, Slovak, the South Slavic languages,
Russian, Ukrainian, Bulgarian, Turkish and Greek. Names in scripts without spaces (Chinese, Japanese) are not
split.

- **Street word last** (`street_after`): "Petőfi Sándor utca", "Baker Street", "Atatürk Caddesi".
- **Street word first** (`street_before`), prepositions and articles after it dropped: "Rue Victor Hugo",
  "Calle de Miguel de Cervantes", "Aleja Jana Pawła II". After a preposition a single word is a place or a thing,
  not a surname: in Luxembourg City 71 of 85 such rows were "Rue de la Gare", "Place de Metz", "Rue d'Amsterdam".
- **Glued** (`glued`), on the last word: "Goethestraße", "Van Goghstraat", "Strindbergsgatan". Scandinavian street
  words take the name in the genitive, so its s is dropped ("Karl Johans gate" → Karl Johan).
- **Slavic and Russian street names in the genitive** ("Jana Pawła II", "улица Пушкина") are looked up as they
  stand and rarely match a label; Russian adjective names ("Пушкинская улица") never do.
- **Other names mentioning a street** (`road_words`, with the cases a school or stop takes them in: "ulicy", "на
  улице"; glued German and Dutch ones too): the person is the street's namesake, so nothing is looked up. Words
  that are common words elsewhere ("via", "place", "plaza", "tie") are left out. Hungarian also marks it with an
  adjective ("Utcai", `street_adjectives`).

### 4.5 Vehicle models

Vehicles on display (`historic=aircraft|locomotive|railway_car|wagon|tram|tank|cannon|vehicle|ship|boat`, or the
same as `memorial=*`) get `model:wikidata`, the OSM wiki's key for the model (approved; Key:model:wikidata), in
`models.rs`.

- **Text:** `model=*`, else the name, when it holds a designation (a number and a letter: "MiG-21", "MÁV 375";
  "Phoenix" and "1" are a vehicle's own name). Dropped: what follows a comma (a registration: "An-2, HA-MHI";
  "MÁV 375,1032"), quotes and brackets (nicknames: `MiG-21 "Fishbed"`), trailing lowercase words (type words in
  any language: "gőzmozdony", "main battle tank"), and a suffix or noun after the number ("T-34-es", "T34-Panzer").
  Every leading run of words holding the designation is tried ("MiG-21 Bisz 75A" → "MiG-21", "MiG-21 Bisz"…).
- **Spellings:** Wikidata writes en dashes ("MiG–21"), a dash between letters and number ("T-34" for "T34"),
  and mixed case ("An-24" for "AN-24"); underscores in `model=*` are spaces. Rolling stock classes carry a class
  word: "MÁV 424 sorozat", "MÁV 424 class", "Baureihe 52", "řada 498".
- **Lookup:** exact label or alias in the area's languages and `mul`, among items that are models: vehicle model,
  product model, product family, aircraft model and type, tram, truck, artillery, radar, combat and military
  vehicle models, ship class (`MODEL_ROOTS`; Wikidata files locomotive classes under the first two, aircraft and
  tank models only under product family).
- **Ranking:** label 0.6, alias 0.5, +0.05 a word for longer texts; +0.3 for a model of the vehicle's kind ("T-34"
  is a tank and a Beechcraft trainer), −0.2 otherwise; up to +0.2 for Wikipedia articles (Wikidata often has a
  family with the articles beside a bare item of the same label: MiG–21, 60 articles; MiG-21, 1). Below 0.4 a
  candidate is dropped ("V60,003", a locomotive, is no Volvo V60). Sure at 0.8 with a lead of 0.15, counted
  before the score is capped at 1.
- **`wikidata=*` holding a model:** offered as `model:wikidata` (0.95). The wrong `wikidata` stays: nothing is ever
  removed (§ 3), and Peter decided on 22 November not to move it either (29 such vehicles in Hungary).
- **Existing `model:wikidata`** gives a *Linked* row.

## 5. Status since the extract

- The extract's header names its replication feed (Geofabrik: daily). "Update status" reads every diff since the
  extract's sequence and keeps the objects whose `wikidata`, `wikipedia`, `wikimedia_commons` or `*:wikidata` tags
  changed, were removed, or that were deleted.
- The feed is a day behind (Geofabrik's Hungary feed ended at 21:21 UTC the day before), so the time from its end to
  now is read from OSM's own diffs: whole hours from `replication/hour`, then the minutes since from
  `replication/minute`. These are worldwide: nodes outside the extract's header bounding box are dropped, ways and
  relations (no position in a diff) kept by the same tag rule. They go into `recent` with each element's timestamp,
  override the feed's `changes`, and are dropped once the feed's data time passes them, so only the gap stays.
  About 5 MB per hour; a day's gap took 31 files and 11 s. Beyond 72 hours the feed itself is stuck and the update
  stops with "download a newer extract".
- Runs when an extract is opened as well as on "Update status", so edits made since it was cut count from the
  start, whichever computer made them.
- The objects exported from this app are also checked on the OSM API and go into `recent` with the time of asking.
- Overpass is not used (Peter: its slowness is why this tool exists).
- Saved as `<name>.status.json` and applied to every analysis of it: the app keeps it in its data folder
  (`status/`), because the sandbox lets it read the picked extract but not write next to it; the CLI keeps it next
  to the extract. The app copies a file found next to the extract when it has none.
- The file records its extract (`status::extract_id`: feed URL and sequence from the header, else the header's
  timestamp, else the file size). Only that extract applies it; any other, such as a newer `-latest` download, or
  a file written before this was recorded, is ignored and replaced on the next update, which starts at the new
  extract's own sequence. Applied to a newer extract, the old changes would put older tags over newer data.

## 6. Saving

- The review comes first: versions and tags are read from the OSM API, and every changed element is shown with
  all its tags before and after, plus the changeset and osmChange XML as uploaded (`export::prepare`).
- **JOSM:** `.osm` with `action='modify'`, plus the nodes of changed ways (`export::write_josm`).
- **Upload:** OAuth 2 with PKCE, a public client with the out-of-band redirect: OSM shows the code and the mapper
  pastes it, so there is no URL scheme or local port, on the Mac as on an iPad (`oauth.rs`). The token is kept in the
  Keychain. The changeset has `created_by` and the mapper's `comment`, nothing else. One changeset per upload:
  open, upload the osmChange (each element `modify`d with its full new state), close.
- **Conflicts:** just before the upload the versions are read again. If any element changed, nothing is uploaded
  and the review reopens with the current state.
- **Test server:** its database is separate, so the changes are uploaded as new copies (ways with copies of their
  nodes, relations without members), and the decisions stay pending.
- Several decisions on one element are merged; an existing value is never overwritten and the report lists what
  was kept. `*:wikidata` values from several decisions join into one list (`architect:wikidata=Q1;Q2`): several
  architects, artists, subjects or patron saints. `wikidata`, `wikipedia` and `wikimedia_commons` still conflict
  (`export::merge`).
- An element whose `wikidata` is another item is skipped for an item's tags, except for companies, whose
  `operator:wikidata` may go on a building with an item of its own.

## 7. Other rules

- **Wikipedia language:** among the country's official languages, the one whose `name:xx` is most frequent in the
  area. Wikidata lists minority languages as official (German for Hungary), which gave `de` for Pécs.
- **QLever:** UNION queries are slow; labels, aliases and descriptions are separate queries. Responses are cached
  for 24 h; transport errors and 429/5xx are retried with backoff.
- **No machine translation:** an item labelled only in another language ("Saint George Orthodox Church
  (Pomáz)", "Church of St. George, Somberek", the Esperanto church items) shares no name word with "Szent
  György-templom". Matching stays fast and cheap: such an item still gets a candidate from a fitting type within
  30 m (Somberek: *Unsure*, 0.44, 4 m away), and a person sees the match at a glance. The dedication (P825) would
  not help: of 103 Hungarian church items without a Hungarian label, 6 have one (QLever, Nov 2026).

## 8. Anomaly catalogue

| # | Case | What happened | Change | Pinned by |
|---|---|---|---|---|
| 1 | Soproni Múzeum | matched the wrong museum on shared words | IDF-weighted names | `text::common_words_weigh_less` |
| 2 | Twin statues of one saint | both items suggested for the same object | `demote_shared_suggestions` | measured, Sopron |
| 3 | Pécs | Wikipedia language `de` | language from `name:xx` frequency | measured, Pécs |
| 4 | Bus routes | excluded as "occurrence" | occurrence excluded only without class tags | measured, Sopron/Pécs |
| 5 | Pécs bus "7" | one-character refs ignored, no route_master | short refs; direction routes grouped | measured, Pécs |
| 6 | Name-only items | films → artworks, companies → branches | optional, never suggested; exclusions | measured, Sopron/Pécs |
| 7 | Sculptors | not counted as artists | more artist roots | measured |
| 8 | Bus stops, routes | offered etymologies | `borrowed_name`, `is_street` | measured |
| 9 | Kodály Zoltán Utcai Óvoda | Kodály offered as namesake | `names_a_street` | `secondary::names_inside_other_names` |
| 10 | Maléter Pál út | split into 8 rows by end nodes | streets by bbox proximity | measured, Pécs |
| 11 | Schmiedgasse | one decision for all same-named streets | one row per object | Peter's rule (§ 1) |
| 12 | Veszprém bus operators | `Q…;Q…;Q…` in one unclickable value | one checkbox per item, years, links | `matching::secondary_tags` |
| 13 | Andrássy út | 42 ways offered an etymology the relation had | street relations stand for their streets | `secondary::street_relation_is_tagged_not_its_ways` |
| 14 | Kölcsey Ferenc Gimnázium | tags sent to the street relation it is a house of | street ways by role | measured, Budapest VI |
| 15 | Váci út stray way | surname "Váci" offered beside the relation | same-named ways near a relation get nothing new | `secondary::street_relation_is_tagged_not_its_ways` |
| 16 | Bundesrechenzentrum (Heritage #15) | company item in `wikidata` | companies link as operators | `matching::companies_are_operators` |
| 17 | University of Salzburg | founding date as building date | no `start_date` for organisations (superseded by #34: no `start_date` at all) | `matching::companies_are_operators` |
| 18 | Nagykörút, Budapest WHS | given as tram/metro networks via P361 | networks must be transport networks | measured, Budapest VI |
| 19 | Várhely, Sopron | matched to the earthwork's ruin area; the hill was on Wikidata twice | likely duplicates held back, merge link | measured, Sopron (items merged by Peter) |
| 20 | Scarbantia, Sopianae | flagged as duplicates of Sopron and Pécs | label against `name` only | measured, Sopron/Pécs |
| 21 | Szent András apostol templom | no suggestion: label search only, disambiguation page | aliases; name + lowercase title; saints (P411) | `secondary::names_inside_other_names` |
| 22 | Da Vinci Magánklinika | a soldier nicknamed "Da Vinci", sure | alias without a shared word never sure | measured, Pécs |
| 23 | BCA, One | concept and song as operators via aliases | no alias lookup for operators and owners | measured, Sopron/Pécs |
| 24 | Street rows | changed key between runs | lowest id as key | measured: two runs identical |
| 25 | Isten-hegy, Bercel | 923 m from Wikidata's GeoNames point | coarse coordinates widen the radius | `matching::coarse_coordinates` |
| 26 | Homlajt-hegy, Nőtincs | GeoNames point 1,359 m off, at arc-second precision and over the boundary | GeoNames-referenced points: 1.5 km slack, fetched from 1.5 km around the area | measured, Nőtincs |
| 27 | Szanda, Berceli-patak in Bercel | items from over the boundary matched a postal-code boundary and a place node | outside items need an equal name and a fitting type | measured, Bercel |
| 28 | Zagyvapálfalva, Salgótarján | village merged in 1961 (P576) sat under *Other*, though its `place=quarter` node has the same name | settlements, structures, ruins with P576 are matched, never *Suggested* | measured: *Unsure*, n949803471, 0.80 |
| 29 | Ruined churches and monasteries | `historic=ruins` + `ruins=church` did not fit a church item | ruins fit structure items (`matching::ruins_fit_buildings`) | test; taginfo counts in § 2.4 |
| 30 | Tettye, Pécs | a living quarter matched the ruin "Tettyei rom" through the ruins fit | settlements fit ruins only when dissolved | measured, Pécs |
| 31 | Szent Bertalan apostol-templom, Hegyeshalom (Q12354000) | only an image on Wikidata, though its file is in "Saint Bartholomew church in Hegyeshalom" | the image's categories are offered when the item is opened | `bme commons Hegyeshalom3.jpg` |
| 32 | Automatic category check (tried, dropped) | Sopron: 11 of 15 single survivors right; wrong: "Busts of John Lennon", the cemetery chapel's category for the cemetery, the TV tower's for the landscape area, "Neoclassical architecture in Sopron"; Pécs: collections and other bus lines' categories; Commons answered 429 | Peter: offer the categories, the mapper decides | measured, Sopron/Pécs |
| 33 | Sandboxed (App Store) build | it may open only files picked in the session, so the last `.pbf` would not reopen on start | a security-scoped bookmark is saved with the path (`src-tauri/src/bookmark.rs`); the first sandboxed launch moves the old data in (`macos/container-migration.plist`) | checked by hand in the installed build |
| 34 | `start_date` from inception (P571) | five dates went to OSM in the 14 November changesets (191945313, 191948302, 191952231, 191964298) | dropped; only link keys are proposed and exported | `export::only_links_are_exported` |
| 35 | "Update status from OSM" in the sandboxed build | "Operation not permitted": the sandbox allows the picked `.pbf` but not writing `<name>.status.json` beside it | the app keeps the status file in its data folder (`status/`) and copies one found beside the extract | checked by hand in the installed build |
| 36 | Asszony-tó (Q26233656), Kálvária-kápolna in Tata (Q97205946) | no Hungarian article, so the alphabetically first was offered: `ceb:` (bot stubs) and `eo:` | the most read Wikipedias are offered first, English leading | `matching::wikipedia_without_local_article` |
| 37 | Review dialog with 13 changed objects | the tab bar and the comment field were squeezed to a sliver: every part of the column dialog shrank with the tables | only the tables and the XML shrink and scroll | checked by hand |
| 38 | Review dialog | the field for OSM's login code showed before **Log in…**: `display: flex` overrode `hidden` | `.login-row[hidden]` hides it | checked in the simulator |
| 39 | Review dialog on iPhone | title and buttons under the status bar and home indicator | the page and the dialog keep to the safe area (`viewport-fit=cover`, `env(safe-area-inset-*)`) | checked in the simulator |
| 40 | Catholic church of village A, placed only through "located in village A" (issue #5) | got village B's Catholic church as a candidate: candidates came from the whole analysed area | candidates must lie inside the placing place (its outline, 300 m of a street or building, else its P131; a point gives no radius); any point of an object counts; a place of unknown extent (county point, cut boundary, mountain range line) restricts nothing | `matching::placed_through_a_village`; measured in the Szentendre, Pécs and Balatonfüred districts: Tahitótfalu's Calvinist church loses four other towns' churches, Felsőgöd's parish loses Csillaghegy's, Csobánka's Szent Anna church loses Budakalász's and Pomáz's and becomes suggested; bus routes, streams (Salabasina-árok) and items placed by Baranya county or the Pilis keep theirs |
| 41 | Items placed through a place known only by a point (issue #5 follow-up) | the first fix drew 1.5 km around any point: the Modern Hungarian Gallery's paintings, a tennis academy's tournaments, the 2022 World Aquatics Championships' events, Sopron vármegye's referendum; Göd is 7 km long, Felsőgöd about 2–3 km from its point | a point gives no radius: the place hands over to its P131 (gallery → Pécs's outline); radii by place type rejected by Peter as too strict | `matching::placed_through_a_village` (neighbourhood point, gallery in it); measured against the pre-#5 build on the 2026-11-19 extract: same removals as row 40, the other changes are the same streams and bus lines represented by another way |
| 42 | Extract moved to the Trash | the app still opened it at start: the security-scoped bookmark follows a moved file | at start a remembered extract in the Trash or missing is not reopened; the user picks one | to check by hand on the Mac (start with the extract in the Trash) |
| 43 | A newer `hungary-latest.osm.pbf` opened under the old name (issue #6) | took over the old extract's status file: its recorded tags overrode newer data, and updates resumed at the old feed position | the status file records its extract; another extract ignores it and starts at its own sequence | `status::status_of_another_extract`; the app's file from the 18 Nov extract (3,819 changes, sequence 4974) against the 19 Nov extract: ignored, restarted at 4975 with 0 changes |
| 44 | Several architects, artists, subjects or patron saints on one object (issue #10) | each name a row accepted on its own; the export dropped the second value for the same key as a conflict. Pécs Cathedral (Péter apostol, Pál apostol), architects Dajka Péter and Puhl Antal, subjects Szent István and Boldog Gizella | siblings accepted together from one row; `*:wikidata` values join into a list | `export::several_architects_make_one_list`; measured in the Pécs, Szentendre, Balatonfüred and Sopron districts |
| 45 | "Szűz Mária és Szent Ányos-templom", Balatonfüred district | only Szűz Mária was looked up: "Ányos-templom" is not a capitalised word | capitalised runs read the word before a hyphenated lowercase suffix, as titled runs already did | `secondary::names_inside_other_names` |
| 46 | Eger on another computer with the 20 Nov extract, after the day's uploads from this one | "Update status" found nothing: Geofabrik's feed ended at 21:21 UTC the day before, and the API check covers only the exports of the computer asking. The day's uploads came back as tasks | the time since the feed's end is read from the planet's hourly and minutely diffs; the update also runs when an extract is opened | `status::recent_edits_override_the_feed`, `status::iso_times`; the 19 Nov extract, Eger (r1418156): the 92 decisions (115 objects) exported after the feed's end all present; 53 items offered again (35 suggested, 18 ambiguous) and 10 tag rows become linked |
| 47 | Varga Imre Gyűjtemény (r2586811, Óbuda), the sculptor's museum | Imre Varga was offered only as `name:etymology:wikidata`, unsure beside a judoka of the same name; `subject:wikidata` was never proposed for a museum | a museum named after a person and museum words only gets `subject:wikidata`; a topic word keeps `name:etymology:wikidata` (§ 4.1) | `secondary::museums_about_a_person`, `secondary::museum_person_is_its_subject`; Óbuda: Varga Imre, Victor Vasarely, Kassák Lajos move to `subject:wikidata`, Sopron: Soproni Horváth József, Budapest VI: no change. All 1,775 named Hungarian museums: 619 give a person to look up; of the 206 single words, 96 have people with that family name, about half of them right (Beethoven, Barcsay, Munkácsy) and half place adjectives or nouns (Balatoni, Tokaji, Posta), unsure surname rows |
| 48 | Street and road words in languages other than Hungarian, German and English | "Rue Victor Hugo", "Van Goghstraat", "Strindbergsgatan" gave nothing: only trailing street words were stripped and a glued word only when it was the whole name | street words for the major European languages, Russian, Ukrainian, Turkish and Greek; leading street words; glued words on the last word; the Scandinavian genitive; a single word after a preposition is no surname (§ 4.4) | `secondary::street_names`; Luxembourg City (r407489): 61 new rows (31 sure full names such as Elsy Jacobs and Charly Gaul, 16 unsure full names, 14 unsure surnames); 71 rows such as "Rue de la Gare" → Danny Gare avoided by the preposition rule; 5 rows gone, objects named after their street ("VdL - Belair - rue Aloyse Kayser", "Grand-Rue"). Lisbon, Misericórdia (r6427493): 16 new rows, 13 sure, saints among them ("Travessa de São Paulo" → Paulo de Tarso); Frederiksberg (r2186660): 3 new rows from the genitive ("Tommy Seebachs Plads"); Novi Zagreb - istok (r3173894): none, Croatian names the person in the genitive ("Ulica Ivana Gundulića") |
| 49 | A tram stop mapped once per direction, the item on both (Budapest "Zsil utca", Q117359086; Vienna) | only one stop position was offered; the other direction came up as a rival candidate with the same score, so the item stayed ambiguous, or, once one direction was linked, the other was never offered | the directions form one candidate, the extra ones optional; linked stops offer their missing directions; same modes only; stop positions beat the same stop's platforms (§ 2.9) | `matching::stop_directions_are_one_candidate`; Budapest IX (r1552462): 7 stop items ambiguous → suggested with all directions, 3 linked ones offered their missing directions; Floridsdorf (r1991437): 3 items gain directions, no status changes |
| 50 | Vehicles on display without `model:wikidata` | nothing proposed the model; 29 Hungarian vehicles carried the model's item as `wikidata` | `model:wikidata` from `model=*` or the name, by label and alias among model items of the vehicle's kind (§ 4.5) | `models::model_texts`; the 117 Hungarian vehicles with `model:wikidata` looked up with it hidden: 94 right and sure, 6 right but unsure, 8 sure on another item (mostly the variant: MiG-21U, MiG-21bis, An-24V, Li-2T; one miss, C-47B Dakota → DC-3), 9 nothing. New sure rows: Hungary 31, Austria 3, Denmark 6, Portugal 11, Croatia 4, Luxembourg 1 (F-104, Fiat G.91, Boeing 727, Bravia Chaimite, MÁV 375) |
