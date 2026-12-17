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
| A plain building whose `wikidata` is the organisation it houses may take the building's own item, the organisation moving to `operator:wikidata` (10 December) | w547714047 on Zemlinszky Rezső út 9 carried the county government office (Q142342741); the building's item, made from its Commons category, could not be matched. The one exception to "never overwritten": shown as a reason, never suggested, and only when `operator:wikidata` is empty or holds that item already (§ 2.4, § 6) |
| The rules are shown in the app as a table (Rules, beside About; 22 November), with every language's name words and examples | the mapper sees why a match is suggested or a tag offered; all languages are listed, as the area's language need not be the mapper's |
| Name words are kept per language in one data file (22 November) | the table shows exactly what the matcher uses, and the rules can later be extended per language |
| Articles whose item has no coordinates count only when the item is a place; with no class at all, unsure; embassies are places (22 November) | most such articles are companies, ministries and events, which rightly have no coordinates on Wikidata; OSM maps an embassy's building (§ 2.1) |
| The app is laid out by task: Link objects, Add links, Done; setup only until an area is analysed; Link, Not this one, Skip (22 November) | the two modes and ten tabs were the data's structure, not the mapper's; setup controls filled half a phone screen. In the lists *Suggested* is "Likely match", *Unsure* "Check", *No match* "Not on OSM", *Other* "Not mappable", *Add tags* is part of "Add links" |
| Commons categories that no Wikidata item knows are found (PetScan) and offered as `wikimedia_commons` for the OSM object they show (22 November) | a goldmine the app could not see: it reached Commons only through items; Sopron has 957 such categories, and 187 rows came out (§ 4.6) |
| The image's Commons categories are offered, the mapper picks | checking whose a category is cost 4–5 rate-limited requests per analysis and was still wrong one time in four; a person sees it at a glance |
| The User-Agent carries the website, Commons requests are spaced 0.3 s and category photos kept 30 days (23 November) | without contact details Wikimedia allows 10 requests a minute, not 200; a first analysis is still held to about 2 minutes per 400 categories (§ 4.6, catalogue 53) |
| Commons categories of things in the area become Wikidata items: *Create items*, created through QuickStatements, then linked on OSM (23 November) | the item, not only a Commons tag, is what the Heritage app and others read; QuickStatements needs no login in the app; an in-app Wikimedia login is issue #13 |
| Four tasks in the order of the work, behind one task button, each with To do and Done; an item made from Commons is linked to OSM in task 3, not at once (23 November) | the four names are long and did not fit as tabs on a phone; linking at once hid the OSM step and its check |
| The app creates and connects Wikidata items itself, with the mapper's Wikidata account (OAuth 2), instead of opening QuickStatements (7 December) | QuickStatements stopped on Wikidata's maxlag answers, even for one item, and the mapper then had to find out whether it was made; one `wbeditentity` call makes the whole item or nothing and returns the Q-id; it carries no maxlag, being one edit the mapper waits on (catalogue 61) |
| A route can be picked instead of a town: everything within a distance of it (default 1 km) is the area (23 November) | tourism organisations look after routes, not municipalities; a trail crosses dozens of them (§ 2.10) |
| House types (`building:design`) and vehicle types (`model`) without a Wikidata item get one, made by the mapper in a task of its own; every object of a type with an item is offered its `building:design:wikidata` / `model:wikidata` (11 December) | Wekerletelep tags 1 130 houses with their type code; one type, S.E.V., had an item, made by hand, and seven links. An item per type lets the Heritage app and others show a house's type, its architects and its siblings; one link row per type covers dozens of houses (§ 4.12) |
| Mappable things named in an area's articles become Wikidata items: a task of its own, third, read only for the articles the mapper ticks; each find is checked like a fact and against the items and Commons categories known here, and created only by the mapper (11 December) | town and quarter articles name many buildings, monuments and natural features that have no item; an item is what the Heritage app and others read, and task 5 then links it on OSM. Duplicates and weak items are the risk, so the known ones come first and nothing is created unchecked (§ 4.11) |
| A thing found in an article is matched to Wikidata and OSM by its sort, not by name alone: an item is it only with the name, a class of the sort and a place here, and is then taken without asking; finds already on Wikidata or mapped are done, not to check (Peter, 11 December) | Salgótarján's first reading was unusable: half the finds were already on Wikidata and mapped, yet offered to check, while Jesus, the roe deer and the town itself were offered as items and roads as objects (§ 4.11, catalogue 95, 96) |
| Task 7 shows what the item has now on Wikidata, and its OSM object's tags, before anything is read (Peter, 12 December) | a reading is worth its cost only when the texts can add something the item lacks (§ 4.10) |
| Task 7 shows the texts an item's facts would be read from before anything is sent to the model (Peter, 11 December) | whether to pay for a reading can only be decided by seeing what the article and the Commons description hold (§ 4.10) |
| Facts for Wikidata are read from an item's Wikipedia articles and Commons descriptions by an OpenAI model with the mapper's own key; every statement is ticked by the mapper against its quote, and is referenced as *imported from Wikimedia project* (P143) with the revision read (P4656) and the day (P813) (11 December) | text holds what Linked Open Data clients ask (when built, by whom, style, material, size, former names) and Wikidata often lacks; P143 says honestly where it came from and lets anyone check or replace it with a better source. The model only proposes: a person decides (§ 4.10) |
| Where a way and the relation it belongs to both match, the relation is taken: a waterway relation stands for its main stream as a street relation for its ways (Peter, 14 December) | the waterway's `wikidata` belongs on the relation only (OSM wiki, Relation:waterway); offering its ways beside it tied them, and the ways came first (§ 2.8) |
| Two items naming the same Commons category, one of them on an object nearby, are a likely duplicate, whatever their names (Peter, 14 December) | Pásztó's abbey was on Wikidata twice, as "Ciszterci kolostor" and "Pásztói ciszterci apátság"; the ruins carrying the first are named neither; one category is one thing (§ 2.6) |
| A place mapped only as a node is found by the area search, and the smallest administrative boundary around it is the area (Peter, 17 December) | Keflavík has no boundary on OSM, only a town node inside Reykjanesbær; a circle around the node would cut the town anywhere, the municipality holds all of it (§ 2.0) |

## 2. Wikidata items to OSM objects

### 2.0 Finding the area

The area is searched by `name` and by `alt_name`, `short_name`, `official_name` and `name:xx` (each also with a
language suffix; `name:etymology` is left out). Budapest's districts are named by number: "Józsefváros" is the
`alt_name` of "VIII. kerület" (r1606100). "Erzsébetváros" was found before only because a second relation, at
admin_level 10, carries it as its `name` (r3229918); now both appear, the district as "VII. kerület (Erzsébetváros)".

A town, village, suburb, quarter or hamlet mapped only as a node is found too, after the boundaries, when no area
boundary has its item or its name (`pbf::places_without_boundary`). Picking it analyses the smallest
administrative boundary around the node (highest `admin_level`, `pbf::boundaries_around`, read when picked:
about a second for Hungary), and the app says so. Keflavík (n2876969801, Q170693) is a `place=town` node in
Reykjanesbær (r8467955, admin_level 6), the municipality it was merged into in 1994; it was not found at all.
Measured: Iceland 111 such places (37 towns, villages and suburbs among them), Hungary 3,459 (1,788 suburbs,
1,501 hamlets, 160 quarters, 10 villages, mostly across the border).

### 2.1 Which items are fetched

- **With coordinates:** items whose P625 lies in the area's bounding box (a route: the boxes along it, § 2.10).
- **Without coordinates:** items tied to the settlement or to anything in it through P131 (located in), P276
  (location), P361 (part of), P669 (street), P159 (headquarters). This is how bus lines, quarters and companies
  come in. Their candidates must lie inside the place that puts them here (`located_via`): inside its OSM outline;
  within 300 m of it when it is mapped as a street or a building. Any other place (only a `place` point, a point on
  Wikidata, nothing at all) hands over to its own P131: a point says nothing of how far a place reaches, and villages
  and neighbourhoods can be large (Peter rejected radii by place type as too strict). Where nothing of known extent
  contains it (a county's point, a boundary the extract cuts, a mountain range's line) or the place is the analysed
  area itself, anywhere in the area. Any point of an object counts: bus routes and streams run through villages.
- **Point only on Wikipedia:** articles in the area's Wikipedia (GeoData, main point only) inside the boundary
  whose item has no P625. The article's point stands in for the item's, and the reason says so. Only places
  count (`article_place`): under structure, settlement, archaeological site, ruins, protected area, embassy or
  consulate; else under geographical feature or with OSM tags (P1282), but not an organisation or anything left
  out. Measured around Budapest, Pécs, Sopron, Vienna, Luxembourg, Lisbon and Zagreb, about 85 % of such
  articles are not places: companies, banks, ministries, embassies, theatre companies, tennis tournaments, a
  battle. Organisations rightly have no P625 (their headquarters has). Wikidata files government agencies under
  geographical feature (Croatia's ministries), so an organisation outranks it; tram networks are geographical
  features too, so a transport network is never a place. An item with no class is kept but never *Suggested*
  (Peter, 22 November). Embassies count as places (Peter, 22 November): OSM maps the building
  (`office=diplomatic`). Coordinates for Wikidata would come from the article, never from OSM (ODbL).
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
- **Ended lines (P5817):** a line whose state of use is cancelled, decommissioned, out of service, abolished,
  disestablished or permanently closed is dissolved like one with P576: shown under *Other*, never suggested.
  Wikidata ends most lines so and not with P576: in Hungary 961 bus routes are "cancelled", 109 tram routes
  and 29 bus routes "decommissioned". 10-es busz (Q1484187, "megszűnt salgótarjáni autóbuszvonal") was shown to be
  mapped (Peter, 10 December), and "103-as busz (1972–1976)" was suggested for today's route 103. Lines only: a
  decommissioned railway stop or a closed theatre still stands and is still mapped. "Demolished or destroyed"
  (Q56556915) counts as P576 for anything. Measured: Budapest VI 513 lines set aside, XI 512, Pécs 58, Sopron 40,
  Salgótarján 28, Veszprém 21; of those with a route of the same number in OSM, most are an older line under a
  reused number. Some may still run where Wikidata is out of date (Sopron's Volánbusz 7, 12A, 16, 17, 20, 21A):
  they stay visible under *Other* with their candidate.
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
- **A building's item housed elsewhere:** a plain building (an address, no `amenity`, `tourism`, `office`,
  `historic` or other feature key) whose `wikidata` is no built structure (an office, a company; P31 not under
  Q811979) stays a candidate for an item that is a structure. Its reason says the item there moves to
  `operator:wikidata`; never suggested, and not when `operator:wikidata` holds another item
  (`commons::housed_buildings`). On a school or museum mapped as such, the school's item is right and stays.
- **Name:** IDF-weighted word similarity, common words of the area weigh less (`NameScorer`). Measured fix for
  "Soproni Múzeum" matching the wrong museum.
- **Type:** the item's class tags (P1282 along P279*) against the object's tags. Any `place=*` fits any place;
  hill and peak are one; a monument is also a `historic=memorial` (Wikidata calls most memorials monuments; OSM
  keeps `historic=monument` for large ones: "Monument of Stephen I of Hungary" in Salgótarján, n5286475234); `route=bus` matches `route_master=bus`. A thing out of use is still that thing:
  `disused:`, `abandoned:` and `was:` prefixes fit (`disused:tourism=hotel` for a hotel; wiki: Lifecycle prefix;
  Hungary: 247 `disused:tourism`, 4,591 `disused:amenity`), `demolished:` and `removed:` do not. A building built
  as one fits less (0.8): `building=hotel` for `tourism=hotel`; a full fit let IntercityHotel Budapest's building
  outline tie with the hotel mapped beside it (catalogue 65). Rolling stock (Q1414135 and everything
  under it), which no class on Wikidata gives OSM tags, fits `historic=locomotive` and `historic=railway_car`
  (`ROOT_TAGS`), so an engine on display is found by its number: `ref=A21 052` is the item "A21 052"
  (catalogue 70).
- **"Former" words:** a name beginning with one ("Az egykori Karancs Szálló", "The former Royal Hotel"; per
  language in `names.json`) is also compared without it, and the better score counts, so "Volt egyszer egy
  Hangulat" (a pub) loses nothing. Hungary: 1,184 names begin with "(az) egykori" or "(a) volt", 30 of them on
  objects with an item (catalogue 65).
- **Ruins:** Hungary maps a ruined church or monastery as `historic=ruins` or `historic=archaeological_site` with
  `ruins=church|monastery|castle` (taginfo, Nov 2026: 2,238 `ruins=*`, 944 `historic=ruins`, 710
  `historic=archaeological_site`; only 3 `ruins:amenity`). For items of structures, archaeological sites, ruins,
  and dissolved settlements, such an object fits fully when `ruins=*` names the item's kind (`ruins=church` for
  `building=church`), otherwise like a generic building (0.6). A living quarter does not fit a ruin (Tettye,
  Pécs, picked up "Tettyei rom").
- **Same subject:** an object whose `subject:wikidata` holds a value of the item's "commemorates" (P547) counts
  as a 0.85 name when the type fits at least as a generic building (≥ 0.6), like a ref in the name. Items
  without coordinates also take such objects into their pool, whatever their name: December 8. emlékmű
  (Q142434719, Salgótarján) and "1956.December 8-i sortűz emlékhelye" (n1843539390, `subject:wikidata=Q27502491`,
  the 1956 volley) share no name a matcher would trust. Two things commemorating the same event in the same
  place are rarely different, so the match may be suggested (Peter, 10 December). Only P547: "depicts" (P180)
  and "main subject" (P921) are what a statue shows, and many statues of one saint stand in one town.
- **Same namesake:** an item without coordinates named after (P138) someone whose whole label in the area's
  language is in the object's name, or who is the object's `name:etymology:wikidata`, counts as a 0.8 name when
  the type fits specifically (1.0), and such objects join its pool. Preĝejo apostolo Sankta Andreo (Q85983082, only
  an Esperanto label, no coordinates, P138 Andrew the Apostle, "András apostol") is the "Szent András apostol
  templom" (w372968876, Zagyvaróna; Peter, 10 December): suggested at 0.73. A label of one word ("Mária",
  "Petőfi") names too many things and does not count; two churches of one saint in the area are rivals, so
  neither is suggested. Measured on the eleven test areas: this one match, no other.
- **Score:** with a distance `0.55 name + 0.25 type + 0.20 exp(-d/80 m)`; without, `0.6 name + 0.25 type
  + 0.15 address`. Wikidata pointing at the object scores 1; the same Wikipedia article adds 0.4.
- **Suggested** when the best is ≥ 0.7 and leads the second by ≥ 0.12, the item was not found by name only, and
  no likely duplicate stands nearby (§ 2.6). Otherwise *Unsure*. A rival inside the best candidate's outline
  (polygon), with a lower name score and no better type, is a part of the whole and does not count as the second:
  the flagpole node "Országzászló" inside the memorial site r22921105 "Országzászló Emlékhely" (0.88 against 0.99,
  Salgótarján; catalogue 72). A same-named building inside its grounds still counts (equal name score).
- **Entered by the mapper:** any item not yet on OSM (not linked, not set aside) can be linked to an object the
  matcher did not offer: node, way or relation and its id, or a pasted openstreetmap.org link. The app reads it
  from the OSM API (`live::object`, with its shape; a route_master's from its routes) and adds it as a candidate
  marked "entered", with its distance from the item's point and any wikidata it already has. It is shown on the
  map and in the list before anything is linked; Link then works as for any candidate (Peter, 10 December).
  An item made here from a Commons category has the same box under its OSM link: the entered object replaces
  the matched ones, with its distance from the category's photos (Q142448337 showed only "Not on OSM").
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

The same holds, whatever the names, when the other item names the same Commons category (P373 or its Commons
sitelink; underscores and the first letter's case aside): one category is one thing. Pásztó's ruins
(w1161790710, w1161790711, "Középkori kolostor romjai") carry Q867639 "Ciszterci kolostor"; Q20439881
"Pásztói ciszterci apátság" names the same category, "Cistercian Abbey, Pásztó", and is now flagged with the
merge link, the panel naming the category.

### 2.7 Lines

- A line is matched to its `route_master`, never to one direction or to the directions together: a direction
  route that is a candidate moves up to its master (`lift_to_masters`), even when only the routes carry the
  `ref` (Salgótarján's masters have `name=4` and no `ref`; all 27 lines there went on routes, catalogue 66). A
  master that already carries another item is left alone. Only a direction route moves, and only to its own line's
  master: the master's `ref`, or its `name` without one, equals the route's `ref` (Budapest's 87A routes sit in
  the master of 87; Salgótarján's "63-63S" holds the masters of 63 and 63S). A route under two masters goes to the
  one with its own `ref`. The direction routes under a matched master are
  dropped from the candidates (`drop_routes_under_masters`).
- Where OSM has no master (Pécs), the direction routes with the same `route` and `ref` are offered together.
- A `ref` appearing in the item's name ("13-as busz", `ref=13`) counts as a 0.85 name match, only with a fitting
  type. One-character refs ("7") are allowed.

### 2.8 Street and waterway relations

A `type=street` relation stands for its street: it replaces its ways in the candidate pool, its type is judged by
its ways' `highway=*`, and tags added to a linked street go to it (`targets`), never to its ways. Members with role
`street` or none are its ways; houses and addresses are members too (roles `house`, `address`) and are ignored, or
a school's tags went to the street. Measured in Budapest: 601 street relations, 399 with `wikidata`; 98 with
`wikidata` on some ways as well, 6 only on the ways (then the relation is offered it).

A `type=waterway` relation stands the same way for its main stream, its member ways with role `main_stream` or
none (`model::whole_relations`): the OSM wiki puts `wikidata` on the relation only, the ways keep their local
`name`. Side streams (`side_stream`, `anabranch`) are other branches and stay candidates of their own, and so
does a main-stream way named otherwise than its relation. Taginfo: 151,028 waterway relations, 42.5 % with
`wikidata`. Before, the relation and the chain of its ways scored alike and the ways came first, so the item was
unsure: Kövecses-patak (Pásztó, ten ways and r15569387, 0.72 each) and Šiatorský potok (Salgótarján, r14929308,
0.80) are now suggested on their relations. A relation without `waterway=*` is judged by its ways' type.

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

### 2.10 Searching along a route

The area can be a route relation instead of a boundary: the strip `radius_m` either side of its ways (1000 m unless
the mapper sets another distance, 50 m to 10 km). Everything that asks "is this in the area" asks the strip instead,
so all the tasks work along a route as in a town.

- **Which routes:** `type=route` with `route` = hiking, foot, walking, running, fitness_trail, bicycle, mtb, horse,
  piste, ski, canoe, inline_skates or wheelchair, and any `type=superroute`; with a `name`, else a `ref`. Bus, train
  and road routes are left out: they are transport, and every road would crowd the list. Hungary, 22 November:
  3,655 hiking, 528 bicycle, 185 mtb, 52 foot, 20 running, 19 horse, 9 superroutes. A superroute's stages and their
  stages are followed (three levels; the Országos Kéktúra is one).
- **All member ways count,** whatever their role: forward, backward and alternatives are all walked or ridden.
- **The strip test** (`geom::Corridor`): every segment of the route is filed under the cells of a grid (cells as big
  as the strip's reach) its buffered box touches. A point looks only in its own cell: one lookup and a few segment
  distances, however long the route. Reading the extract keeps only nodes within the strip plus 500 m (as for a
  boundary), so memory follows the strip, not the route's bounding box.
- **Wikidata and Wikipedia are asked box by box:** the strip is covered by rows of 0.1° (11 km) cells, each row's
  run of touched cells merged into one box; results outside the strip are dropped (GeoNames points up to 1.5 km
  beyond it are kept, as at a boundary). A diagonal route's bounding box would otherwise ask for a whole region.
- **Items without coordinates** come in through the places in the strip (§ 2.1); the route's own item locates
  nothing, so it is not asked.
- **Commons** (§ 4.6) starts from the route item's category (P373) instead of the town's; a route without one gets
  no Commons tasks.
- Measured on the Balaton-felvidéki Kéktúra (r2195579, about 100 km, 4,654 points): 45,631 OSM objects and 162
  items in the 1 km strip, all within 1,000 m of the route; 74 s cold, 11 s warm. The whole Országos Kéktúra
  (r3020505, its stages, 49,451 points): the extract read in 5 s at 1.2 GB; 256,056 objects, 1,475 items, 187
  Commons categories for new items (from the trail's own category); 8 min cold, 41 s warm.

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
- **Graves** (`historic=tomb|grave`, `cemetery=grave`): a person whose place of burial (P119) lies within 1.5 km
  of the grave gains 0.35 ("buried in this cemetery"); one buried farther away loses 0.3. People with no date of
  death born within the last 110 years are dropped: the living are not buried. Wikidata gives P119 coordinates
  for the cemetery's item, near its middle; Kerepesi is about 1.1 km across. Two namesakes in the same cemetery
  stay unsure (two architects named Ybl Miklós, 1814–1891 and 1895–1928, both at Kerepesi).
  Measured on Józsefváros (Kerepesi and the Salgótarjáni utca Jewish cemetery, 92 named graves, 29 November):
  87 rows, sure 68 → 85; four picks corrected, all better-known living namesakes before: Rubik Ernő (the
  inventor, alive, for his father the aircraft designer), Zala György (a canoeist for the sculptor), Mészöly Géza
  (a footballer for the painter), Láng László.
- **A grave with `subject:wikidata`** gets no `buried:wikidata` from its name: a mapper marked it as
  commemorating someone, not as their burial (a cenotaph, such as the Petőfi memorial grave at Kerepesi).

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

### 4.6 Commons categories without a Wikidata item

Commons has categories for houses, busts, memorial trees, streets and schools that no Wikidata item knows, and
the app reached Commons only through items (P373, P18). Under Sopron's category, five levels deep, 957 have no
item; a random 40 of the 611 found three levels deep: 30 have photos with coordinates. A category gets
coordinates only through a Wikidata infobox: around Sopron, Budapest VI, Vienna's Innere Stadt and Zagreb's Donji
grad every one of the 1,231 categories GeoData knows has an item. So they are found through the category tree and
placed by their files (`commons::category_links`):

- **Found:** PetScan (petscan.toolforge.org), the categories under the area's category (its item's P373), five
  levels, without an item, in one request (2 s for Sopron). Areas with no P373 get nothing.
- **Asked:** only categories sharing a rarer word (≥ 4 letters, in 1 to max(60, 1 %) of the area's names and
  addresses) with something here, at most 1,500: Sopron 384. One Commons request each, one at a time,
  kept 30 days (a house's photos rarely move), spaced 0.3 s for Wikimedia's 200 requests a minute: Szombathely's
  383 take 2 minutes the first time; a warm Sopron analysis takes 9 s, Commons 1.8 s of it.
- **Placed:** the median of the files' coordinates (camera and object locations). 80 % of them within 150 m, or
  it is a topic, not a thing ("2013 in Sopron", "Towers in Sopron"). A year in the brackets makes it an event
  and it is not asked ("Michaelerplatz (Sommeruni Wien/Salzburg 2016)").
- **Matched,** within 150 m plus that spread, by what the title says, in any language (`category_kind`): a street
  word and a number after it make a house, matched only by a building with that `addr:street` and
  `addr:housenumber` ("Ógabona tér 28 (Sopron)"; a shop's address put "Batsányi utca" on a milk vending hut);
  a street differing only in its street word ("Zemlinszky Rezső út" on Commons, "… utca" on OSM) counts at 0.85,
  never sure; a plain building whose item is the office it houses counts too (§ 2.4),
  and so does a name ending in a number with no separate street word ("Minoritenplatz 9", "Graben 31", which
  had gone to the square and the street); a
  street word alone a street, matched only by roads (not bus stops or platforms), all its ways together; anything
  else by name, never by a road ("Bust of Zoltán Fekete" is no "Fekete Zoltán út"). The area's name and anything
  in brackets are left out of the title. Score `0.7 name + 0.3 exp(-d/80 m)`; below 0.55 dropped (an English
  title against a Hungarian name: "Várhely observation tower" on the peak); sure at 0.75 with a lead of 0.15,
  and only when the names agree to 90 % ("Schweizerhof (Hofburg)" on the Schweizerhofbrunnen is a check).
- **Offered** as `wikimedia_commons=Category:…` (the OSM wiki allows a category) under *Add links*; objects that
  have `wikimedia_commons` are left out, so nothing is overwritten, and so are objects with a `wikidata` tag:
  their category comes from the item, and an itemless category beside them is a part of them ("Kunsthistorisches
  Museum Wien (Grand staircase)", "Griechenkirche … – Interior" was sure). PetScan is a third-party service: if it or
  Commons fails, the analysis goes on without these rows.

- **Already named by its object:** an object without `wikidata` whose `wikimedia_commons` is this category is its
  object, and gets the item once it is made. Those objects were left out as already having a category, so
  Fegyvert fogó munkás (Tar István) showed "Not on OSM" though n1856993409 names it (Peter, 10 December).
  Measured: 2 in Veszprém, 1 in Salgótarján, 4 in Sopron, 7 in Pécs, 13 in Budapest VI, 40 in VIII, 20 in XI.
- **By type, when no name agrees:** a category whose name finds nothing takes the one object of its class at
  its photos, with no `wikidata` or `wikimedia_commons`, of a type with its own OSM tag (`building=church`,
  `amenity=courthouse`; `building=yes` does not count): an outline holding the photos' object locations or within
  60 m of them, or a point within 30 m (60 m took the Radnóti Miklós statue, 54 m off, for the Felszabadulási
  emlékmű). A node inside the outline of a thing of that type is the same thing; two such objects, and none is
  taken. An English title and a Hungarian name share no word: "Church of the Nativity of the Virgin Mary in
  Salgótarján" is the Kisboldogasszony-templom, "Sacred Heart Church in Zagyvapálfalva" the Jézus Szíve
  templom, so their connected items showed "Not on OSM" (Peter, 10 December).
  - *The class* comes from the parent categories (P4224); when they name none, from the grandparents ("Churches
    in Zagyvapálfalva" has none, "Churches in Hungary" has), and beyond them along the same set of ever larger
    places only, up to four levels: "Zagyvapálfalvai felső temető" is in "Cemeteries in Salgótarján", in
    "Cemeteries in Nógrád County", in "Cemeteries in Hungary", which says cemetery. Other parents are not
    followed past the grandparents, as they fan out into everything the town holds. For a category linked to an
    item, the class also comes from the item's P31. A set whose item has no P4224, or has no item, takes the
    class whose own Commons category (P373) is the set's head: "Kingdom Halls in Hungary" says nothing, Kingdom
    Hall (Q743165) has the category "Kingdom Halls"; so do church building, cemetery, statue, plaque, fountain,
    bus station and most others. A heritage listing (a class under cultural heritage, Q210272: "cultural
    property") names no class either: it says what is protected, and it stopped the walk before "built structure"
    for the Keleti Városrészi Óvoda in Pécs. A parent that contains Wikimedia's own kinds (Q17442446) names no class: "Outdoor
    sculptures by country" contains Wikimedia categories.
  - *Only the most specific classes count:* a class that another of the category's classes is a subclass of is
    dropped (memorial beside memorial tree), and a heritage listing's tags (`historic=heritage`, `heritage=*`,
    from "cultural property") never count: they say what is protected, not what it is. Once the set's head
    gave classes from every parent ("Monuments and memorials in Sopron", "Sculptures in parks"), the Peace Tree
    took the war memorial beside it and listed buildings took any listed object nearby (10 December).
  - *Camera locations only:* a category whose photos have no object locations, only where they were taken from,
    takes only an outline within 30 m: a church photographed from its square, not a plaque ("Stolpersteine in
    Sopron") or a church 46 m from a statue's camera. Roads are no building for the building rule ("Ferencesek
    utcája, Pécs" took a house).
  - *A class's own tags first:* a class with its own OSM tag (P1282) uses only that; only a class without one
    takes its superclasses'. When the own tags find nothing, the inherited ones are tried: "Domus Áruház (Pécs)",
    a retail building, is `building=commercial`. A fountain is `amenity=fountain`; the `historic=monument` of a superclass made the
    Petőfi statue 27 m away a second fountain, and Fountain (Petőfi tér, Sopron) lost its object.
  - *One object, one category:* an object found by type for several categories goes to the closest; at a tie
    each is offered, never sure, and the mapper picks. Only matches by type compete: the building holding a
    category's photos is a weaker claim, so the granary in Pécs is offered to the Granary Visitor Centre (its
    photos in it) and to the Gosztonyi Lapidarium (the only museum, 16 m off).
  - *A building with no tag of its own* (class under built structure, Q811979, when no class finds the one
    object of its tags): the one building whose outline holds the photos' object locations, when at least three
    agree. County Hall (Salgótarján) is the Megyeháza, `building=yes`, w413076664; Franciscan Monastery
    (Salgótarján) w547265065.
  - *Not for parts:* a category under a thing's own category stands on or in it, and its photos lie on that
    building: "Relief of Béla Bangha in Budapest" under "Párbeszéd Háza", "Bust of Ágost Schöpf-Merei" under the
    clinic, "Kétfigurás dombormű" under "Holy Spirit Church (Sopron)" all took the building. A thing's category
    is another non-street category of this area not named as a set ("Churches in Zagyvapálfalva" is a set), or
    one whose item is a built structure that is no road. A part word after the name counts like one before it:
    "Mary Magdalene Church in Sopronbánfalva-frescos" is a part.
  - Never sure, and the reason names the class and the distance. Measured on the test areas after the guards:
    38 found; the ones checked are right (the six Salgótarján churches and buildings above, the Jesuit church
    in Veszprém, the courthouse and the bus station in Pécs, the Semmelweis clinics, BUTE R building, the
    Leányka utca flyover).
- **Its page shown:** opening a category shows its Commons page under the title (`commons::category_description`,
  one cached request, asked only then): the descriptions in every language, which often give the building date,
  the architect and the monument ID, and boxes such as the monument identifier. Only text and links are kept, no
  images, maps or the coordinates box (the map shows them).

### 4.7 Creating Wikidata items for Commons categories

The app's work is seven tasks, in this order (§ 4.9): create Wikidata items from Commons, link Commons categories
to Wikidata, identify mappable things from Wikipedia, create items for house and vehicle types, link OSM to Wikidata,
fill secondary wiki tags on OSM, extend Wikidata from text.

The categories of § 4.6 are things that could have a Wikidata item. Those placed inside the area are listed under
*Create Wikidata items from Commons* (`NewItem`), matched to an OSM object or not (Szombathely: 162, about 100 of
them on OSM), unless an item may exist already (§ 4.8):

- **Asked:** besides the categories sharing a rarer word with the area's OSM names, those whose title names the
  area's category ("Old prison building in Szombathely", which nothing on OSM is named like), in brackets too:
  "A21 052 (Salgótarján)" (catalogue 69; until then the brackets were dropped first, against the rule). Szombathely: 715
  without an item under its category, many of them villages' churches five levels down. Sopron: 957, of which 543
  name the town; 799 asked instead of 384, about 4 minutes the first time at 200 requests a minute, then kept 30
  days.
- **Left out:**
  - sets, not asked at all: Commons names them "<plural> in <place>" in every country ("Fountains in
    Szombathely", "Aerial photographs of Szombathely"); with two or three located photos their spread can look
    like one thing's (Sopron: 50 of 957);
  - parts of objects that have an item: a category by an object with a `wikidata` tag whose name shares words
    with it ("Altar of the Visitation in Szombathely Cathedral");
  - parts and views, named the same way on Commons everywhere: titles starting "Interior", "Pulpit", "Altar",
    "Views", "Trains"… (`PART_HEADS`; "Pulpit of the Lutheran church in Sopron"), and years ("1974 in Sopron");
  - photos whose middle lies outside the boundary.
- **Filled in, all from Commons** (OSM data may not go into Wikidata, ODbL):
  - label: the title without "(Place)" and ", Place", or a house's address, in the English field. Commons names
    categories in English, but local titles occur too ("Guzsalyos nő (Tar István)", "Szent Márton temető"); the
    form has a label and a description in English and in the area's language, and the mapper moves the title
    when it is the local name. The app does not guess the title's language: tried on 23 November, a guess from
    words was wrong in ways the mapper sees at a glance anyway ("Lenck Villa" taken for Hungarian);
  - Commons sitelink and Commons category (P373);
  - coordinates (P625): the middle of the photos' **object locations** only, sourced "imported from Wikimedia
    Commons". Commons keeps a photo's camera location ({{Location}}) as its primary coordinate and the object
    location ({{Object location}}) as a secondary one; GeoData returns both, marked `primary`. Where a photo was
    taken from is not where the thing is, so camera locations never go to Wikidata. They still place the category
    and find its OSM object, as a camera stands a few dozen metres off. Object locations are used only when they
    agree (80 % within 150 m) and lie within 150 m and the photos' spread of all the photos' middle: one photo's
    object 5.9 km off made "Plaques in Sopronkőhida" a place. A category with none gets no coordinates, and the
    form says so (Szombathely: 10 of 162; Sopron: 59 of 266). The map shows the object location as a filled dot
    and the camera locations as hollow rings;
  - located in (P131): the area's item;
  - country (P17): the area item's own country, its preferred statement, else its normal one (Sopron: Hungary,
    not its normal Austria-Hungary), asked from Wikidata when the item is created. Wikidata's constraints want a
    country beside every P131 (catalogue 63);
  - street address (P6375): from a house's title;
  - instance of (P31): the mapper's choice. Offered: building for a house and street for a street, read from the
    title; the parent categories' "category contains" (P4224), minus human (Szombathely: 26 of 167); or a search
    of Wikidata, in the area's language (which finds English words too), its results named in English like the
    rest of the app (catalogue 64).
- **Created** by the app with the mapper's Wikidata account (7 December; until then through QuickStatements,
  which stopped on maxlag, catalogue 60). Login is OAuth 2 with PKCE on meta.wikimedia.org, the app a public
  client; the token is kept in the Keychain and renewed with its refresh token. *Create on Wikidata* needs a label
  and a class, and sends the whole item in one `wbeditentity` call (`wikimedia::create_item`): labels,
  descriptions, the statements above, P373 and the Commons sitelink. It is made whole or not at all, and the
  answer carries the Q-id, which becomes the decision *created* at once. The edits carry no `maxlag`: each is one
  edit the mapper clicked for and waits on, which Wikidata's maxlag rules leave to interactive tools, and with
  `maxlag=5` a lagging query service turned every edit away (catalogue 61). A busy Wikidata (429, 5xx) is waited
  for as it asks (Retry-After, at least 5 s, up to 5 minutes, the wait shown under the button), then given up with
  nothing changed. When the connection fails mid-edit, Wikidata is asked whether the
  category has an item before trying again, so an item is never made twice; the Commons sitelink, which links one
  item only, guards the same.
- **Found:** categories opened in QuickStatements by an earlier version stay *Opened*. On *Check Wikidata now*
  (key `C`), when the app comes back to the front, and before *Create on Wikidata*, Wikidata is asked which item
  links each opened category
  (`category_items`: `wbgetentities` by `commonswiki` sitelink, one request per 50, never cached). Not Commons: it
  records the link later, and still called the first item made with the app unconnected after it existed. A found
  item is a decision *created*; its OSM link becomes a row of *Link OSM to Wikidata*, marked *new*, where *Link*
  gives the matched OSM objects `wikidata` and `wikimedia_commons`. Nothing is linked on OSM without that step.
- **Already linked:** the analysis asks Wikidata the same for every category; PetScan's answer may be a day old,
  and items made since are left out, except the mapper's own: categories with a decision *created* are always
  looked at, whatever PetScan and Wikidata say, so the OSM link stays a row until it is done. Without this the
  new item was on no list for a day or more: gone from Commons' categories without an item, and not yet in the
  area's items, whose query is kept 24 hours and asked of QLever's copy of Wikidata (Üvegfúvók, catalogue 67).

Left for the mapper: people whose graves are photographed ("Ödön Bozzay") and events without a year in brackets
("Savaria Történelmi Karnevál") come through; *Not this one* drops them.

### 4.8 Connecting Commons categories to items that exist

A category without an item may still have one: an item that names it as its Commons category (P373, which Commons
does not count as a link), or an item of the same thing that nobody connected. Creating another would make a
duplicate, so these categories are a task of their own, *Link Commons categories to Wikidata* (`existing_items`):

- **Possible items:** items whose P373 is the category's title (one query for all categories; score 1); and items
  of the area within 250 m of the photos' middle with the same street address, or, for anything but a house, a
  name at least 75 % alike, without the area's words ("Szombathely Bus Station" is no "szombathelyi gettó"). A house
  matches only by address, never by its street's name. Items with another Commons category have their own: this
  one is a part or a view of them, and they are left out.
- **On OSM already:** an OSM object here carrying an item (`wikidata`) and this category (`wikimedia_commons`) says
  the category is that item's: score 1, and the object is the category's object. Until 11 December only objects
  with no item were looked at, so a category mapped long ago, with its item, showed "Not on OSM" (Kalocsa's Szent
  Imre-, Szent József- and Szent István király templom and the Reformed house; catalogue 97).
- **Its image is in the category:** an item of the area whose image (P18) is one of the category's first 50 files
  (read in the same request that places the category), with or without coordinates and in any language: score 0.85,
  0.95 when the file is named as the category. Items made from Esperanto Wikipedia have only an Esperanto label and
  no coordinates, so neither the name nor the distance could find them (Q117197138, Q118411874 in Salgótarján).
  Left out: a category holding several items' images (a set: "Volvo 7700 in Pécs" holds eight bus lines' pictures);
  an image in several of these categories, unless the title names the item (Lábasház's picture is also in "Maria
  well, Sopron"); an item with coordinates over 250 m from the photos. On the 11 test areas it offers 35, 27 right;
  the wrong ones are things housed in or standing on the category's place (three Pécs museums in house categories,
  a cinema in "Golgota Street", Ludovika tér in its memorial's category), which the mapper turns down.
- **The item on its object:** when the one object of the category's class at its photos (§ 4.6, by type or the
  building holding its photos) already carries an item that has no Commons category, that item is offered (score
  0.7). "Pécs Bus Station" is r224132, whose `wikidata` is Q138835511 "Pécs autóbusz-állomás"; the names share no
  word, so nothing else could find it (Peter, 10 December).
- **Connect on Wikidata** puts the category on the item in one edit (`wikimedia::connect_category`): the Commons
  sitelink, and P373 unless the item has that value already.
  *None of these* sends the category to task 1.
- Szombathely: 1 (Király utca, 152 m away). Sopron: 5 (Hotel Palatinus, the Esterházy palaces, the main post
  office, two sites of a school).

### 4.9 Seven tasks

The lists follow the work: (1) create Wikidata items from Commons, (2) link Commons categories to Wikidata, (3)
identify mappable things from Wikipedia (§ 4.11), (4) create items for house and vehicle types (§ 4.12), (5) link
OSM to Wikidata, (6) fill secondary wiki tags on OSM, (7) extend Wikidata from text (§ 4.10). Both text tasks and the
type task became tasks of their own on 11 December (Peter): each is work on its own, not an aside of linking. The
tasks that make items come before those that link them on OSM, which use the new items. One button at
the top of the list names the current task and opens the others, with what each holds and how many are left; each task has *To do* and *Done*, so there is no
separate Done list. After an analysis the first task with something to do opens. The names are long, and four
tabs side by side did not fit a phone.

### 4.10 Extend Wikidata from text

Task 7 lists the area's items that have something to read: an article in the area's language or English (*Wikipedia*)
or only a Commons category (*Commons only*), heritage first; people, works and events (*Not mappable*, § 2.2) are
left out, and items made from Commons categories in task 1 are in it too. Done holds *Extended by you* (with what
was added) and *Nothing to add*; both are kept with the decisions (key `facts:Q…`) and can be undone, which only
moves the row back: statements on Wikidata stay. Keys: `R` reads, `L` adds, `N` nothing to add, `U` undoes, `S` skips.

*Read with OpenAI* reads the item's article in the area's
language and in English, its Commons category and its image's description, and asks an OpenAI model (the mapper's
key, kept in the Keychain; model set beside it, `gpt-5.4-mini` unless changed) for statements. OpenAI withdraws
models: on 12 December `gpt-5-mini`, the default until then, was refused as deprecated. A model the key is no longer
offered is replaced by the newest `gpt-<version>-mini` OpenAI lists for it, and the reading names the model that
answered; the dialog offers the key's models and says when the one typed is not among them. The old default, kept
in the settings by saving the dialog, counts as unset. Only on request: it
costs the mapper money and sends the texts to OpenAI.

*What is there now* comes first in the item's view (Peter, 12 December): the item's values on Wikidata of the
properties a reading can add (items by label), with the number of its statements in all, and beside them the tags of
its OSM object (the one linked by the analysis, or the category's object), the telling ones first (`start_date`,
`architect`, `building`, `height`, `heritage`…), the rest folded. Whether a reading can add anything is seen there:
Pasaréti út 7 (Q121757953) has its architect and address, not its inception.

*The texts* are shown in the item's view next, each folded under its name, number of words and a link, the first
open, with their total in characters and tokens (about four characters each): exactly what the model would get,
cut as it would be, fetched when the item is opened without asking the model. Whether a text is worth reading is
the mapper's to judge, and it can only be judged by seeing it (Peter, 11 December): an empty Commons category or a
two-line stub costs a call and gives nothing.

- **What is read:**
  - Wikipedia's plain text (TextExtracts), cut at 40 000 characters. Tables are not in it, so infoboxes are left
    out: many infoboxes show Wikidata's own values, which must not come back as if Wikipedia said them.
  - On Commons, a category's text and only the *description* of a file: a file's author and date are the photo's,
    not the object's. The Wikidata infobox, location boxes and categories go.
- **What may be proposed** (`facts::PROPS`). The choice is facts that Linked Open Data clients ask about any
  mapped thing, not only heritage, and that a sentence can state outright:
  - *when*: inception (P571), official opening (P1619), demolished or dissolved (P576), first written record
    (P1249), significant events (P793: construction with start and end, reconstruction, restoration, fire…);
  - *who*: architect (P84), creator (P170), commissioned by (P88), founded by (P112), main building contractor
    (P193), owned by (P127), operator (P137), occupant (P466), named after (P138), commemorates (P547), dedicated
    to (P825), depicts (P180);
  - *names*: official name (P1448), former ones with their end (P582) and start (P580), nickname (P1449);
  - *what it is like*: architectural style (P149), material (P186), genre (P136), floors (P1101), height (P2048),
    length (P2043), width (P2049), area (P2046), elevation (P2044), capacity (P1083);
  - *where and part of what*: religion (P140), part of (P361), on physical feature (P706), street address (P6375).

  Left out: identifiers and heritage listings (from their registers, not from prose), coordinates (Commons'
  object locations, § 4.7, and OSM), websites, and numbers that change every year (visitors, pupils, staff).
- **Measures need their unit, names are one each** (12 December, Hűvösvölgyi út 85): a quantity with a unit
  (height, length, area…) is kept only when its quote gives the number followed by that unit ("70 m", "12,5 méter",
  "1 200 m²"): the model had made "Építés éve: 1912." a height of 1912 m. An item value is one person or thing: when
  the text names several for one property ("Janszky Béla és Szivessy Tibor"), the model gives the first as the
  value and the rest under `others`, and each becomes a fact of its own with the same sentence, so each finds its
  item (Q1102459, Q20437875). The model splits them because it reads the language: a list of words for "and" in
  every language could not be kept, and would miss joins like Latin *-que* (Peter, 12 December). Checked on the
  item with `gpt-5.4-mini`: two architects, each with its item, the inception 1912, and no height.
- **Short quotes** (12 December): a quote needs three words, so a bare "1936" proves nothing; two do when they
  stand in the text exactly as quoted. Commons descriptions are terse: "Épült: 1936." on the image of Pasaréti út 7
  (Q121757953) was found by the model and then dropped as not in the text. A dropped fact now shows its quote.
- **When the model slips** (12 December, Salgótarján's Lutheran church, Üvegfúvók, Radnóti Miklós): one year in
  which the text says the thing was built, completed, erected, set up or unveiled is its inception, whatever the
  wording ("1882-re épült fel", a statue's "Felállítás 1983"); the instructions say so with these examples. A date
  the model named but left empty takes the year its value names when its quote has it, else its quote's only year.
  A name or address from Commons, which has no language of its own, takes the area's. An item value that is the
  thing's own name ("Üvegfúvók" as its material) or that the text itself doubts ("rézlemez?") is left out; the same
  value from two texts is one fact; only people and things are split (a corner address is one). A value naming
  one the item has comes with that item first and picked, so it shows as on Wikidata ("Imre Varga" is its Varga
  Imre, Q558415, not Q57305678).
- **Which model.** `gpt-5.4-mini` finds different facts on each reading of the same text: of three readings of
  Üvegfúvók, one gave its inception and none its material. `gpt-5.5` gave its three creators, material, inception
  and address every time, and the inception of all five items tried (Q118411873, Q121757953, Q142434678,
  Q142434704, Q142485643). It costs more; the model is set in the OpenAI dialog.
- **Not trusted:** the model's answer is held to a JSON schema (these properties, typed values, units from a list).
  A fact whose quote is not in its text word for word (case, accents and punctuation aside; parts cut with …) is
  left out, listed under *more left out*. Item values are the article's own link in the quote when there is one
  ("gótikus" in `[[Gótika|gótikus stílus]]`), marked *linked in the article* and picked; otherwise a Wikidata
  search, of which the mapper picks one (nothing is picked for them). Dates keep the precision the text gives
  (year, decade, century, *circa* as P1480); before 1583 they are Julian, as Wikidata asks.
- **Wikidata's values:** a value the item has already is shown greyed, not offered (a date counts as present when
  Wikidata has it at that precision or finer); where one value is expected and Wikidata has another, both are
  shown and the mapper decides.
- **Adding:** nothing is ticked at first. *Add N statements* makes one `wbeditentity` edit with the mapper's
  Wikidata account (§ 4.7), each statement referenced with P143 (the Wikipedia or Commons the text is from),
  P4656 (the revision's permanent link) and P813 (today). The edit summary names the pages and says the
  statements were proposed by an AI model and checked one by one.

### 4.11 Identify mappable things from Wikipedia

Task 3. *Read the area's articles…* offers, grouped, in the area's language (its own article in English too):

- **the area's article;**
- **its parts:** OSM's place objects in the area (`place=suburb`, `quarter`, `neighbourhood`, `village`, `hamlet`…)
  with their `wikipedia` or `wikidata` article, then Wikidata's settlements and parts located in it. OSM comes
  first because it needs no query service: on 11 December the app's query for Salgótarján's parts came back empty
  though both services answer it (an empty answer is now asked of the other service too), and OSM also knows the
  housing estates (Beszterce-, Gorkij-, Kemerovó-, Napsugár-lakótelep) that Wikidata does not list as parts;
- **lists and topic articles** ("Salgótarján látnivalói", "… gazdasága", "… városrészei és lakótelepei"): titles
  starting with the area's name (prefix search), titles with its name in them (title search), the area article's
  links naming it, and the articles of its Wikipedia category and its subcategories (the item's main category,
  P910). No word lists: what is a topic is decided by Wikidata. Left out are articles whose item has coordinates
  (one object, with its own item: task 7 reads those), and people, organisations, roads and transport lines,
  events and sports seasons (P31/P279*); an article with no item only when its title starts with the area's name.
  Lists first, then titles starting with the area's name. Salgótarján: 2 own, 9 parts, 25 lists and topics.

Any other title can be entered. The mapper ticks which; each is read in one call
by the OpenAI model of § 4.10, cut at 150 000 characters (town articles are long), and what it gives is kept per
area (`finds/r<relation>.json` in the data folder), so a restart costs nothing and an article is never read twice.

- **What is asked:** the things the article says stand, or stood, in the place and have a name of their own:
  buildings, churches, monuments, statues, plaques, fountains, parks, cemeteries, bridges, towers, ruins, museums,
  schools, stations, mines, caves, springs, streams, notable trees, hills. Not events, people, streets, the
  settlement itself or its quarters (they have items), and not companies, mining companies or trusts: their mines
  and buildings, by their own names. For each: its name (base form; the local name when an English text gives it)
  and English name, its kind in the text's language and in English, its **sort** (one of the list below, or
  "organisation", which is left out), its address when given, the sentence naming it, and the facts of § 4.10.
- **Checked:** its sentence must be in the text word for word and name it: every word of the name of four letters
  or more is there by its first four ("Petőfi-szobrot" names "Petőfi-szobor"; "a Petőfi-szobor" does not name
  "Kossuth-szobor"). A name with a company form (Rt., Zrt., Kft., Tröszt, Ltd., GmbH…) is a company, not a place,
  and is left out.
- **Sorts.** Each sort has the Wikidata classes an item of it is (through P31/P279*, all checked on Wikidata on 11
  December) and the OSM tags an object of it carries (from the OSM wiki's keys):

  | Sort | Classes | OSM |
  |---|---|---|
  | church | church building Q16970, structure of worship Q1370598, chapel, cathedral, temple, mosque, synagogue, monastery | `amenity=place_of_worship`, `building=church/chapel/…` |
  | castle | castle Q23413, fortification Q57821, château, manor house, palace, ruins Q109607 | `historic=castle/fort/manor/palace/ruins/archaeological_site`, `castle_type` |
  | museum | museum Q33506, art museum, art gallery | `tourism=museum/gallery`, `amenity=arts_centre` |
  | station | railway station Q55488, railway stop Q55678, station, bus station, metro station | `railway=station/halt`, `public_transport=station`, `amenity=bus_station` |
  | railway | railway line Q728937, railway Q22667, rack railway Q378445 | `route=railway`, `railway=rail/narrow_gauge/abandoned/…` |
  | watercourse | watercourse Q355304, river, stream Q47521, canal | `waterway` |
  | water | body of water Q15324, lake, reservoir, artificial pond | `natural=water`, `water`, `landuse=reservoir/basin` |
  | spring | spring Q124714 | `natural=spring`, `man_made=spring_box/water_well` |
  | landform | landform Q271669, mountain, hill, plateau, mountain range, valley | `natural=peak/hill/ridge/valley/plateau/rock/…`, `place=locality`, `boundary=region` |
  | cave | cave Q35509 | `natural=cave_entrance` |
  | mine | mine Q820477, mine shaft Q556186, adit Q58917, quarry Q188040 | `man_made=adit/mineshaft`, `landuse=quarry`, `historic=mine/…` |
  | monument | monument, memorial, statue, sculpture, commemorative plaque, war memorial | `historic=memorial/monument/wayside_cross/…`, `memorial`, `tourism=artwork` |
  | park | park, garden, cemetery | `leisure=park/garden/nature_reserve`, `landuse=cemetery`, `boundary=protected_area` |
  | sports | stadium, sports venue | `leisure=stadium/pitch/sports_centre/…` |
  | structure | bridge, tower, observation tower | `man_made=bridge/tower/…`, `bridge`, `tower:type` |
  | building | building Q41176, school, hotel, theatre building, library, factory, glassworks, museum, facility | `building`, `amenity`, `shop`, `office`, `tourism=hotel/…` |
  | settlement | human settlement, neighbourhood, suburb, quarter, housing estate, mining community/settlement | `place`, `landuse=residential` |
  | other | any | any |

  A building's sort (church, castle, museum, station, mine, sports, structure, building) also takes a plain
  `building=*` on OSM and, with a name 90 % alike, an item that is only a building. No object is a road, a
  platform, a stop position or an administrative or statistical boundary. Finds read before the model gave a sort
  get one from their English kind ("parish church" church, "mine shaft / gallery" mine, "residential towers"
  building).
- **Names.** Alike means by whole words (a near spelling of a word counts), not by the spelling of the whole name,
  which rated "Karancs út" 0.81 against "Karancs szálló". The kind's words may be left out on either side
  ("Zagyvapálfalva" is the station "Zagyvapálfalva vasútállomás", "Jézus Szíve templom" the "Jézus Szíve
  főplébánia-templom"), and what is in brackets ("József lejtős akna (múzeum)"); then the names count as 95 % alike.
- **Its item.** Candidates: an item of the analysis named like it; the item of the article the sentence links for
  it; the item on an OSM object of its sort named like it; a Wikidata search by its names (label or alias alike).
  A candidate is kept only when its name is 80 % alike, its classes fit the sort (one of the sort's; never a human,
  a taxon, an event, an ethnic group, a year, a list or a disambiguation page; an item with no class of any sort
  only with a 90 % name), and it is here: located (P131, P276) in the area or one of its items, with coordinates
  within the area's objects (3 km margin), linked from the sentence, or on an OSM object here. An OSM object of the
  sort, named like the find, carrying the item, says what it is better than its classes (Salgó vára, Q617538, is a
  mountain on Wikidata, a castle on OSM). With a 90 % name and here, it is **sure**; one sure candidate, or one
  ahead of the others, is the find's item, without asking. The link must be the thing's: the sentence's link text
  must stand there by whole words, and the name must be the link's or the link the name's, not a part of it.
  Until 11 December a link on any part of the name was taken: "Jézus" in "Jézus Szíve főplébánia-templom",
  "Salgótarján" in "Salgótarjáni Kőszénbánya Rt.", and "őz" (roe deer) inside "József" (catalogue 95).
- **Where it stands** (the list's states):
  - *Already mapped* (done): its item is on an OSM object here;
  - *On Wikidata* (done): its item exists; OSM objects of its sort named like it without an item are offered for
    it under Link OSM to Wikidata, or nothing on OSM has its name;
  - *Check*: an item may be it (*This is it*), or a Commons category of task 1 with a name 85 % alike: created from
    there the item gets the category and the photos' coordinates;
  - *New*: no item.

  A found item can be turned down (*Not this item*); the find is then open again, with its other candidates.
- **One thing once.** Finds with the same item are one, and so are finds of one sort whose names are the same
  without the kind's words (the Hungarian and English articles' "Karancs" and "Karancs mountain", "Salgó vára"
  and "Salgó Castle"); it keeps the name of the one with the item, the others' names shown as *Also*, and their
  facts joined.
- **Checked again** when the checks change: the file keeps the version of its checks, and an older one is checked
  again when the area is opened (the sentences' links read again from the articles; no model is asked).
- **Created** in one `wbeditentity` edit with the mapper's account: the labels (the name in the text's language,
  the English name; editable), descriptions if given, the class picked (offered: the sort's own class, then a search
  for its English kind and its own kind, only those that are classes, with P279), located in the area (P131) and
  its country (P17), the street address when the text gives it and the mapper keeps it, and the facts ticked.
  Class, address and facts are referenced as imported from that Wikipedia (P143) with the revision (P4656) and the
  day (P813). No coordinates and no sitelink: OSM data never goes into Wikidata, and the article is the town's,
  not the thing's.
- **Linked on OSM** in task 5: the OSM objects of its sort named like it (up to five, a matching `addr:street`
  counting extra), for a new item and for a found item they lack, until the analysis finds the item itself. Only
  objects with no `wikidata` are offered.

### 4.12 House and vehicle types

Task 4. Objects built after one design carry its code: `building:design=*` (OSM wiki, Key:building:design: "the
nomenclature according to which a building was built", 1 074 uses worldwide; in Hungary 1 130, the house types of
Wekerletelep, Budapest XIX: `Á.K.III.` on 112 buildings, `F.V.` on 80…). Vehicles on display carry their model,
`model=*` (§ 4.5). A type's item is linked from each object with the secondary-key pattern of Key:wikidata:
`model:wikidata` (approved, 6 348 uses) and `building:design:wikidata` (14 uses in Hungary, all pointing at
Q142179852, the S.E.V. house type; no wiki page yet).

- **Found:** a house type's item is the one most of the area's objects of that design carry in
  `building:design:wikidata` (a list or a malformed value never counts), else an item naming the tag in P1282
  (`building:design=S.E.V.` on Q142179852). A vehicle model is looked for by § 4.5 first; vehicles it finds no
  model for are grouped by `model=*`, and a model other vehicles here carry in `model:wikidata` is offered for the
  rest.
- **Linked:** a type with an item gets one row in task 6 (source *the type*) with every object of the type lacking
  the key; the mapper ticks it once for all of them. Objects that have the key are left alone, as are objects that
  are not buildings (`building` or `building:part`) or not vehicles on display.
- **Created** (types with no item, the most objects first; Budapest XIX: 27 house types, `Á.K.III.` on 56 open
  buildings): in one edit with the mapper's account, the labels and descriptions set (offered: "<code> house type"
  and "house type in <area>" in English, the code in the area's language). A house type is an *instance of type of
  building* (Q811102, Wikidata's metaclass for building typology) and a *subclass of building* (Q41176) or a
  narrower class the mapper picks (house, apartment building), with its OSM tag (P1282) so that the next analysis
  finds it, located in the area (P131) and its country (P17). Q142179852 has the two the other way round (P31
  building, P279 type of building); new items follow the metaclass's own description. A vehicle type is an instance
  of its kind's model class: aircraft model, rolling stock class, combat vehicle model, car model, ship class. The
  link row appears at once, before Wikidata's query services know the item.
- **Not copied from OSM:** architects (`architect:wikidata` on the houses), dates and pictures are added on Wikidata
  from sources. The code and its tag are the type's name and OSM's tagging scheme for it, not data about OSM's
  objects.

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
- **The area's edits, whole.** The status file keeps only link tags, so objects mapped, renamed or retagged since
  the extract stayed invisible until the next extract (Peter, 10 December: a memorial area mapped the day before,
  a renamed plaque, two locomotives retagged from `historic=memorial`). So every analysis in the app
  (`AnalyzeOptions::fresh`; `--fresh` in the CLI) also asks the OSM API for the changesets closed after the
  extract's data time whose bounding box meets the area's (100 per call, at most 1,000), downloads each, and
  keeps every element's newest version made after that time (`live::area_edits`). Nodes are placed by their own
  position; ways by a node in the downloads or, failing that, by asking for their first node; relations by a
  member in the area or among the edits (at most 30 others are fetched whole to see). Changed ways and relations
  are read with `/full` for their shape. Every edited element replaces the extract's copy; deleted or untagged
  ones drop out, and their wikidata links in the index follow. Salgótarján on the 8 December extract: 32
  changesets, 4,843 elements, about 30 s. If OSM cannot be reached the analysis goes on with the extract.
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
  `operator:wikidata` may go on a building with an item of its own, and except a building whose item the mapper
  chose to move to `operator:wikidata` (§ 2.4): then, and only when `operator:wikidata` is empty or holds that
  item, `wikidata` is replaced; the review shows it before and after (`export::new_tags`).

## 7. Other rules

- **Wikipedia language:** among the country's official languages, the one whose `name:xx` is most frequent in the
  area. Wikidata lists minority languages as official (German for Hungary), which gave `de` for Pécs.
- **QLever:** UNION queries are slow; labels, aliases and descriptions are separate queries. Transport errors and
  429/5xx are retried with backoff.
- **Fresh answers:** an analysis in the app asks Wikidata (QLever, else query.wikidata.org), PetScan and Wikipedia
  afresh: the mapper opening an area expects the items made or changed yesterday (Peter, 10 December; A21 052's
  new P131 was missing for a day). Answers are still saved, and used when both Wikidata services fail, with a
  note. Commons' photo locations and parent categories stay kept for 30 days, being slow to ask and slow to
  change; Commons categories asked when an item is opened, a day. The CLI reuses answers up to a day old unless
  given `--fresh` (catalogue 68). QLever's copy of Wikidata itself is updated about daily.
- **Wikipedia, Commons and Wikidata APIs:** an answer with an `error` body is never kept, and one kept by an
  earlier version is asked again; maxlag, "too busy" (GeoData runs on the search cluster) and `ratelimited` are
  retried like 429 (catalogue 62).
- **No machine translation:** an item labelled only in another language ("Saint George Orthodox Church
  (Pomáz)", "Church of St. George, Somberek", the Esperanto church items) shares no name word with "Szent
  György-templom". Matching stays fast and cheap: such an item still gets a candidate from a fitting type within
  30 m (Somberek: *Unsure*, 0.44, 4 m away), and a person sees the match at a glance. The dedication (P825) would
  not help: of 103 Hungarian church items without a Hungarian label, 6 have one (QLever, Nov 2026).

## 8. Anomaly catalogue

Each row with a concrete outcome on a test area also has an expectation in `regressions.json`, checked on real
data by `bme check <pbf>` before every commit (Peter, 10 December: "a catalog from all our past errors to avoid
regressions"). It runs the areas as the app does (fresh answers, OSM edits since the extract, the app's status
file), so an item linked on OSM since passes as done, and a known failure is marked `open` until it is fixed. A
new row with such an outcome gets its expectation in the same commit.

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
| 51 | Items without coordinates whose Wikipedia article has them | an item with no P625 and no location claim never reached the app; one with a location claim was matched by name alone | the article's point (GeoData, main point) stands in for the item's when the item is a place (`article_place`, § 2.1) | `wikidata::tests::which_articles_are_places`. Budapest VI and Sopron: none (every geotagged article's item has P625). Zagreb Donji grad, Maksimir, Gornji grad: 8, new suggestions the Japanese and Ukrainian embassies and Kuća Lacković-Žigrović; the ministries, filed under geographical feature, now stay out. Vienna Innere Stadt: 9, the Liechtenstein embassy suggested, Kleines Café unsure (no class); the Josephinische Säule and the Brazilian embassy are not on OSM by name |
| 52 | Commons categories without a Wikidata item | invisible: the app reached Commons only through items, and such categories have no coordinates on Commons | found under the area's category with PetScan, placed by their photos, matched by address, street name or name (§ 4.6) | `commons::tests::category_kinds`, `spread_of_photos`. Sopron: 184 rows, 154 sure: 94 houses by address, 53 streets, 37 named objects (busts, statues, schools, Lenck-villa, a locomotive). Vienna Innere Stadt: 48 rows, 18 sure, all right (cafés, a pharmacy, a cinema, houses). Zagreb Gornji grad: 4 rows to check, English titles ("Josip Lang Square"). Fixed on the way: a street's category on a shop's address, a bust on a street of the same person, one row per way of a street, a bus stop as a street; in Vienna a part's category on the whole ("… (Grand staircase)", "… Interior"), a house number on its square, an event |
| 53 | A first Commons analysis took over ten minutes (Szombathely, 23 November) | the User-Agent had no contact details, so Wikimedia counted the app as unidentified: 10 requests a minute, every later one answered 429 and retried 5 s on | the User-Agent names https://basilical.com (200 a minute: 15 quick requests all answered, against 5 before); `Retry-After` is honoured; requests are spaced 0.3 s; a category's photo coordinates are kept 30 days. Szombathely, 383 categories: 2 minutes cold, 10 s warm. Three requests at once did not help (95 s): the limit is per minute. Asking by area instead (GeoData on Commons files) found 17 of 109 categories | manual: `bme match` with an empty `mediawiki` cache; curl burst with each User-Agent |
| 54 | Commons categories without an item could not become items | the app only linked them to OSM objects (`wikimedia_commons`); a category no OSM object matches was not shown at all | *Create items*: placed inside the area, sets and parts left out, created through QuickStatements from Commons data, found again through Commons, then linked on OSM (§ 4.7). Szombathely: 167, 103 on OSM | `commons::tests::labels_of_new_items` (labels, addresses, sets) |
| 55 | The first item created with the app (Q142259898, Faunok szökőkút, Szombathely) stayed "Opened", and running the batch again failed with "The save has failed." | the app asked Commons for the category's item, and Commons had not recorded the new link yet; the second batch tried to give the same Commons category to a second item, which Wikidata refuses | asked of Wikidata by sitelink instead; *Create on Wikidata* checks first and does not open a batch for a category that has an item. The item had been saved although the mapper cancelled in QuickStatements, without a class: the button now needs a label and a class, and a made item gets *Add these to Q…* | manual: `wbgetentities` for the category found Q142259898 while Commons showed it unconnected |
| 56 | Commons categories without a sitelink whose item exists were offered for a new item | the item named the category only in P373, or had the same name and place but no Commons link; a second item would be a duplicate | task 2 connects the category to the item; the analysis also drops categories that have an item since PetScan's answer (§ 4.8) | manual: Szombathely, Sopron runs (1 and 5 found; the three items made on 23 November left out) |
| 57 | A new item's coordinates were partly camera locations | the middle of all of a category's photo coordinates mixed where photos were taken from with where the thing is; one set ("Plaques in Sopronkőhida") had one object location 5.9 km away | P625 only from object locations that agree and lie near the photos; camera locations only place the category and find its OSM object; the map tells the two apart (§ 4.7) | manual: GeoData `primary` on Lenck Villa (19 object, 11 camera), Faun fountain (3, 9), Hotel Palatinus (2, 0); Szombathely and Sopron counts |
| 58 | Graves at Kerepesi given to better-known namesakes (Józsefváros, 29 November) | a grave's name was matched on fame alone: "Rubik Ernő" went to the inventor, who is alive, instead of his father the aircraft designer; Zala György to a canoeist, Mészöly Géza to a footballer; the cenotaph marked `subject:wikidata` = Petőfi was offered as his burial | graves: a person buried within 1.5 km (P119) wins, one buried elsewhere loses, the living are dropped; a grave with `subject:wikidata` gets no `buried:wikidata` from its name (§ 4.3). 92 named graves: sure 68 → 84, four picks corrected | `secondary::tests::graves_go_to_whoever_lies_in_this_cemetery`; measured, Budapest VIII |
| 59 | Józsefváros could not be found, Erzsébetváros could (30 November) | the search read only `name`; both districts are named by number ("VIII. kerület") with the quarter's name as `alt_name`, and Erzsébetváros has an extra admin_level 10 relation under that name | other names are indexed and searched (§ 2.0); index version 3 | `pbf::tests::districts_are_found_by_their_other_names`; `bme boundaries` for Józsefváros, 8th district, Erzsébetváros |
| 60 | Creating an item failed with maxlag, even a single one, and *Check Wikidata* then said it was not there (Bust of István Moóri, 6 December) | QuickStatements gives up on Wikidata's maxlag answer; the check was right: no item had been made (Wikidata, searched every way, had none, and the category was unconnected on Commons). QuickStatements makes an item in one edit, so nothing was half made | the app makes the item itself in one `wbeditentity` call (§ 4.7), without maxlag (row 61) | `wikimedia::tests::a_new_item_has_everything_the_batch_had` |
| 61 | The first edit by the app itself was refused for 5 minutes: "Waiting for wdqs1014: 1265.8 seconds lagged" (7 December) | every edit carried `maxlag=5`, and Wikidata counts the query service's lag in maxlag: 21 minutes behind, so no edit would have gone through for as long as that lasted | interactive edits carry no maxlag (Manual:Maxlag parameter: interactive tasks, where a user waits for the result, may omit it); a busy answer (429, 5xx) is still waited through | `wikimedia::edit`; the next create on the same lag |
| 62 | VIII. and XI. kerület had no Wikipedia articles at all (8 December); the app showed no article points there | GeoData answered "Search is currently too busy" (`cirrussearch-too-busy-error`) with status 200; the error body was kept in the cache and read as an answer with no pages, so the areas stayed empty for as long as it was kept. 14 such answers were in the cache, the oldest from 23 November | error bodies are never kept, cached ones are asked again, "too busy" and `ratelimited` are retried; when the retries run out, the articles are skipped with a message instead of silently | manual: `bme articles` r1606100 r221998 before and after: 0 → 213 and 0 → 181 articles |
| 63 | A created item got Wikidata's warning "An entity with located in the administrative territorial entity should also have a statement country" (9 December) | the app gave new items P131 and no P17, as the QuickStatements batch had | the item also gets the area's country (P17), read from the area's item: preferred, else normal, never deprecated | `wikimedia::tests::a_new_item_has_everything_the_batch_had`; `country_of_test_areas` (ignored, asks Wikidata): Sopron → Hungary, not Austria-Hungary; VIII. kerület → Hungary |
| 64 | *Instance of* offered "szobor", "emlékmű" in an English app (9 December) | the class search asked Wikidata for labels in the area's language (`uselang=hu`); the classes from parent categories were already English | the search still matches in the area's language, the labels come in English (`uselang=en`) | tried on Wikidata: "szobor" → sculpture, group of sculptures; "memorial" with `language=hu` → memorial |
| 65 | Hotel Karancs (Q141535302) not suggested on its building, "Az egykori Karancs Szálló" (10 December) | the class ("former hotel" → `tourism=hotel`) did not fit `building=hotel` + `disused:tourism=hotel`, and "Az egykori" ("the former") lowered the name to 66 %: score 0.56 | lifecycle prefixes fit, a `building=` of the class's value fits at 0.8 (at 1 it tied IntercityHotel Budapest's building outline with its hotel); names are also compared without a leading "former" word (`names.json` `former_words`: hu, de, en) | `matching::tests` (type: disused, building, not demolished), `language_examples` (kind former); Salgótarján: Q141535302 suggested, 1.00; all test areas compared before and after |
| 66 | A bus line went on its direction routes although it has a route master (Salgótarján 4-es busz, r8357152; 10 December) | the item was found by `ref`, which only the routes carry; the master has `name=4` only | a candidate route moves up to its route master, unless the master has another item | `matching::tests::a_line_goes_on_its_route_master`; Salgótarján: all 27 bus lines now on their masters |
| 67 | Üvegfúvók (Q142434678), made into an item in the app, could not be put on OSM (10 December) | the OSM-link row needs the category among the Commons finds, which keep only categories without an item; the item itself was not yet among the area's items (query kept 24 h, QLever's copy) | categories with a decision *created* are always looked at (`AnalyzeOptions::created`; the CLI reads them with `--decisions <app data dir>`) | Salgótarján with Peter's decisions: 105 categories instead of 91, Üvegfúvók on n5286854377 |
| 68 | Opening Salgótarján on a new extract did not show items made or changed the day before (A21 052 with its new P131; 10 December) | every Wikidata, PetScan and Wikipedia answer was reused for 24 hours, whatever the extract | the app's analysis asks them afresh (`AnalyzeOptions::fresh`); kept answers only when both Wikidata services fail; Commons photo data still kept | Salgótarján with an empty cache: A21 052 and MÁV 377-210 come in through P131 |
| 69 | "A21 052 (Salgótarján)" was never asked about (10 December) | a title must share a rarer word with the area or name the place; "A21" is short, "052" a number, and the place was in brackets, which were dropped before the check (the comment said they counted) | the brackets count for naming the place | categories offered to create, before → after: Sopron 261 → 299, Pécs 189 → 222, Veszprém 143 → 151, Salgótarján 91 → 103, Nőtincs 0 → 1, the rest unchanged; the new ones are statues, reliefs, fountains, gates and houses, and some bus lines ("Bus line 3 (Pécs)"), whose items exist without a Commons link: left to the mapper |
| 70 | The locomotives MÁV 377-210 and A21 052 found no candidate though OSM has `historic=locomotive` + `ref=377.210` / `ref=A21 052` (10 December) | no class up their tree has OSM tags on Wikidata, so the type never fitted and a ref in the name did not count | rolling stock fits `historic=locomotive` and `historic=railway_car`; the ref then counts as a 0.85 name | Salgótarján: classes "tank locomotive", "Rába M 033" now carry the tags; the nodes' new tags (9 December) are after the 8 December extract; they reach the analysis through the area's changesets (catalogue 71) |
| 71 | Országzászló Emlékhely, Millenniumi tabló, A21 052 and MÁV 377-210 showed no OSM object though Peter had mapped, renamed or retagged them the day before (10 December) | the status since the extract follows only link tags; the new relation r22921105, the new name of n3469960224 and the new `historic=locomotive` of the two nodes were not seen | the area's changesets since the extract are read from the OSM API and their elements replace the extract's (§ 5) | Salgótarján: all four now have the object as candidate; three suggested |
| 72 | Országzászló Emlékhely stayed unsure with its memorial area at 0.99 (10 December) | the flagpole node "Országzászló" inside the area scored 0.88, a lead of 0.11 | a less fully named rival inside the best candidate's outline does not count as the second (§ 2.4) | |
| 73 | No way to link an item to an object the matcher did not offer (Peter, 10 December) | candidates come only from the matcher | the mapper enters node/way/relation and id, sees name, place and distance, then links (§ 2.4) | |
| 74 | December 8. emlékmű (Q142434719) never got its node n1843539390 "1956.December 8-i sortűz emlékhelye" (10 December) | the item has no coordinates, so a candidate needs a 0.7 name; the names are too unlike | an object whose `subject:wikidata` is among the item's P547 is taken in and counts as a 0.85 name (§ 2.4); the item needs P547 = Q27502491 on Wikidata | |
| 75 | Category:Church of the Nativity of the Virgin Mary in Salgótarján and Category:Lutheran Church in Zagyvapálfalva were not offered to Q117197138 and Q118411874 (Peter, 10 December) | the items have no coordinates and only an Esperanto label, so neither the 250 m nor the name rule could reach them; their images sit in the categories | an item whose image (P18) is in the category is offered (0.85; 0.95 when the file has the category's name), unless the category holds several items' images, the image is in several categories not naming the item, or the item lies over 250 m away (§ 4.8) |
| 76 | An opened Commons category showed only its title and photo count, though its page often gives the building date, the architect, the monument ID (Peter, 10 December) | the app read only the category's photos | its Commons page is shown as text and links when it is opened (§ 4.6) |
| 77 | Városköszöntő térplasztika (Q142448337), made in the app from its Commons category, showed "Not on OSM" with no way to give its object (Peter, 10 December) | the object box was only in the item view; a created item's link shows only the objects matched to its category during the analysis | the created item's OSM link has the same box (§ 2.4) |
| 78 | Q117197138, Q118411874 and Q118411872, connected to their Commons categories, showed "Not on OSM" though their churches are mapped (Peter, 10 December) | a category matched objects only by name, and the English titles share no word with the Hungarian names (Kisboldogasszony-templom, Evangélikus templom, Jézus Szíve templom) | the one object of the category's class at its photos is taken, unsure; the class also comes from the linked item's P31 (§ 4.6); the view says "connected to" for a category connected to an existing item, not "made from" |
| 79 | 10-es busz (Q1484187), a former Salgótarján bus line, was shown as an item to map (Peter, 10 December) | Wikidata ends it with state of use (P5817) "decommissioned", not with P576 | a line whose state of use says it ended is dissolved: under *Other*, never suggested (§ 2.2) |
| 80 | Q85983082 (Szent András apostol, Zagyvaróna) found no object; it is w372968876 (Peter, 10 December) | no coordinates and only an Esperanto label, so no name word in common | an object whose name holds the item's namesake (P138) is a candidate when the type fits (§ 2.4) |
| 81 | Category:County Hall (Salgótarján) found no object; it is w413076664 "Megyeháza" (Peter, 10 December) | "County Hall" and "Megyeháza" share no word; its class, built structure, has no OSM tag, and the building is `building=yes` | the one building whose outline holds three or more of its photos' object locations is taken, for a built structure (§ 4.6) |
| 82 | The type rule's first run took the building for a relief, a bust and frescos on it, and the Radnóti statue for the Felszabadulási emlékmű (10 December) | a part's photos lie on its building; 60 m reaches the next statue | categories under a thing's own category are left out, a trailing part word makes a part, and a point must lie within 30 m (§ 4.6) |
| 83 | Category:Fegyvert fogó munkás (Tar István) showed "Not on OSM", though n1856993409 has `wikimedia_commons` naming it (Peter, 10 December) | objects with `wikimedia_commons` were left out of the search, the one naming it too | an object naming the category is its object (§ 4.6); about 90 such in the test areas |
| 84 | Category:Local bus station, Salgótarján is still not found; it is n1843906473 "Helyi autóbusz-állomás" (Peter, 10 December) | its parents ("Bus stations in Salgótarján", "Rákóczi út") and grandparents name no class on Wikidata, so neither the type rule nor the building rule applies | P4224 = bus station (Q494829) added to Q27763740 (Category:Bus stations in Hungary) with Peter's OK: found by type, 24 m from its photos (10 December) | `regressions.json` |
| 85 | Past fixes were checked on real data only by hand, so a later change could undo one unnoticed (the type rule's first run took buildings for their reliefs; found only by reading its output) (Peter, 10 December) | the catalogue was a document; only some rows had unit tests | `regressions.json` and `bme check`: the catalogue's concrete outcomes, checked on the test areas | `bme check` |
| 86 | Category:Zagyvapálfalvai felső temető found no object; it is w546082481, an unnamed `landuse=cemetery` (Peter, 10 December) | the class is three levels up: only "Cemeteries in Hungary" has P4224, and the walk stopped at the grandparents | past the grandparents the walk goes on along the same set of larger places (same words before " in "/" of "), up to four levels (§ 4.6); the lower cemetery (r5249389) is found too | `same_set` test, `regressions.json` |
| 87 | Category:Statue of sitting peasant (Salgótarján) got the class "Wikimedia category" and no object; it is n13690656472 "Ülő paraszt" (Peter, 10 December) | a grandparent, "Outdoor sculptures by country", contains (P4224) Wikimedia categories; that class has no OSM tag, and having a class stopped the walk further up | classes that are Wikimedia's own kinds (subclasses of Q17442446) are never taken (§ 4.6); once the category was made into Q142453207 (statue), its item is suggested for the node | `regressions.json` |
| 88 | Category:Zemlinszky Rezső út, 9 (Salgótarján) and then its item Q142453822 found no object; it is w547714047 (Peter, 10 December) | the building carried `wikidata=Q142342741`, the county government office, so it was closed to the category and the item (whose best candidate became the street), and its `addr:street` says "utca" where the title says "út" | a plain building whose item is no built structure stays open to the house category and to a building item, the office moving to `operator:wikidata` on saving (§ 2.4, § 6; Peter's decision); a street differing only in its street word counts, unsure (§ 4.6): Állomás utca 6 now finds w605883833 (Állomás út 6) | `export::tests::housed_item_moves_to_operator`, `same_street` test, `regressions.json` |
| 89 | Category:Memorial plaque to the statue of John of Nepomuk, Category:Kingdom Hall in Salgótarján and Category:Monument of Stephen I of Hungary (Salgótarján) found no object; they are n14477147796, w548701834 and n5286475234 (Peter, 10 December) | no plaque or Kingdom Hall set up to Hungary had P4224, and a "monument" class wanted `historic=monument` where OSM has `historic=memorial` | a set without P4224 takes the class whose Commons category is its head ("Kingdom Halls" is Kingdom Hall); a monument fits `historic=memorial` (§ 2.4, § 4.6); P4224 added on Wikidata to "Plaques in Hungary" (commemorative plaque) and "Bus stations in Hungary" (bus station), with Peter's OK | `type_score` test, `regressions.json` |
| 90 | Category:Pécs Bus Station lost its object when r224132 got `wikidata=Q138835511`, and nothing offered it to that item (10 December) | objects with an item are closed to categories, and the item's Hungarian label shares no word with the English title | the item on the one object of the category's class at its photos is offered when it has no Commons category (§ 4.8) | `regressions.json` |
| 91 | After a save the app stepped to the next object of the add-tags list, which said "Saved · Undo" though it had not been touched (Peter, 10 December) | the list counts an item saved earlier and since seen linked on OSM as linked, but its detail still showed that old decision | the detail shows the same as the list: such a decision is history, and the item is linked (`decided::shownDecision`) | `tests/decided.test.ts` (`npm test`) |
| 92 | Q118411872 (Jézus Szíve templom, w372968864) said "Add 0 links" with `wikipedia` ticked (Peter, 10 December) | ticking a box changed the choice but did not draw the detail again, so the button kept the count from when the item was opened, when the Esperanto article was unticked | every tick draws the detail again, keeping its scroll; the count is `decided::linksToAdd` | `tests/decided.test.ts` (`npm test`) |
| 93 | Q142448337 (Városköszöntő térplasztika, n14475877290) offered `artist:wikidata` again right after it was uploaded (Peter, 10 December) | the analysis was made before the upload and nothing took the saved tags off its "missing"; the "Saved" banner had hidden this until row 91 | tags of a decision saved in this session count as on the objects (`decided::stillMissing`), and adding more to that item keeps them in its decision | `tests/decided.test.ts` (`npm test`) |
| 94 | Row 89's refinements gave up Domus Áruház, Keleti Városrészi Óvoda and Gosztonyi Lapidarium in Pécs (Peter asked to fix them, 10 December) | own tags only missed a retail building mapped `building=commercial`; "cultural property" counted as a class and stopped the walk; a tie dropped both categories in one building | the inherited tags are tried when the own find nothing; heritage listings are no class; a tie offers each (§ 4.6). Not won back: Corpus 1993 (Veszprém), whose earlier object was another statue ("Ödön, az utcazenész"), and the Three Graces fountain, an unnamed sculpture 15 m from the only camera | `regressions.json` |
| 95 | Salgótarján's finds offered Jézus (Q302) for "Jézus Szíve főplébánia-templom", the town for "Salgótarjáni Kőszénbánya Rt.", the roe deer (Q122069) for "József lejtősakna", "2015" for a renovation "2013–2015", magyarok for "Magyar-bányai-forrás" (Peter, 11 December) | the sentence's link was taken when its text was inside the name, even inside a word ("őz" in "József"), or its first five letters matched | a link stands in the sentence by whole words and is the name, or holds it, or (two words or more, half the name) is held by it (§ 4.11, § 4.10); the item must also be of the find's sort and here; a company name is left out. Unit tests `finds::tests`, `facts::tests::the_articles_link_names_the_item` (bme check cannot run the model) |
| 96 | Garzonházak, Zagyvapálfalva vasútállomás, Medves-fennsík and others were under *Check* though Wikidata has them under the same name, many mapped; Karancs szálló, the Karancs and Karancs-patak were given "Karancs út", the castle the Salgó-patak, the station the bus stops on its access road (Peter, 11 December) | a found item always waited for *This is it*; an OSM object needed only a name 80 % alike by `name_similarity`, whose spelling score rates any two names starting alike as close | sorts (§ 4.11): an item with the name, a class of the sort and a place here is the find's item, and the find is *On Wikidata* or *Already mapped*; objects must carry a tag of the sort and be alike by whole words; the area's 69 finds checked again (`bme finds … --recheck`, on the 8 December extract, without the analysis' items): 6 companies left out, 2 merged, of 61 10 already mapped, 7 on Wikidata with OSM objects to link, 4 on Wikidata, 1 to check, 39 new; unit tests `finds::tests` |
| 97 | Category:Saint Emeric Church (Kalocsa), connected by Peter to Q118411786, was under *Not on OSM* in task 5, though w251031334 has carried `wikidata=Q118411786` and the category for long (Peter, 11 December) | the category's objects were looked for only among objects with no item; and the row linking a connected category's item on OSM was added even when the analysis knew the item | an object carrying an item and the category is the category's object, and its item is offered at score 1 (§ 4.8; four categories in Kalocsa); the linking row is left out when the analysis knows the item (its own row in task 5), and is *Already on OSM* when an object here carries it |
| 98 | "OpenAI does not offer the model gpt-5-mini to this key: … has been deprecated" (Peter, 12 December) | the app's default model was withdrawn by OpenAI; the dialog had saved it as the chosen one | default `gpt-5.4-mini` (tested with a structured answer on the key); a withdrawn model gives way to the newest mini the key lists, once per call; the old default counts as unset; the dialog lists the key's models (§ 4.10). Unit test `facts::tests::a_withdrawn_model_gives_way_to_the_newest_mini` |
| 99 | Q142485643 (Hűvösvölgyi út 85) was offered a height of 1912 m from "Építés éve: 1912.", and an architect "Janszky Béla és Szivessy Tibor" with no item (Peter, 12 December) | a quantity was not checked against its quote; the instructions never said one value per person, and no item is two people | a measure's quote must give the number with its unit; item values naming several are given apart by the model (`others`, any language), one fact each (§ 4.10). Unit tests `facts::tests::a_measure_needs_its_unit_in_the_quote`, `several_names_are_several_facts` |
| 100 | The inception "Épült: 1936." of Pasaréti út 7 (Q121757953), in its image's Commons description, was not offered (Peter, 12 December) | the model gave it, but a quote needed three words, so it was dropped as "not in the text" | two words do when they stand in the text exactly as quoted; the message of a dropped quote shows it (§ 4.10). Unit test `facts::tests::a_short_quote_counts_when_it_stands_as_written`; checked with `gpt-5.4-mini`: inception 1936 and the architect |
| 101 | No inception was offered for Salgótarján's Lutheran church ("1882-re épült fel"), Üvegfúvók ("Felállítás 1983") or Radnóti Miklós ("Felállítás 1970"); Üvegfúvók was offered its own name as material, a doubted "rézlemez?", and Radnóti another Imre Varga as creator (Peter, 12 December) | the instructions gave inception only for a text saying "completed"; `gpt-5.4-mini` also misses facts at random from reading to reading; a date named without its year was dropped | the single-year rule with examples; years, Commons languages, own names, doubted values, duplicates and values the item has handled as in § 4.10; `gpt-5.5` measured as the reliable reader. Unit tests `facts::tests::a_year_named_without_a_date_is_taken_from_its_quote`, `several_names_are_several_facts`; `tests/facts.test.ts` |
| 102 | Kövecses-patak (Pásztó) and Šiatorský potok (Salgótarján) unsure: the waterway relation was second to its own ways at the same score (Peter, 14 December) | a waterway relation's main-stream ways were candidates beside it; the chain came first | the relation stands for its main stream (§ 2.8). Unit test `model::tests::a_waterway_relation_stands_for_its_main_stream`, `regressions.json`; Gortva-völgy no longer offered the stream way whose relation carries the stream's item | measured, Pásztó r1417422, Salgótarján |
| 103 | Q20439881 "Pásztói ciszterci apátság" not recognised as a duplicate of Q867639, which is on the abbey ruins (Peter, 14 December) | duplicates were found by label against `name` only; the ruins are named "Középkori kolostor romjai" | the same Commons category on both items makes them likely duplicates (§ 2.6). `regressions.json` (`twin`, passes once merged) | measured, Pásztó r1417422 |
| 104 | Keflavík could not be found in the Iceland extract (Peter, 17 December) | the area search listed only boundary and route relations; Keflavík is a `place=town` node inside Reykjanesbær | places mapped only as a node are searched too and analysed as the smallest administrative boundary around them (§ 2.0). Unit test `pbf::tests::places_without_a_boundary_are_offered`; `regressions.json` (Fallóskút, a village node, in Mátraszentimre) | measured, Iceland 2026-12-16 extract |
