// The rules the app follows, as shown under Rules in the toolbar. A short form of docs/BUSINESS-LOGIC.md:
// a rule changed there is changed here in the same commit.

/** A group of rules: its title, and each rule with what it does. */
export const RULES: [string, [string, string][]][] = [
  [
    "Which Wikidata items are looked for",
    [
      ["With coordinates", "Items whose coordinates lie in the area, widened by 1.5 km for coordinates copied from GeoNames."],
      ["Without coordinates", "Items located in the area or in something in it: bus lines, quarters, companies. Their candidates must lie inside the place that brings them in."],
      ["Search by name", "Optional: items with no location whose label equals a name in the area. Never suggested, as most are homonyms."],
      ["Already linked", "Items already on an OSM object are shown as linked, with any tags still missing."],
      ["Left out", "People, paintings, species, books, films, brands, chains, Wikimedia pages and names."],
      ["Dissolved or demolished", "Shown under Other, unless the place lives on as a suburb, ruin or archaeological site. Those are never suggested."],
    ],
  ],
  [
    "How a match is chosen",
    [
      ["Candidates", "OSM objects within 300 m of the item (1.5 km for peaks, lakes and parks), or, without coordinates, objects in the area sharing a rare name word, the ref or the address."],
      ["Score", "Name similarity (common words count less), type (the item's class against the object's tags) and distance. Wikidata pointing at the object scores 1."],
      ["Suggested", "A score of at least 0.7 that leads the second by 0.12. Everything else is unsure and left to you."],
      ["Likely duplicates", "When a same-named object nearby already has another item, Wikidata probably has the thing twice: the match is not suggested and the merge page is linked."],
      ["Objects already linked", "An object carrying another item is not offered."],
      ["Companies", "Linked as operator:wikidata: the company works in the building, it is not the building."],
      ["Lines", "A bus or tram line goes on its route master; without one, on its direction routes together."],
      ["Streets", "A street relation stands for its street; its ways get nothing."],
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
      ["Museums", "A museum named only after a person (“Varga Imre Gyűjtemény”) gets subject:wikidata; with a topic word (“Mentőmúzeum”) it gets name:etymology:wikidata."],
      ["Surnames", "A single surname is looked up among people with that family name, and is never sure."],
      ["Names borrowed from a street", "Bus stops, routes and schools named after their street get nothing."],
      ["Sure", "A score of at least 0.55 with one candidate or a lead of 0.15."],
      ["Vehicles on display", "Aircraft, locomotives, tanks and other vehicles get model:wikidata from model=* or a designation in the name (“MiG-21”, “MÁV 375”), among Wikidata's models of that kind."],
    ],
  ],
  [
    "Saving",
    [
      ["Links only", "Only links to Wikidata, Wikipedia and Commons are written, never Wikidata's values such as dates or heights."],
      ["Nothing overwritten", "Existing tags are kept, even when they look wrong; only missing tags are added."],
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
];
