# Business logic and decisions

What the matcher does, why, and the cases that made each rule. The README says how to use the tool; this file
says why it behaves as it does, so that a rule is not undone without knowing what it was for.

**Standing rule:** every anomaly found in use becomes an entry in the catalogue below, with the change it led to
and the test or measurement that pins it, in the same commit as the fix.

Sources of truth, in order: the OSM wiki for what a tag means and how its value is written; Wikidata's own
statements for what an item is; measurement on real extracts (Sopron r1491393, Pécs r575380, Veszprém r1078442,
Budapest districts VI r1606101, VIII r1606100, XI r221998) before a heuristic is added or changed.

## 1. Decisions made by Peter

| Decision | Why |
|---|---|
| Local `.pbf` extract instead of Overpass | Overpass is unresponsive to large queries, even for one town |
| Tauri (Rust core, web UI) | a Mac app now, Linux and Windows later from the same code |
| QLever first, WDQS as fallback | QLever answers bulk queries WDQS times out on |
| Export a JOSM `.osm` file, never edit OSM directly | every change is checked in JOSM and uploaded by hand |
| Match *everything that can be localized* | bus lines, quarters, companies, not only items with coordinates |
| One decision per OSM object for tags from names | the same text can mean different people ("not every Schmiedgasse honours Stephan Schmied") |
| Street relations carry the street's tags, never their ways | the Hungarian community maps streets as `type=street` relations (Andrássy út, r18747738) |
| Status of the extract kept in `<name>.status.json` next to it | edits made since the extract was cut show up as linked |
| Classless items are matched like any other | many Wikidata items have no P31; holding them all back cost good matches |
| Patron saints go to `name:etymology:wikidata` | `patron_saint:wikidata` is rare (152 uses); the Heritage app reads saints through Wikidata P825 and `name:etymology:wikidata` |
| Language independence | rules must not list words of one language where Wikidata's data can decide |
| The image's Commons categories are offered, the mapper picks | checking whose a category is cost 4–5 rate-limited requests per analysis and was still wrong one time in four; a person sees it at a glance |

## 2. Wikidata items to OSM objects

### 2.1 Which items are fetched

- **With coordinates:** items whose P625 lies in the area's bounding box.
- **Without coordinates:** items tied to the settlement or to anything in it through P131 (located in), P276
  (location), P361 (part of), P669 (street), P159 (headquarters). This is how bus lines, quarters and companies
  come in.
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
  right, but their inception is their founding, not the building's, so no `start_date` comes from it (University
  of Salzburg: 1622 on a 2006 building).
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

## 3. Tags proposed for an item

| Key | From | Ticked |
|---|---|---|
| `wikidata` | the item (`operator:wikidata` for a company) | always |
| `wikipedia` | the sitelink in the area's language, other languages as alternatives (OSM wiki: local language) | when the local article exists |
| `wikimedia_commons` | Commons category (P373), else image (P18): the wiki prefers the object's category. Without P373, opening the item asks Commons for the image's visible categories (one cached request, `commons.rs`) and adds them as choices; the file stays the default | yes |
| `start_date` | inception (P571) with its precision, not for organisations or companies | when Wikidata has one date |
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
- **`start_date` values** follow Key:start_date: day `1876-08-20`, month `1848-07`, year `1905`, decade `1850s`,
  century `C18` (Wikidata counts 1700 in the 17th century). Day and month only from 1583 (Gregorian); BCE left out.
- **Never overwritten:** an existing OSM value is kept and shown; the export adds only what is missing.
- **Linked items lacking tags** appear under *Add tags*; the tags go to their `targets`.

## 4. Tags from OSM names (secondary tags)

The second mode works from the OSM side: names and text tags become `*:wikidata` tags.

### 4.1 What is read

- `architect=*`, `artist_name=*`/`artist=*`, `subject=*`, `buried=*`, `operator=*`, `owner=*`, `name:etymology=*`.
- Names: a street's name without its street word gives the namesake; other names are searched for runs of two
  to four words that may be a person (§ 4.3). Graves give `buried:wikidata`, memorials and artworks
  `subject:wikidata`, everything else `name:etymology:wikidata`.
- Existing `*:wikidata` keys give *Linked* rows.

### 4.2 Objects

- **One row per object:** a street counts as one object: its same-named ways whose bounding boxes, widened by 30
  m, touch (shared end nodes over-split dual carriageways and roundabouts). Two "Kossuth utca" in merged villages
  stay two.
- **Street relations** are one object on their own; their ways get no rows. Same-named ways within 30 m of a
  street relation but not in it belong to that street: they get nothing new (a stray Váci út way was offered the
  surname "Váci"; the relation names the town Vác).
- **Partly tagged streets:** when some ways have `name:etymology:wikidata`, the rest are offered the same value.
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

## 5. Status since the extract

- The extract's header names its replication feed (Geofabrik: daily). "Update status" reads every diff since the
  extract's sequence and keeps the objects whose `wikidata`, `wikipedia`, `wikimedia_commons` or `*:wikidata` tags
  changed, were removed, or that were deleted.
- The feed is a day behind, so the objects exported from the app are also checked on the OSM API.
- Saved as `<name>.status.json` next to the extract and applied to every analysis of it.

## 6. Export

- JOSM `.osm` with `action='modify'`, versions and tags refreshed from the OSM API at export time.
- Several decisions on one element are merged; an existing value is never overwritten and the report lists what
  was kept.
- An element whose `wikidata` is another item is skipped for an item's tags, except for companies, whose
  `operator:wikidata` may go on a building with an item of its own.
- The changeset comment lists the keys added.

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
| 17 | University of Salzburg | founding date as building date | no `start_date` for organisations | `matching::companies_are_operators` |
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
| 31 | Szent Bertalan apostol-templom, Hegyeshalom (Q12354000) | only an image on Wikidata, though its file is in "Saint Bartholomew church in Hegyeshalom" | the image's categories are offered when the item is opened | `owm commons Hegyeshalom3.jpg` |
| 32 | Automatic category check (tried, dropped) | Sopron: 11 of 15 single survivors right; wrong: "Busts of John Lennon", the cemetery chapel's category for the cemetery, the TV tower's for the landscape area, "Neoclassical architecture in Sopron"; Pécs: collections and other bus lines' categories; Commons answered 429 | Peter: offer the categories, the mapper decides | measured, Sopron/Pécs |
