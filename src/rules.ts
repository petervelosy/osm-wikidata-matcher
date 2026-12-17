// The rules the app follows, as shown under Rules in the toolbar. A short form of docs/BUSINESS-LOGIC.md:
// a rule changed there is changed here in the same commit.

/** A group of rules: its title, and each rule with what it does. */
export const RULES: [string, [string, string][]][] = [
  [
    "Which Wikidata items are looked for",
    [
      ["With coordinates", "Items whose coordinates lie in the area, widened by 1.5 km for coordinates copied from GeoNames."],
      ["Finding the area", "By name, alt_name, short_name, official_name or a name in another language: Józsefváros is the alt_name of VIII. kerület."],
      ["Places without a boundary", "A town, village, suburb, quarter or hamlet mapped only as a node is found too: the smallest administrative boundary around it is analysed (Keflavík: Reykjanesbær)."],
      ["Along a route", "A hiking, cycling, riding or ski route can be the area: everything within the chosen distance of its ways (1 km unless set), all its stages included."],
      ["Without coordinates", "Items located in the area or in something in it: bus lines, quarters, companies. Their candidates must lie inside the place that brings them in."],
      ["Point only on Wikipedia", "Items without coordinates whose article in the area's Wikipedia has them, placed at the article's point. Only places count: buildings, ruins, settlements, natural features, protected areas and embassies, not companies, ministries or events. An item with no class is never suggested."],
      ["Also match by name", "Optional: items with no location whose label equals a name in the area. Never suggested, as most are homonyms."],
      ["Already linked", "Items already on an OSM object are shown as linked, with any tags still missing."],
      ["Fresh", "Each analysis asks Wikidata, PetScan and Wikipedia anew, so items made or changed yesterday are there. Only when Wikidata cannot be reached are its earlier answers used, with a note."],
      ["OSM since the extract", "Each analysis also reads the area's OSM changesets since the extract was cut: objects mapped, renamed or retagged since then are matched as they are now."],
      ["Left out", "People, paintings, species, books, films, brands, chains, Wikimedia pages and names."],
      ["Ended lines", "A bus, tram or other line whose state of use (P5817) says cancelled, decommissioned or out of service is dissolved, like one with P576."],
      ["Dissolved or demolished", "Shown under Other, unless the place lives on as a suburb, ruin or archaeological site. Those are never suggested."],
    ],
  ],
  [
    "How a match is chosen",
    [
      ["Candidates", "OSM objects within 300 m of the item (1.5 km for peaks, lakes and parks), or, without coordinates, objects in the area sharing a rare name word, the ref or the address."],
      ["Score", "Name similarity (common words count less; a leading \"former\", egykori, ehemalige, is tried without), type (the item's class against the object's tags; a monument is also a historic=memorial; disused:, abandoned: and was: count; building=hotel counts a little less for a hotel) and distance. Wikidata pointing at the object scores 1."],
      ["Same subject", "A memorial whose item commemorates (P547) what the object's subject:wikidata names counts as a near name (0.85), when the type fits. Without coordinates it is found this way too, whatever its name."],
      ["Same namesake", "An item without coordinates named after (P138) someone whose label of two words or more is in the object's name counts as a near name (0.8), when the type fits."],
      ["Suggested", "A score of at least 0.7 that leads the second by 0.12. Everything else is unsure and left to you. A part inside the best object's outline with a shorter name (the flagpole of a memorial site) is no rival."],
      ["Entered by you", "Any item not yet on OSM, also one made here from a Commons category, can be linked to an object you enter by type and id, or by its openstreetmap.org link. It is read from OSM and shown with its name and distance first."],
      ["Likely duplicates", "When a same-named object nearby already has another item, or one naming the same Commons category, Wikidata probably has the thing twice: the match is not suggested and the merge page is linked."],
      ["Objects already linked", "An object carrying another item is not offered, except a plain building (no amenity, tourism, office…) whose item is what it houses, such as an office: it is offered, never suggested, for the building's own item, and saving moves the office to operator:wikidata."],
      ["Companies", "Linked as operator:wikidata: the company works in the building, it is not the building."],
      ["Lines", "A bus or tram line goes on its route master, even when only its direction routes carry the number; without a master, on its direction routes together."],
      ["Streets", "A street relation stands for its street; its ways get nothing."],
      ["Waterways", "A waterway relation stands for its main stream: the item goes on the relation, never on its ways. Side streams and ways named otherwise stay candidates of their own."],
      ["Stops", "A stop mapped once per direction gets the item on each direction of the same mode within 200 m. The other directions are ticked and can be left out."],
    ],
  ],
  [
    "Tags added to a matched object",
    [
      ["wikidata", "The item."],
      ["wikipedia", "The article in the area's language; without one, the English one is ticked and the others offered."],
      ["wikimedia_commons", "The item's Commons category, else its image."],
      ["name:etymology:wikidata", "Named after (P138)."],
      ["subject:wikidata", "Commemorates, depicts or main subject (P547, P180, P921)."],
      ["artist:wikidata, architect:wikidata", "Creator (P170) and architect (P84)."],
      ["buried:wikidata", "People buried there, for tombs and graves only."],
      ["operator:, owner:, network:wikidata", "Operator, owner and transport network, with their years. Ticked only when the current one is known."],
      ["Lists", "More than three values start unticked."],
    ],
  ],
  [
    "Tags from OSM names",
    [
      ["What is read", "architect, artist, subject, buried, operator, owner and name:etymology, and the names of streets and other objects."],
      ["Streets", "The street's name without its street word gives the namesake: “Petőfi Sándor utca”, “Rue Victor Hugo”, “Goethestraße”. Street words are known in most European languages, Russian, Turkish and Greek."],
      ["Other names", "Runs of two to four capitalised words that are the label or alias of a person or saint."],
      ["Which key", "Graves get buried:wikidata, memorials and artworks subject:wikidata, others name:etymology:wikidata."],
      ["Graves", "Someone buried in that cemetery (Wikidata place of burial within 1.5 km) wins; the living are dropped; a grave with subject:wikidata gets no buried:wikidata."],
      ["Museums", "A museum named only after a person (“Varga Imre Gyűjtemény”) gets subject:wikidata; with a topic word (“Mentőmúzeum”) it gets name:etymology:wikidata."],
      ["Surnames", "A single surname is looked up among people with that family name, and is never sure."],
      ["Names borrowed from a street", "Bus stops, routes and schools named after their street get nothing."],
      ["Sure", "A score of at least 0.55 with one candidate or a lead of 0.15."],
      ["Commons categories", "Commons categories that no Wikidata item knows are found under the area's category, placed by their photos, and offered as wikimedia_commons: a house by its address (út and utca alike, then unsure; also a plain building whose item is an office there), a street by its name, anything else by name nearby. A name ending in a number is a house. Categories with a year in brackets are events and skipped. Objects that have wikimedia_commons or wikidata are left alone (their category comes from the item). An object whose wikimedia_commons names the category is its object. When no name agrees, the one object of the category's class (from its parents, its grandparents, the same set of larger places further up (Cemeteries in Salgótarján, … in Nógrád County, … in Hungary), the class whose own Commons category is the set's head (Kingdom Halls), or its item's P31) at the photos is taken: an outline within 60 m, a point within 30 m; a building of no particular type when its outline holds the photos' object locations. Not for parts: a category under a building's own category stands on it. Sure only when the names agree."],
      ["Link Commons categories to Wikidata", "A category without a sitelink is offered to an item that names it as its Commons category (P373), or to an item here within 250 m of its photos with the same street address or a name 75 % alike (never a street for a house), or to the item already on the one object of its class at its photos (Pécs Bus Station), or to an item whose image is in the category, in any language and without coordinates (not when the category holds several items' images). Items with another Commons category are left out. Connecting adds the sitelink and P373 on Wikidata."],
      ["Create items", "The same categories, when their photos lie inside the area, are offered as Wikidata items to create: label from the title, the Commons sitelink and category, the photos' object locations as coordinates (sourced to Commons; camera locations, where a photo was taken from, are never used), the area as location and its country, the street address from the title, the class from the parent categories (P4224). Sets (\"Fountains in Szombathely\"), years, parts and views (\"Interior of …\", \"Pulpit of …\") and parts of objects that have an item are left out. The title goes into the English label; move it when it is the local name. Created on Wikidata by the app with your Wikidata account, in one edit; when Wikidata is busy it waits and tries again. The matched OSM object then gets wikidata and wikimedia_commons. Nothing from OSM goes into Wikidata."],
      ["Vehicles on display", "Aircraft, locomotives, tanks and other vehicles get model:wikidata from model=* or a designation in the name (“MiG-21”, “MÁV 375”), among Wikidata's models of that kind."],
    ],
  ],
  [
    "Identify mappable things from Wikipedia",
    [
      ["On request", "Task 3: the area's article, its parts (OSM's place objects with their article, then Wikidata's), lists and topic articles about it (its sights, economy, quarters: by title, by its links and by its Wikipedia category, without single objects, people, organisations, lines and events) are offered; those you tick are read by an OpenAI model, with your key, which names the things standing there that have a name of their own: buildings, monuments, parks, natural features. Not events, people, streets or the settlement's parts."],
      ["Checked", "A thing whose sentence is not in the article word for word, or does not name it, is left out, and so is a company (Rt., Kft., Tröszt…): its mines and buildings count, by their own names. Each thing has a sort: church, castle, museum, station, railway, watercourse, lake, spring, landform, cave, mine, monument, park, sports ground, structure, building, settlement or other."],
      ["Its item", "An item is the thing when its name is the same (by whole words; the kind's words and brackets may be left out), its classes are of the thing's sort (never a person, a species, an event or a year), and it is here: located in the area, linked from the sentence by the thing's whole name, or on an OSM object of the sort named like it. Then it is On Wikidata, or Already mapped when an OSM object here carries it; Not this item turns it down. Other items alike are under Check, with This is it; a Commons category in task 1 points there."],
      ["One thing once", "Finds with the same item, or of one sort with the same name (the Hungarian and English articles' castle), are one, its other names shown."],
      ["Created", "With your Wikidata account, in one edit: the labels you set, the class you pick (the sort's own first, then classes found by its kind), located in the area and its country, the address when the text gives it, and the facts you tick. Class, address and facts are referenced as imported from that Wikipedia (P143), with the revision (P4656) and the date (P813). No coordinates: OSM data never goes into Wikidata."],
      ["Linked on OSM", "OSM objects of its sort named like the thing and without an item (never roads, platforms or boundaries) are offered under Link OSM to Wikidata, for a new item and for a found one OSM lacks."],
    ],
  ],
  [
    "House and vehicle types",
    [
      ["Which types", "Task 4: building:design values on buildings here (the Wekerletelep house types) and model values of vehicles on display that models are not found for. A house type's item is found by its OSM tag (P1282 building:design=…) or by the item other objects of that design carry."],
      ["Created", "With your Wikidata account, in one edit: your labels and descriptions; a house type is an instance of type of building and a subclass of building (or a narrower class), with its OSM tag (P1282), located in the area and its country; a vehicle type is an instance of its kind of model (aircraft model, rolling stock class, combat vehicle model, car model, ship class). Architects and dates are added from sources on Wikidata: nothing from OSM goes into Wikidata."],
      ["Linked", "Every object of a type with an item gets building:design:wikidata or model:wikidata under Fill secondary wiki tags on OSM, in one row per type."],
    ],
  ],
  [
    "Extend Wikidata from text",
    [
      ["Which items", "Task 7: the area's items with an article in its language or English, or a Commons description; heritage first. People, works and events are left out; items made from Commons categories are in it."],
      ["On request", "Its article in the area's language and in English, its Commons category and its image's description are read by an OpenAI model, with your key, which proposes Wikidata statements. Infoboxes are not read: many show Wikidata's own values. The item first shows what it has now (its Wikidata values for these properties, its OSM object's tags) and the texts, with their size, so you can judge whether reading them is worth it."],
      ["What", "When (inception, opening, demolition, first record, events such as construction or restoration), who (architect, creator, commissioner, founder, builder, owner, operator, occupant, namesake, what it commemorates or is dedicated to, what it depicts), names (official, former with their years, nickname), what it is like (style, material, genre, floors, height, length, width, area, elevation, capacity) and where (religion, part of, physical feature, address). Not identifiers, heritage listings, coordinates or yearly numbers."],
      ["Checked", "Each fact comes with its sentence; one whose sentence is not in the text is left out. An item value is the article's own link in that sentence, else picked by you from a search. Values Wikidata has are not offered; a different one is shown beside it."],
      ["Only what you tick", "Nothing is ticked at first. Ticked facts are added in one edit with your Wikidata account, each referenced as imported from that Wikipedia or Commons (P143), with the revision read (P4656) and the date (P813)."],
    ],
  ],
  [
    "Saving",
    [
      ["Links only", "Only links to Wikidata, Wikipedia and Commons are written, never Wikidata's values such as dates or heights."],
      ["Nothing overwritten", "Existing tags are kept, even when they look wrong; only missing tags are added. The one exception: a building's wikidata naming the office it houses, which you chose to move to operator:wikidata (when that is empty)."],
      ["Review first", "Every change is shown with all tags before and after, and the XML as uploaded."],
      ["Conflicts", "If an object changed on OSM since the review, nothing is uploaded and the review reopens."],
      ["Edits since the extract", "Read from the extract's update feed and OSM's own diffs, so objects linked since show as linked."],
    ],
  ],
];

/** How a name leads to its person, the same in every language; the words come from names.json. */
export const NAME_METHOD: [string, string][] = [
  ["Streets", "The street word is taken off, before or after the name, or glued to it; what is left is looked up. A preposition after a leading street word is dropped, and a single word after one is a place or a thing (“Rue de la Gare”), not a person. A name in the genitive loses its s where the language puts it there (“Strindbergsgatan”)."],
  ["Museums", "The museum words and fillers are taken off both ends. What is left must be a name of one to five capitalised words, or the museum is about something else and gets name:etymology:wikidata."],
  ["Statues, memorials, churches", "Every run of two or three capitalised words is looked up, and a name followed by lowercase words as it stands (“András apostol”). No word lists are needed: only people and saints count."],
  ["Names mentioning a street", "A school, stop or shop named after a street (a road word, a glued one, or a Hungarian street adjective) gets nothing: its person is the street's namesake."],
  ["Lookup", "Each text is looked up as a label or alias in the area's language. A single word is a surname, looked up among people with that family name, and never sure."],
];

/** The word lists of a language, in the order shown, with their names. */
export const WORD_LISTS: [string, string][] = [
  ["street_after", "Street words after the name"],
  ["street_before", "Street words before the name"],
  ["street_particles", "Dropped after a leading street word"],
  ["glued", "Street words glued to the name"],
  ["genitive", "Street words taking the name in the genitive"],
  ["road_words", "Road words in other names"],
  ["glued_road_words", "Glued road words in other names"],
  ["street_adjectives", "Street adjectives in other names"],
  ["museum_words", "Museum words"],
  ["museum_fillers", "Museum fillers"],
  ["museum_particles", "Prepositions in museum names"],
  ["name_particles", "Lowercase words in a person's name"],
  ["class_after", "Rolling stock class words after the number"],
  ["class_before", "Rolling stock class words before the number"],
  ["former_words", "Former: also compared without"],
];
