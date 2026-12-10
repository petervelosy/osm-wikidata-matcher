// Mirrors the serde output of matcher-core.

export type Coord = [number, number];
export type OsmRef = string; // "n123", "w45", "r6"

export interface BBox {
  min_lon: number;
  min_lat: number;
  max_lon: number;
  max_lat: number;
}

export interface BoundaryInfo {
  id: number;
  name: string;
  admin_level: string | null;
  boundary: string | null;
  place: string | null;
  wikidata: string | null;
  name_en: string | null;
  other_names?: string[];
  /** The route's kind (hiking, bicycle …) when this is a route, not an area. */
  route: string | null;
}

export interface OpenedFile {
  path: string;
  boundaries: BoundaryInfo[];
  timestamp: string | null;
  status_timestamp: string | null;
  linked_items: number;
}

export type Geometry =
  | { type: "point"; coords: Coord }
  | { type: "line"; coords: Coord[] }
  | { type: "polygon"; coords: Coord[][] }
  | { type: "lines"; coords: Coord[][] };

export interface Feature {
  osm: OsmRef;
  tags: Record<string, string>;
  center: Coord;
  bbox: BBox;
  geom: Geometry;
}

export interface WdItem {
  qid: string;
  label: string | null;
  description: string | null;
  names: string[];
  coords: Coord[];
  classes: string[];
  sitelinks: Record<string, string>;
  commons_category: string | null;
  image: string | null;
  osm_ids: OsmRef[];
  heritage: boolean;
  demolished: boolean;
  /** The year of P576, when given. */
  dissolved_year: number | null;
  /** For items without coordinates: the item in the area Wikidata ties them to. */
  located_via: string | null;
  address: string | null;
  /** Found only because its label equals an OSM name here. */
  found_by_name: boolean;
  /** Wikidata has no coordinates; this article's point stands in for them. */
  article_point?: { wiki: string; title: string; coord: [number, number] } | null;
  /** Placed only by its article, and no class says it is a place. */
  place_unsure?: boolean;
}

export interface Candidate {
  primary: OsmRef;
  members: OsmRef[];
  /** Members the user may leave out: the other directions of a stop. */
  optional?: OsmRef[];
  score: number;
  distance_m: number | null;
  name_score: number;
  matched_name: string | null;
  type_score: number;
  reasons: string[];
  /** Entered by the mapper (type and id), not found by the matcher. */
  manual?: boolean;
  /** The item on the object now, naming what the building houses: saving moves it to operator:wikidata. */
  moves?: string;
}

export interface ProposedTag {
  key: string;
  value: string;
  alternatives: string[];
  default_on: boolean;
  /** For a list of Wikidata items: every item, ticked one by one. */
  items: string[];
  /** Item -> "2015–2018". */
  periods: Record<string, string>;
  /** Items whose role has ended. */
  ended: string[];
  /** The Wikipedia key that goes with it (operator:wikipedia). */
  wiki_key: string | null;
}

export type ItemStatus = "linked" | "suggested" | "ambiguous" | "no_candidate" | "excluded" | "demolished";

export interface MatchItem {
  item: WdItem;
  class_labels: string[];
  status: ItemStatus;
  excluded_because: string | null;
  linked: OsmRef[];
  candidates: Candidate[];
  proposed: ProposedTag[];
  /** For linked items: proposed keys a linked object in the area lacks. */
  missing: string[];
  /** For linked items: where added tags go (a street relation, not its ways). */
  targets: OsmRef[];
  /** Targets the user may leave out: a linked stop's other directions. */
  optional_targets?: OsmRef[];
  /** "company": linked through operator:wikidata, not wikidata. */
  kind: "thing" | "organisation" | "company";
  /** Same-named objects nearby carrying another item: likely a duplicate on Wikidata. */
  twins: { osm: OsmRef; qid: string }[];
}

export interface Area {
  relation_id: number;
  name: string;
  tags: Record<string, string>;
  outers: Coord[][];
  inners: Coord[][];
  bbox: BBox;
  /** A route: its lines, and the strip either side searched. */
  route: Coord[][];
  radius_m: number;
}

export interface Session {
  area: Area;
  primary_lang: string;
  items: MatchItem[];
  features: Record<OsmRef, Feature>;
  feature_count: number;
  extract_timestamp: string | null;
  entity_labels: Record<string, string>;
  /** Operator/owner/network item -> "hu:Title". */
  entity_wikipedia: Record<string, string>;
  tag_suggestions: TagSuggestion[];
  /** Commons categories that could be Wikidata items. */
  new_items: NewItem[];
}

/** A Commons category of a thing in the area with no Wikidata item. Only Commons data: OSM data may not go into Wikidata. */
export interface NewItem {
  /** Without "Category:". */
  category: string;
  label: string;
  /** The middle of its photos' coordinates, both kinds: to place it. */
  coord: Coord;
  /** The middle of its object locations: the only coordinate for Wikidata. */
  object_coord: Coord | null;
  object_points: number;
  /** Where its photos were taken from. */
  cameras: Coord[];
  photos: number;
  kind: "house" | "street" | "other";
  address: string | null;
  /** The OSM objects that get the item once it exists. */
  objects: OsmRef[];
  /** Why its object was taken when no name agreed: by type, or its wikimedia_commons. */
  typed?: string;
  /** [Q-id, label] for "instance of". */
  classes: [string, string][];
  /** Items that may be this already: the category is connected to one. */
  existing: Entity[];
}

export type TagSource = "existing" | "street" | "etymology_tag" | "name" | "surname" | "text_tag" | "commons";

export interface Entity {
  qid: string;
  label: string;
  description: string | null;
  sitelinks: number;
  born: string | null;
  died: string | null;
  human: boolean;
  score: number;
  reasons: string[];
}

/** A secondary tag found from an OSM name or text tag. */
export interface TagSuggestion {
  id: string;
  key: string;
  primary: OsmRef;
  members: OsmRef[];
  text: string;
  source: TagSource;
  from_tag: string;
  candidates: Entity[];
  confident: boolean;
  /** Already on OSM; the candidate is the value. */
  linked: boolean;
}

export type DecisionKind = "accepted" | "rejected" | "exported" | "created";

export interface Decision {
  kind: DecisionKind;
  members: OsmRef[];
  tags: Record<string, string>;
  at: number;
}

export interface StartInfo {
  last_pbf: string | null;
  last_relation: number | null;
  decisions: Record<string, Decision>;
  autorun: string | null;
  mobile: boolean;
  /** The decisions file could not be read and was moved here. */
  decisions_set_aside: string | null;
}

export interface Skipped {
  qid: string;
  osm: OsmRef;
  reason: string;
}

export interface ExportReport {
  path: string;
  modified: number;
  kept: Skipped[];
  skipped: Skipped[];
}

/** One element as it is on OSM now and as it will be. */
export interface Change {
  osm: OsmRef;
  /** Decisions adding tags here: Q-ids or tag suggestion ids. */
  sources: string[];
  version: number;
  before: Record<string, string>;
  after: Record<string, string>;
}

export interface Review {
  changes: Change[];
  kept: Skipped[];
  skipped: Skipped[];
  servers: { key: string; label: string; test: boolean }[];
  server: string;
}

export interface UploadXml {
  changeset: string;
  osmchange: string;
}

export interface UploadResult {
  changeset: number;
  url: string;
  elements: number;
  test: boolean;
}

export interface Progress {
  stage: string;
  fraction: number | null;
}

export interface StatusReport {
  diffs_applied: number;
  recent_diffs: number;
  data_timestamp: string | null;
  api_checked: number;
  changed_elements: number;
}
