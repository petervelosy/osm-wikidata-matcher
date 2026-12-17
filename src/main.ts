import { linksToAdd, shownDecision, stillMissing } from "./decided.ts";
import { addedSummary, defaultPick, factConflict, factPresent, factsRowState, factsToAdd, findItem, findRowState } from "./facts.ts";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import maplibregl, { GeoJSONSource, LngLatBounds } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import type * as GeoJSON from "geojson";
import "./styles.css";
import iconUrl from "../macos/icon.svg";
import { NAME_METHOD, RULES, WORD_LISTS } from "./rules";
import names from "../core/src/names.json";
import type {
  ArticleRef,
  BoundaryInfo,
  Coord,
  Find,
  Finds,
  FoundFacts,
  SourceText,
  ItemNow,
  Candidate,
  Decision,
  Change,
  ExportReport,
  Feature,
  MatchItem,
  NewItem,
  OsmRef,
  ProposedTag,
  TagSuggestion,
  TypeItem,
  OpenedFile,
  PlaceInfo,
  Progress,
  Session,
  StartInfo,
  Review,
  Skipped,
  StatusReport,
  UploadResult,
  UploadXml,
} from "./types";

// ---------------------------------------------------------------------------
// State

type ViewState = "suggested" | "ambiguous" | "no_candidate" | "linked" | "enrich" | "accepted" | "rejected" | "other";

/** A list row: a Wikidata item, a link found in an OSM name, a Commons
 * category with no item, the OSM link of an item made from one, or an item
 * whose texts can extend it. */
type Row =
  | { kind: "item"; it: MatchItem }
  | { kind: "tag"; t: TagSuggestion }
  | { kind: "new"; n: NewItem }
  | { kind: "newlink"; n: NewItem; q: string }
  | { kind: "facts"; t: FactTarget }
  | { kind: "find"; f: Find }
  | { kind: "findlink"; f: Find; q: string }
  | { kind: "type"; ti: TypeItem };

/** The seven tasks, in the order they are done. */
type Section = "create" | "commons" | "finds" | "types" | "link" | "add" | "facts";

const TASKS: { key: Section; name: string }[] = [
  { key: "create", name: "Create Wikidata items from Commons" },
  { key: "commons", name: "Link Commons categories to Wikidata" },
  { key: "finds", name: "Identify mappable things from Wikipedia" },
  { key: "types", name: "Create items for house and vehicle types" },
  { key: "link", name: "Link OSM to Wikidata" },
  { key: "add", name: "Fill secondary wiki tags on OSM" },
  { key: "facts", name: "Extend Wikidata from text" },
];

/** What a row is, in the words the lists use. */
type RowState =
  | "likely"
  | "check"
  | "not_on_osm"
  | "not_mappable"
  | "has_object"
  | "no_object"
  | "waiting"
  | "mine"
  | "created"
  | "not_this"
  | "on_osm"
  | "article"
  | "commons_only"
  | "extended"
  | "new_thing"
  | "exists"
  | "design"
  | "vehicle";

function rowState(r: Row): { section: Section; state: RowState } {
  if (r.kind === "type") {
    const d = state.decisions[typeKey(r.ti)];
    if (d?.kind === "created") return { section: "types", state: "created" };
    if (d?.kind === "rejected") return { section: "types", state: "not_this" };
    return {
      section: "types",
      state: r.ti.key === "building:design" ? "design" : "vehicle",
    };
  }
  if (r.kind === "find")
    return {
      section: "finds",
      state: findRowState(state.decisions[findKey(r.f)], r.f),
    };
  if (r.kind === "findlink") {
    const d = state.decisions[r.q];
    if (d?.kind === "rejected") return { section: "link", state: "not_this" };
    if (d) return { section: "link", state: "mine" };
    return {
      section: "link",
      state: linkable(r.f).length ? "likely" : "not_on_osm",
    };
  }
  if (r.kind === "facts") {
    return {
      section: "facts",
      state: factsRowState(state.decisions[factKey(r.t)]?.kind, factLangs(r.t).length > 0),
    };
  }
  if (r.kind === "item") {
    const v = viewState(r.it);
    switch (v) {
      case "suggested":
        return { section: "link", state: "likely" };
      case "ambiguous":
        return { section: "link", state: "check" };
      case "no_candidate":
        return { section: "link", state: "not_on_osm" };
      case "other":
        return { section: "link", state: "not_mappable" };
      case "enrich":
        return { section: "add", state: "likely" };
      case "accepted":
        return { section: "link", state: "mine" };
      case "rejected":
        return { section: "link", state: "not_this" };
      default:
        return { section: "link", state: "on_osm" };
    }
  }
  if (r.kind === "newlink") {
    const d = state.decisions[r.q];
    if (d?.kind === "rejected") return { section: "link", state: "not_this" };
    if (d) return { section: "link", state: "mine" };
    if (carriedItems().has(r.q)) return { section: "link", state: "on_osm" };
    return {
      section: "link",
      state: r.n.objects.length ? "likely" : "not_on_osm",
    };
  }
  if (r.kind === "new") {
    const n = r.n;
    const d = state.decisions[newKey(n)];
    const section: Section = hasExisting(n) ? "commons" : "create";
    if (d?.kind === "rejected") return { section: "create", state: "not_this" };
    if (d?.kind === "created") return { section, state: "created" };
    if (handedOff.has(n.category)) return { section, state: "waiting" };
    if (section === "commons")
      return {
        section,
        state: n.existing[0].score >= 0.9 ? "likely" : "check",
      };
    return { section, state: n.objects.length ? "has_object" : "no_object" };
  }
  const t = r.t;
  const d = state.decisions[t.id];
  if (t.linked) return { section: "add", state: "on_osm" };
  if (d)
    return {
      section: "add",
      state: d.kind === "rejected" ? "not_this" : "mine",
    };
  return { section: "add", state: t.confident ? "likely" : "check" };
}

type Filter = { state: RowState; label: string; title: string };

/** Each task's lists: what is left to do, and what is done. */
const FILTERS: Record<Section, { todo: Filter[]; done: Filter[] }> = {
  create: {
    todo: [
      {
        state: "has_object",
        label: "On OSM",
        title: "An OSM object matches: it gets the new item afterwards",
      },
      {
        state: "no_object",
        label: "Not on OSM",
        title: "No OSM object matches: map it after creating the item",
      },
      {
        state: "waiting",
        label: "Opened",
        title: "Opened in QuickStatements; check Wikidata once it has run",
      },
    ],
    done: [
      {
        state: "created",
        label: "Created",
        title: "Items you created; their OSM links are under Link OSM to Wikidata",
      },
      {
        state: "not_this",
        label: "Not an item",
        title: "Categories you turned down",
      },
    ],
  },
  commons: {
    todo: [
      {
        state: "likely",
        label: "Likely",
        title: "The item names this category already, or has the same name and place",
      },
      {
        state: "check",
        label: "Check",
        title: "An item with a like name nearby",
      },
      {
        state: "waiting",
        label: "Opened",
        title: "Opened in QuickStatements; check Wikidata once it has run",
      },
    ],
    done: [
      {
        state: "created",
        label: "Connected",
        title: "Categories you connected to their item",
      },
    ],
  },
  link: {
    todo: [
      {
        state: "likely",
        label: "Likely match",
        title: "One OSM object clearly fits",
      },
      {
        state: "check",
        label: "Check",
        title: "Several objects could fit, or the best one is not certain",
      },
      {
        state: "not_on_osm",
        label: "Not on OSM",
        title: "No OSM object nearby looks like the item",
      },
      {
        state: "not_mappable",
        label: "Not mappable",
        title: "People, events, works, things that are gone",
      },
    ],
    done: [
      {
        state: "mine",
        label: "Linked by you",
        title: "Waiting to be saved, or saved",
      },
      {
        state: "not_this",
        label: "Not a match",
        title: "You said these do not belong together",
      },
      {
        state: "on_osm",
        label: "Already on OSM",
        title: "OSM already has the link",
      },
    ],
  },
  add: {
    todo: [
      {
        state: "likely",
        label: "Likely",
        title: "One Wikidata item clearly fits",
      },
      {
        state: "check",
        label: "Check",
        title: "Several items could be meant, or only a surname",
      },
    ],
    done: [
      {
        state: "mine",
        label: "Added by you",
        title: "Waiting to be saved, or saved",
      },
      {
        state: "not_this",
        label: "Not a match",
        title: "You said these do not belong together",
      },
      {
        state: "on_osm",
        label: "Already on OSM",
        title: "OSM already has the link",
      },
    ],
  },
  finds: {
    todo: [
      {
        state: "check",
        label: "Check",
        title: "A Wikidata item or a Commons category may be it already",
      },
      {
        state: "new_thing",
        label: "New",
        title: "No Wikidata item found for it",
      },
    ],
    done: [
      {
        state: "created",
        label: "Created",
        title: "Items you created; their OSM links are under Link OSM to Wikidata",
      },
      {
        state: "exists",
        label: "On Wikidata",
        title: "Its item exists: same name, same sort of thing, here. Objects named like it are offered under Link OSM to Wikidata",
      },
      {
        state: "on_osm",
        label: "Already mapped",
        title: "An OSM object here carries its item",
      },
      {
        state: "not_this",
        label: "Not an item",
        title: "Things you turned down",
      },
    ],
  },
  types: {
    todo: [
      {
        state: "design",
        label: "House types",
        title: "building:design values here with no Wikidata item",
      },
      {
        state: "vehicle",
        label: "Vehicle types",
        title: "Models of vehicles on display that Wikidata has no item for",
      },
    ],
    done: [
      {
        state: "created",
        label: "Created",
        title: "Type items you created; their links are under Fill secondary wiki tags on OSM",
      },
      {
        state: "not_this",
        label: "Not an item",
        title: "Values you turned down",
      },
    ],
  },
  facts: {
    todo: [
      {
        state: "article",
        label: "Wikipedia",
        title: "Items with an article in the area's language or English",
      },
      {
        state: "commons_only",
        label: "Commons only",
        title: "Items with only a Commons description to read",
      },
    ],
    done: [
      {
        state: "extended",
        label: "Extended by you",
        title: "Statements you added to Wikidata from the texts",
      },
      {
        state: "not_this",
        label: "Nothing to add",
        title: "Read, and nothing was right or new",
      },
    ],
  },
};

const ROW_DOT: Record<RowState, string> = {
  likely: "suggested",
  check: "ambiguous",
  not_on_osm: "no_candidate",
  not_mappable: "other",
  has_object: "suggested",
  no_object: "no_candidate",
  waiting: "ambiguous",
  mine: "accepted",
  created: "accepted",
  not_this: "rejected",
  on_osm: "linked",
  article: "suggested",
  commons_only: "ambiguous",
  extended: "accepted",
  new_thing: "suggested",
  exists: "linked",
  design: "suggested",
  vehicle: "suggested",
};

/** iPhone and iPad (from start_info). */
let mobile = false;

const state = {
  file: null as OpenedFile | null,
  boundary: null as BoundaryInfo | null,
  session: null as Session | null,
  decisions: {} as Record<string, Decision>,
  section: "create" as Section,
  filter: {
    create: "has_object",
    commons: "likely",
    link: "likely",
    add: "likely",
    facts: "article",
    finds: "check",
    types: "design",
  } as Record<Section, RowState>,
  rows: [] as Row[],
  search: "",
  classFilter: "",
  locFilter: "",
  visible: [] as MatchItem[],
  selected: null as MatchItem | null,
  candidateIdx: 0,
  mode: "items" as "items" | "tags" | "new" | "newlink" | "facts" | "find" | "findlink" | "type",
  typeSelected: null as TypeItem | null,
  /** Things found in the area's articles (task 3), kept per area. */
  finds: null as Finds | null,
  findSelected: null as Find | null,
  findLinkQ: null as string | null,
  factSelected: null as FactTarget | null,
  newSelected: null as NewItem | null,
  newLinkQ: null as string | null,
  // The chosen existing item of a Commons category.
  existIdx: 0,
  tagTab: "review",
  tagKey: "",
  tagSource: "",
  tagVisible: [] as TagSuggestion[],
  tagSelected: null as TagSuggestion | null,
  entityIdx: 0,
  // The selected row's sibling rows (same object and key): chosen candidate, or null when unticked.
  alsoPick: {} as Record<string, number | null>,
  // Per item: which proposed tags are switched on and their chosen value.
  tagChoice: {} as Record<string, Record<string, TagChoice>>,
  // Per item: the optional objects (a stop's other directions) left out.
  leftOut: {} as Record<string, string[]>,
};

/// The objects a decision goes to, without the optional ones left out.
function keptMembers(qid: string, members: OsmRef[]): OsmRef[] {
  const out = state.leftOut[qid] ?? [];
  return members.filter((m) => !out.includes(m));
}

function metres(a: [number, number], b: [number, number]) {
  const r = Math.PI / 180;
  const x = (b[0] - a[0]) * r * Math.cos(((a[1] + b[1]) / 2) * r);
  return Math.hypot(x, (b[1] - a[1]) * r) * 6371000;
}

/// Ticks for a stop's other directions, which get the item as well.
function optionalBox(qid: string, primary: OsmRef | undefined, optional: OsmRef[]) {
  if (!optional.length) return "";
  const s = state.session!;
  const from = primary ? s.features[primary] : undefined;
  const out = state.leftOut[qid] ?? [];
  const rows = optional
    .map((r) => {
      const f = s.features[r];
      const d = f && from ? ` · ${Math.round(metres(from.center, f.center))} m` : "";
      return `<label class="tagrow"><input type="checkbox" data-optional="${esc(r)}" ${out.includes(r) ? "" : "checked"}>
        <span>${esc(featureName(f) || r)} <span class="muted">${f ? esc(typeSummary(f)) : ""}${d}</span> ${link(osmUrl(r), r)}</span></label>`;
    })
    .join("");
  return `<div class="optional"><div class="sub">Also the stop's other direction${optional.length > 1 ? "s" : ""}:</div>${rows}</div>`;
}

/// A proposed tag's state; `picked` holds the ticked items of a multi-item tag.
interface TagChoice {
  on: boolean;
  value: string;
  picked: string[];
}

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

/** The tags the item's objects still lack, counting what was saved in this session. */
function missingOf(it: MatchItem): string[] {
  return stillMissing(it.missing, state.decisions[it.item.qid]);
}

function viewState(it: MatchItem): ViewState {
  // Exported and since seen linked on OSM: show it as linked.
  const d = shownDecision(state.decisions[it.item.qid], it.status);
  if (d) return d.kind === "rejected" ? "rejected" : "accepted";
  if (it.status === "excluded" || it.status === "demolished") return "other";
  // Linked already, but the linked object lacks tags we could add.
  if (it.status === "linked" && missingOf(it).length) return "enrich";
  return it.status;
}

function itemLabel(it: MatchItem) {
  return it.item.label ?? it.item.qid;
}

function featureName(f: Feature | undefined) {
  if (!f) return "";
  return f.tags.name ?? f.tags["addr:street"] ?? f.tags.ref ?? "";
}

/// The tags that say what an object is, for a one-line summary.
const TYPE_KEYS = [
  "amenity", "building", "historic", "tourism", "leisure", "man_made", "natural", "shop", "office",
  "place", "highway", "railway", "waterway", "landuse", "boundary", "heritage", "memorial", "artwork_type",
  "religion", "denomination", "sport", "water", "craft", "healthcare", "public_transport", "type",
];

function typeSummary(f: Feature) {
  return TYPE_KEYS.filter((k) => f.tags[k]).map((k) => `${k}=${f.tags[k]}`).slice(0, 4).join(" · ");
}

function esc(s: string) {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

function normalize(s: string) {
  return s.normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase();
}

function osmUrl(ref: string) {
  const t = { n: "node", w: "way", r: "relation" }[ref[0]];
  return `https://www.openstreetmap.org/${t}/${ref.slice(1)}`;
}

function toast(msg: string, error = false) {
  const t = $("toast");
  t.textContent = msg;
  t.className = error ? "toast error" : "toast";
  t.hidden = false;
  clearTimeout((toast as any).timer);
  (toast as any).timer = setTimeout(() => (t.hidden = true), error ? 8000 : 3000);
}

// ---------------------------------------------------------------------------
// Progress

listen<Progress>("progress", (e) => {
  $("progress-stage").textContent = e.payload.stage;
  const bar = $("progress-bar");
  if (e.payload.fraction == null) {
    bar.classList.add("indeterminate");
  } else {
    bar.classList.remove("indeterminate");
    bar.style.width = `${Math.round(e.payload.fraction * 100)}%`;
  }
});

async function busy<T>(label: string, f: () => Promise<T>): Promise<T | undefined> {
  $("progress-stage").textContent = label;
  $("progress-bar").style.width = "0%";
  $("progress").hidden = false;
  try {
    return await f();
  } catch (e) {
    toast(String(e), true);
    return undefined;
  } finally {
    $("progress").hidden = true;
  }
}

// ---------------------------------------------------------------------------
// Map

const map = new maplibregl.Map({
  container: "map",
  style: "https://tiles.openfreemap.org/styles/positron",
  center: [16.6, 47.68],
  zoom: 4,
  attributionControl: { compact: true },
});
map.addControl(new maplibregl.NavigationControl({ showCompass: false }), "top-right");
map.addControl(new maplibregl.ScaleControl({ unit: "metric" }), "bottom-right");

const STATE_COLORS: Record<ViewState, string> = {
  suggested: "#1f9d55",
  ambiguous: "#e0a100",
  no_candidate: "#9aa0a6",
  linked: "#3b82f6",
  enrich: "#7c3aed",
  accepted: "#0f766e",
  rejected: "#c2410c",
  other: "#c4c4c4",
};

const empty = {
  type: "FeatureCollection",
  features: [],
} as GeoJSON.FeatureCollection;
let mapReady = false;

map.on("load", () => {
  map.addSource("area", { type: "geojson", data: empty });
  map.addSource("items", { type: "geojson", data: empty });
  map.addSource("cands", { type: "geojson", data: empty });
  map.addSource("sel", { type: "geojson", data: empty });
  // A Commons category's photos: where they were taken from, and where the
  // object is.
  map.addSource("photos", { type: "geojson", data: empty });

  map.addSource("route", { type: "geojson", data: empty });
  map.addLayer({
    id: "area-fill",
    type: "fill",
    source: "area",
    paint: { "fill-color": "#3b82f6", "fill-opacity": 0.03 },
  });
  // A route's strip: a line as wide as the strip at every zoom (set in refreshMap).
  map.addLayer({
    id: "route-strip", type: "line", source: "route",
    layout: { "line-cap": "round", "line-join": "round" },
    paint: { "line-color": "#3b82f6", "line-opacity": 0.08 },
  });
  map.addLayer({
    id: "route-line",
    type: "line",
    source: "route",
    paint: {
      "line-color": "#6366f1",
      "line-width": 2,
      "line-dasharray": [3, 2],
    },
  });
  map.addLayer({
    id: "area-line",
    type: "line",
    source: "area",
    paint: {
      "line-color": "#6366f1",
      "line-width": 2,
      "line-dasharray": [3, 2],
    },
  });

  const candColor: maplibregl.ExpressionSpecification = [
    "case", ["get", "chosen"], "#d946ef", ["get", "linked"], "#3b82f6", "#f97316",
  ];
  map.addLayer({
    id: "cand-fill",
    type: "fill",
    source: "cands",
    filter: ["==", ["geometry-type"], "Polygon"],
    paint: {
      "fill-color": candColor,
      "fill-opacity": ["case", ["get", "chosen"], 0.35, 0.15],
    },
  });
  map.addLayer({
    id: "cand-line",
    type: "line",
    source: "cands",
    filter: ["!=", ["geometry-type"], "Point"],
    paint: {
      "line-color": candColor,
      "line-width": ["case", ["get", "chosen"], 4, 2],
    },
  });
  map.addLayer({
    id: "cand-point", type: "circle", source: "cands", filter: ["==", ["geometry-type"], "Point"],
    paint: {
      "circle-radius": ["case", ["get", "chosen"], 9, 7],
      "circle-color": candColor, "circle-stroke-color": "#fff", "circle-stroke-width": 2,
    },
  });
  map.addLayer({
    id: "cand-label", type: "symbol", source: "cands", filter: ["has", "n"],
    layout: {
      "text-field": ["to-string", ["get", "n"]], "text-size": 13, "text-font": ["Noto Sans Bold"],
      "text-offset": [0, -1.3], "text-allow-overlap": true, "symbol-placement": "point",
    },
    paint: {
      "text-color": "#7c2d12",
      "text-halo-color": "#fff",
      "text-halo-width": 2,
    },
  });

  map.addLayer({
    id: "items", type: "circle", source: "items",
    paint: {
      "circle-radius": ["interpolate", ["linear"], ["zoom"], 10, 3, 16, 6],
      "circle-color": ["get", "color"], "circle-stroke-color": "#fff", "circle-stroke-width": 1,
    },
  });
  map.addLayer({
    id: "photo-camera", type: "circle", source: "photos", filter: ["get", "camera"],
    paint: {
      "circle-radius": 5, "circle-color": "rgba(0,0,0,0)",
      "circle-stroke-color": "#ea580c", "circle-stroke-width": 2,
    },
  });
  map.addLayer({
    id: "photo-object", type: "circle", source: "photos", filter: ["!", ["get", "camera"]],
    paint: {
      "circle-radius": 6, "circle-color": "#111827",
      "circle-stroke-color": "#fff", "circle-stroke-width": 2,
    },
  });
  map.addLayer({
    id: "sel", type: "circle", source: "sel",
    paint: {
      "circle-radius": 10, "circle-color": "rgba(0,0,0,0)",
      "circle-stroke-color": "#111827", "circle-stroke-width": 3,
    },
  });

  map.on("click", "items", (e) => {
    const qid = e.features?.[0]?.properties?.qid as string | undefined;
    const it = state.session?.items.find((i) => i.item.qid === qid);
    const r = state.rows.find((x) => (x.kind === "new" || x.kind === "newlink") && rowKey(x) === qid);
    if (it) select(it, true);
    else if (r) selectRow(r, true);
  });
  map.on("click", (e) => {
    // Clicking a candidate shape picks it.
    const hits = map.queryRenderedFeatures(e.point, {
      layers: ["cand-point", "cand-line", "cand-fill"],
    });
    const idx = hits.find((h) => h.properties?.idx != null)?.properties?.idx;
    if (idx != null) pickCandidate(Number(idx));
  });
  for (const l of ["items", "cand-point", "cand-line", "cand-fill"]) {
    map.on("mouseenter", l, () => (map.getCanvas().style.cursor = "pointer"));
    map.on("mouseleave", l, () => (map.getCanvas().style.cursor = ""));
  }
  mapReady = true;
  refreshMap();
});

function geomToGeoJSON(f: Feature): GeoJSON.Geometry {
  const g = f.geom;
  switch (g.type) {
    case "point":
      return { type: "Point", coordinates: g.coords };
    case "line":
      return { type: "LineString", coordinates: g.coords };
    case "polygon":
      return { type: "MultiPolygon", coordinates: g.coords.map((r) => [r]) };
    case "lines":
      return { type: "MultiLineString", coordinates: g.coords };
  }
}

function src(id: string) {
  return map.getSource(id) as GeoJSONSource | undefined;
}

function refreshMap() {
  if (!mapReady) return;
  const s = state.session;
  if (!s) return;
  src("area")?.setData({
    type: "Feature",
    properties: {},
    geometry: {
      type: "Polygon",
      coordinates: [...s.area.outers, ...s.area.inners],
    },
  });
  const route = s.area.route ?? [];
  src("route")?.setData({
    type: "Feature",
    properties: {},
    geometry: { type: "MultiLineString", coordinates: route },
  });
  if (route.length) {
    // Metres to pixels: 512-pixel tiles, 40 075 km round the equator at zoom 0.
    const lat = (s.area.bbox.min_lat + s.area.bbox.max_lat) / 2;
    const z0 = (2 * s.area.radius_m * 512) / (40_075_016.7 * Math.cos((lat * Math.PI) / 180));
    map.setPaintProperty("route-strip", "line-width", ["interpolate", ["exponential", 2], ["zoom"], 0, z0, 22, z0 * 2 ** 22]);
  }
  src("items")?.setData({
    type: "FeatureCollection",
    features: [
      ...state.rows.flatMap((r) =>
        (r.kind === "find" || r.kind === "findlink") && r.f.objects.length
          ? [
              {
                type: "Feature" as const,
                properties: {
                  qid: rowKey(r),
                  color: STATE_COLORS[ROW_DOT[rowState(r).state] as ViewState],
                },
                geometry: {
                  type: "Point" as const,
                  coordinates: r.f.objects[0].center,
                },
              },
            ]
          : [],
      ),
      ...state.rows.flatMap((r) =>
        r.kind === "facts"
          ? r.t.coords.map((c) => ({
              type: "Feature" as const,
              properties: {
                qid: rowKey(r),
                color: STATE_COLORS[ROW_DOT[rowState(r).state] as ViewState],
              },
              geometry: { type: "Point" as const, coordinates: c },
            }))
          : [],
      ),
      ...(state.mode === "tags" ? [] : state.visible).flatMap((it) =>
        it.item.coords.map((c) => ({
          type: "Feature" as const,
          properties: { qid: it.item.qid, color: STATE_COLORS[viewState(it)] },
          geometry: { type: "Point" as const, coordinates: c },
        })),
      ),
      ...state.rows.flatMap((r) =>
        r.kind === "new" || r.kind === "newlink"
          ? [
              {
                type: "Feature" as const,
                properties: {
                  qid: rowKey(r),
                  color: STATE_COLORS[ROW_DOT[rowState(r).state] as ViewState],
                },
                geometry: { type: "Point" as const, coordinates: r.n.coord },
              },
            ]
          : [],
      ),
    ],
  });
  refreshSelection();
}

function chosenMembers(it: MatchItem): Set<string> {
  const d = state.decisions[it.item.qid];
  if (d && d.kind !== "rejected") return new Set(d.members);
  const c = it.candidates[state.candidateIdx];
  return new Set(c ? keptMembers(it.item.qid, c.members) : []);
}

function refreshSelection() {
  if (!mapReady || !state.session) return;
  if (state.mode !== "new" && state.mode !== "newlink") src("photos")?.setData(empty);
  if (state.mode === "tags") return refreshTagSelection();
  if (state.mode === "new" || state.mode === "newlink") return refreshNewSelection();
  if (state.mode === "facts") return refreshFactSelection();
  if (state.mode === "find" || state.mode === "findlink") return refreshFindSelection();
  if (state.mode === "type") return refreshTypeSelection();
  const it = state.selected;
  if (!it) {
    src("cands")?.setData(empty);
    src("sel")?.setData(empty);
    return;
  }
  const feats: GeoJSON.Feature[] = [];
  const chosen = chosenMembers(it);
  it.candidates.forEach((c, idx) => {
    for (const m of c.members) {
      const f = state.session!.features[m];
      if (!f) continue;
      feats.push({
        type: "Feature",
        properties: { idx, chosen: chosen.has(m), linked: false },
        geometry: geomToGeoJSON(f),
      });
    }
    const pf = state.session!.features[c.primary];
    if (pf) {
      feats.push({
        type: "Feature",
        properties: {
          idx,
          n: idx + 1,
          chosen: chosen.has(c.primary),
          linked: false,
        },
        geometry: { type: "Point", coordinates: pf.center },
      });
    }
  });
  for (const r of it.linked) {
    const f = state.session.features[r];
    if (f)
      feats.push({
        type: "Feature",
        properties: { linked: true, chosen: false },
        geometry: geomToGeoJSON(f),
      });
  }
  src("cands")?.setData({ type: "FeatureCollection", features: feats });
  src("sel")?.setData({
    type: "FeatureCollection",
    features: it.item.coords.map((c) => ({
      type: "Feature",
      properties: {},
      geometry: { type: "Point", coordinates: c },
    })),
  });
}

function fitItem(it: MatchItem) {
  const b = new LngLatBounds();
  it.item.coords.forEach((c) => b.extend(c));
  const refs = [...it.candidates.slice(0, 4).flatMap((c) => [c.primary]), ...it.linked];
  for (const r of refs) {
    const f = state.session?.features[r];
    if (!f) continue;
    // Do not zoom out to a whole river for one item.
    const big = f.bbox.max_lon - f.bbox.min_lon > 0.05 || f.bbox.max_lat - f.bbox.min_lat > 0.05;
    if (big) b.extend(f.center);
    else {
      b.extend([f.bbox.min_lon, f.bbox.min_lat]);
      b.extend([f.bbox.max_lon, f.bbox.max_lat]);
    }
  }
  // Items without coordinates and without candidates leave nothing to show.
  if (b.isEmpty()) return;
  map.fitBounds(b, { padding: 80, maxZoom: 18, duration: 400 });
}

// ---------------------------------------------------------------------------
// Toolbar: file and area

async function openFile(path: string) {
  const f = await busy("Indexing the extract", () => invoke<OpenedFile>("open_pbf", { path }));
  if (!f) return false;
  state.file = f;
  const name = path.split(/[\\/]/).pop();
  $("file-info").innerHTML =
    `<b>${esc(name ?? path)}</b><span>${f.timestamp ? `data from ${esc(f.timestamp)}` : ""}${
      f.status_timestamp ? `, OSM edits to ${esc(f.status_timestamp.replace("T", " ").replace(/:\d\dZ$/, " UTC"))}` : ""
    } · ` +
    `${f.boundaries.length} boundaries · ${f.linked_items.toLocaleString()} items already linked</span>`;
  $("file-info").title = path;
  ($("area-input") as HTMLInputElement).disabled = false;
  ($("status-btn") as HTMLButtonElement).disabled = false;
  return true;
}

$("open-btn").addEventListener("click", async () => {
  const path = await openDialog({
    multiple: false, directory: false,
    // iOS knows no .pbf type, so a filter would grey every extract out there.
    filters: mobile ? [] : [{ name: "OSM PBF", extensions: ["pbf"] }],
    // iOS: open the file where it is instead of copying hundreds of MB.
    fileAccessMode: "scoped",
  });
  if (typeof path === "string" && (await openFile(path))) {
    // The area chosen before, if this extract has it; else none.
    const b = state.file?.boundaries.find((x) => x.id === (state.boundary?.id ?? lastRelation));
    if (b) chooseBoundary(b);
    else if (state.boundary) {
      state.boundary = null;
      areaInput.value = "";
      ($("analyze-btn") as HTMLButtonElement).disabled = true;
    }
    await updateStatus();
  }
});

const areaInput = $("area-input") as HTMLInputElement;
const areaResults = $("area-results");

const radiusInput = $("radius-input") as HTMLInputElement;
try {
  radiusInput.value = localStorage.getItem("radius_m") ?? radiusInput.value;
} catch {}
radiusInput.addEventListener("change", () => {
  try {
    localStorage.setItem("radius_m", radiusInput.value);
  } catch {}
});

/** The area of the last search, picked again when its extract is opened. */
let lastRelation: number | null = null;

function chooseBoundary(b: BoundaryInfo, note = "") {
  const noteEl = $("area-note");
  noteEl.textContent = note;
  noteEl.hidden = !note;
  state.boundary = b;
  lastRelation = b.id;
  areaInput.value = b.name;
  $("radius-row").hidden = !b.route;
  if (!state.session) $("area-name").textContent = b.name;
  areaResults.hidden = true;
  ($("analyze-btn") as HTMLButtonElement).disabled = false;
}

areaInput.addEventListener("input", () => {
  $("area-note").hidden = true;
  const q = normalize(areaInput.value.trim());
  const all = state.file?.boundaries ?? [];
  if (!q) {
    areaResults.hidden = true;
    return;
  }
  // The name, or another one it goes by: "Józsefváros" is the alt_name of "VIII. kerület".
  const also = (b: { name: string; other_names?: string[] }) =>
    normalize(b.name).includes(q) ? null : (b.other_names ?? []).find((n) => normalize(n).includes(q));
  const hits = all
    .filter((b) => normalize(b.name).includes(q) || also(b))
    .sort((a, b) => {
      const sa = normalize(a.name).startsWith(q) || normalize(also(a) ?? "").startsWith(q) ? 0 : 1;
      const sb = normalize(b.name).startsWith(q) || normalize(also(b) ?? "").startsWith(q) ? 0 : 1;
      return sa - sb || a.name.length - b.name.length;
    })
    .slice(0, 40);
  // Places mapped only as a node (Keflavík), after the boundaries: the
  // smallest administrative boundary around one is analysed.
  const starts = (p: PlaceInfo) => (normalize(p.name).startsWith(q) || normalize(also(p) ?? "").startsWith(q) ? 0 : 1);
  const places = (state.file?.places ?? [])
    .filter((p) => normalize(p.name).includes(q) || also(p))
    .sort((a, b) => starts(a) - starts(b) || a.name.length - b.name.length)
    .slice(0, Math.max(0, 40 - hits.length));
  areaResults.innerHTML =
    hits
      .map(
        (b, i) =>
          `<li data-i="${i}"><b>${esc(b.name)}</b>${also(b) ? ` (${esc(also(b)!)})` : ""}<span>${b.route ? `${esc(b.route)} route` : b.admin_level ? `admin_level ${esc(b.admin_level)}` : esc(b.place ?? "")}` +
          ` · r${b.id}${b.wikidata ? ` · ${esc(b.wikidata)}` : ""}</span></li>`,
      )
      .join("") +
      places
        .map(
          (p, i) =>
            `<li data-p="${i}"><b>${esc(p.name)}</b>${also(p) ? ` (${esc(also(p)!)})` : ""}<span>${esc(p.place)}, no boundary of its own: the area around it` +
            ` · n${p.id}${p.wikidata ? ` · ${esc(p.wikidata)}` : ""}</span></li>`,
        )
        .join("") || `<li class="none">No boundary, place or route with that name</li>`;
  areaResults.hidden = false;
  areaResults.querySelectorAll<HTMLLIElement>("li[data-i]").forEach((li) =>
    li.addEventListener("mousedown", (e) => {
      e.preventDefault();
      chooseBoundary(hits[Number(li.dataset.i)]);
    }),
  );
  areaResults.querySelectorAll<HTMLLIElement>("li[data-p]").forEach((li) =>
    li.addEventListener("mousedown", (e) => {
      e.preventDefault();
      choosePlace(places[Number(li.dataset.p)]);
    }),
  );
});

/// A place mapped only as a node: the smallest administrative boundary
/// around it is the area (Keflavík: Reykjanesbær).
async function choosePlace(p: PlaceInfo) {
  areaResults.hidden = true;
  areaInput.value = p.name;
  try {
    const b = await invoke<BoundaryInfo>("place_area", { id: p.id });
    chooseBoundary(b, `${p.name} has no boundary of its own on OSM: ${b.name}, which contains it, is analysed.`);
  } catch (e) {
    const noteEl = $("area-note");
    noteEl.textContent = `${p.name}: ${e}`;
    noteEl.hidden = false;
  }
}
areaInput.addEventListener("blur", () => setTimeout(() => (areaResults.hidden = true), 100));
areaInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    const first = areaResults.querySelector<HTMLLIElement>("li[data-i]");
    first?.dispatchEvent(new MouseEvent("mousedown"));
  }
});

$("analyze-btn").addEventListener("click", () => analyze());

async function analyze() {
  if (!state.boundary) return;
  const lang = ($("lang-input") as HTMLInputElement).value.trim() || null;
  const s = await busy(`Matching ${state.boundary.name}`, () =>
    invoke<Session>("analyze", {
      relationId: state.boundary!.id,
      radiusM: Math.max(50, Number(radiusInput.value) || 1000),
      lang,
      byName: ($("byname-input") as HTMLInputElement).checked,
    }),
  );
  if (!s) return;
  state.session = s;
  state.selected = null;
  state.tagSelected = null;
  $("area-name").textContent = s.area.name;
  document.body.classList.add("has-session");
  showSetup(false);
  ($("lang-input") as HTMLInputElement).placeholder = s.primary_lang;
  const classes = new Map<string, number>();
  for (const it of s.items) for (const c of it.class_labels) classes.set(c, (classes.get(c) ?? 0) + 1);
  ($("class-select") as HTMLSelectElement).innerHTML =
    `<option value="">All classes</option>` +
    [...classes.entries()]
      .sort((a, b) => b[1] - a[1])
      .map(([c, n]) => `<option value="${esc(c)}">${esc(c)} (${n})</option>`)
      .join("");
  state.classFilter = "";
  state.tagSelected = null;
  const keys = new Map<string, number>();
  for (const t of s.tag_suggestions) keys.set(t.key, (keys.get(t.key) ?? 0) + 1);
  ($("tagkey-select") as HTMLSelectElement).innerHTML =
    `<option value="">All keys</option>` +
    [...keys.entries()].map(([k, n]) => `<option value="${esc(k)}">${esc(k)} (${n})</option>`).join("");
  const b = s.area.bbox;
  map.fitBounds([[b.min_lon, b.min_lat], [b.max_lon, b.max_lat]], { padding: 40, duration: 0 });
  state.newSelected = null;
  state.findSelected = null;
  await loadFinds();
  firstTask();
  renderList();
  renderDetail();
  updateExportButton();
}

// ---------------------------------------------------------------------------
// List

function allRows(): Row[] {
  const sess = state.session;
  if (!sess) return [];
  return [
    ...sess.items.map((it): Row => ({ kind: "item", it })),
    ...sess.tag_suggestions.filter((t) => t.candidates.length).map((t): Row => ({ kind: "tag", t })),
    ...typeLinks().map((t): Row => ({ kind: "tag", t })),
    ...(sess.type_items ?? []).map((ti): Row => ({ kind: "type", ti })),
    ...(sess.new_items ?? []).map((n): Row => ({ kind: "new", n })),
    // An item made or connected from a category: its OSM link is a task of its own.
    ...(sess.new_items ?? []).flatMap((n): Row[] => {
      const d = state.decisions[newKey(n)];
      const q = d?.kind === "created" ? d.tags["wikidata"] : undefined;
      // Known to the analysis: its own row in task 5 is the one.
      return q && !sess.items.some((it) => it.item.qid === q) ? [{ kind: "newlink", n, q }] : [];
    }),
    ...factTargets().map((t): Row => ({ kind: "facts", t })),
    ...(state.finds?.finds ?? []).map((f): Row => ({ kind: "find", f })),
    // An item made from a find, or one found for it that OSM lacks: its OSM link is task 5's, until the analysis knows it.
    ...(state.finds?.finds ?? []).flatMap((f): Row[] => {
      const found = findItem(state.decisions[findKey(f)], f);
      const q = findMade(f) ?? (found && f.status === "unlinked" ? found.qid : null);
      return q && !sess.items.some((it) => it.item.qid === q) ? [{ kind: "findlink", f, q }] : [];
    }),
  ];
}

function rowKey(r: Row) {
  return r.kind === "item"
    ? r.it.item.qid
    : r.kind === "tag"
      ? r.t.id
      : r.kind === "new"
        ? newKey(r.n)
        : r.kind === "facts"
          ? factKey(r.t)
          : r.kind === "type"
            ? typeKey(r.ti)
            : r.kind === "find"
              ? findKey(r.f)
              : r.kind === "findlink"
                ? `flink:${r.q}`
                : `link:${r.q}`;
}

function selectedRow(): Row | null {
  if (state.mode === "tags") return state.tagSelected ? { kind: "tag", t: state.tagSelected } : null;
  if (state.mode === "new") return state.newSelected ? { kind: "new", n: state.newSelected } : null;
  if (state.mode === "newlink")
    return state.newSelected && state.newLinkQ ? { kind: "newlink", n: state.newSelected, q: state.newLinkQ } : null;
  if (state.mode === "facts") return state.factSelected ? { kind: "facts", t: state.factSelected } : null;
  if (state.mode === "find") return state.findSelected ? { kind: "find", f: state.findSelected } : null;
  if (state.mode === "type") return state.typeSelected ? { kind: "type", ti: state.typeSelected } : null;
  if (state.mode === "findlink")
    return state.findSelected && state.findLinkQ ? { kind: "findlink", f: state.findSelected, q: state.findLinkQ } : null;
  return state.selected ? { kind: "item", it: state.selected } : null;
}

function renderSections(all: Row[]) {
  const counts: Record<string, number> = {};
  for (const r of all) {
    const { section, state: st } = rowState(r);
    const half = FILTERS[section].todo.some((f) => f.state === st) ? "todo" : "done";
    counts[`${section}:${half}`] = (counts[`${section}:${half}`] ?? 0) + 1;
    counts[`${section}:${st}`] = (counts[`${section}:${st}`] ?? 0) + 1;
  }
  const has = !!state.session;
  const todo = (sec: Section) => (has ? String(counts[`${sec}:todo`] ?? 0) : "");
  const i = TASKS.findIndex((t) => t.key === state.section);
  $("task-btn").innerHTML = `<span class="task-num">${i + 1}</span><span class="task-name">${esc(TASKS[i].name)}</span><span class="task-count">${todo(
    state.section,
  )}</span><span class="task-caret">▾</span>`;
  $("task-menu").innerHTML = TASKS.map(
    (t, j) => `<button data-task="${t.key}" class="${t.key === state.section ? "on" : ""}">
      <span class="task-num">${j + 1}</span>
      <span class="task-text">${esc(t.name)}</span>
      <span class="task-count">${todo(t.key)}</span>
    </button>`,
  ).join("");
  $("task-menu").querySelectorAll<HTMLButtonElement>("[data-task]").forEach((b) =>
    b.addEventListener("click", () => {
      $("task-menu").hidden = true;
      state.section = b.dataset.task as Section;
      renderList();
    }),
  );
  const f = FILTERS[state.section];
  const cur = state.filter[state.section];
  const done = f.done.some((x) => x.state === cur);
  const n = (st: RowState) => counts[`${state.section}:${st}`] ?? 0;
  // To do or done, then the lists of that half.
  const pick = (list: Filter[]) => (list.find((x) => n(x.state)) ?? list[0]).state;
  const chips = done ? f.done : f.todo;
  $("seg").innerHTML =
    `<div class="seg-main">
      <button class="${done ? "" : "on"}" data-half="todo">To do <span>${counts[`${state.section}:todo`] ?? 0}</span></button>
      <button class="${done ? "on" : ""}" data-half="done">Done <span>${counts[`${state.section}:done`] ?? 0}</span></button>
    </div>` +
    (chips.length > 1
      ? `<div class="seg-more">${chips
          .map((x) => `<a href="#" class="${x.state === cur ? "on" : ""}" data-filter="${x.state}" title="${esc(x.title)}">${esc(x.label)} ${n(x.state)}</a>`)
          .join(" · ")}</div>`
      : "");
  $("seg").querySelectorAll<HTMLElement>("[data-half]").forEach((b) =>
    b.addEventListener("click", () => {
      state.filter[state.section] = pick(b.dataset.half === "done" ? f.done : f.todo);
      renderList();
    }),
  );
  $("seg").querySelectorAll<HTMLElement>("[data-filter]").forEach((b) =>
    b.addEventListener("click", (e) => {
      e.preventDefault();
      state.filter[state.section] = b.dataset.filter as RowState;
      renderList();
    }),
  );
  // Only the filters that apply to what the task lists.
  $("more-filters").hidden =
    state.section === "create" ||
    state.section === "commons" ||
    state.section === "facts" ||
    state.section === "finds" ||
    state.section === "types";
  if (state.section === "finds" && has) {
    const read = state.finds?.read.length ?? 0;
    $("seg").insertAdjacentHTML(
      "beforeend",
      `<div class="seg-more"><a href="#" id="finds-read">Read the area's articles…</a>${read ? ` · ${read} read` : ""}</div>`,
    );
    $("seg")
      .querySelector("#finds-read")!
      .addEventListener("click", (e) => {
        e.preventDefault();
        findsDialog();
      });
  }
  $("class-select").hidden = state.section !== "link";
  $("loc-select").hidden = state.section !== "link";
  $("tagkey-select").hidden = state.section !== "add";
  $("source-select").hidden = state.section !== "add";
}

$("task-btn").addEventListener("click", (e) => {
  e.stopPropagation();
  $("task-menu").hidden = !$("task-menu").hidden;
});
document.addEventListener("click", (e) => {
  if (!(e.target as HTMLElement).closest(".task-wrap")) $("task-menu").hidden = true;
});

/** After an analysis: the first task with something to do. */
function firstTask() {
  for (const t of TASKS) {
    const todo = allRows().filter((r) => {
      const rs = rowState(r);
      return rs.section === t.key && FILTERS[t.key].todo.some((f) => f.state === rs.state);
    });
    if (todo.length) {
      state.section = t.key;
      const n = (st: RowState) => todo.filter((r) => rowState(r).state === st).length;
      state.filter[t.key] = (FILTERS[t.key].todo.find((f) => n(f.state)) ?? FILTERS[t.key].todo[0]).state;
      return;
    }
  }
}

function itemRowHtml(it: MatchItem, i: number) {
  const s = state.session!;
  const best = it.candidates[0];
  const f = best ? s.features[best.primary] : undefined;
  const sel = state.mode === "items" && state.selected === it;
  const target =
    viewState(it) === "enrich"
      ? `<div class="sub osm">Missing: ${esc(missingOf(it).join(", "))}</div>`
      : f
        ? `<div class="sub osm">→ ${esc(featureName(f) || typeSummary(f))}${best.distance_m != null ? ` · ${Math.round(Math.max(0, best.distance_m))} m` : ""}${
            it.candidates.length > 1 ? ` · ${it.candidates.length} possible objects` : ""
          }</div>`
        : "";
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "item", it }).state]}"></i>
    <div class="main">
      <div class="title">${esc(itemLabel(it))}${it.item.heritage ? ` <span class="badge">heritage</span>` : ""}${
        it.item.found_by_name
          ? ` <span class="badge nocoord">name only</span>`
          : it.item.article_point
            ? ` <span class="badge nocoord">point from Wikipedia</span>`
            : it.item.coords.length
              ? ""
              : ` <span class="badge nocoord">no coordinates</span>`
      }</div>
      <div class="sub">${esc(it.class_labels.slice(0, 2).join(", ") || it.item.description || "")}</div>
      ${target}
    </div>
  </li>`;
}

function tagRowHtml(t: TagSuggestion, i: number) {
  const c = t.candidates[0];
  const n = t.members.length;
  const sel = state.mode === "tags" && state.tagSelected === t;
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "tag", t }).state]}"></i>
    <div class="main">
      <div class="title">${esc(tagTargetName(t))}${n > 1 ? ` <span class="muted">and ${n - 1} more</span>` : ""}</div>
      <div class="sub">${esc(KEY_LABEL[t.key] ?? t.key)}: ${esc(c.label)}</div>
      <div class="sub osm">${t.source === "commons" ? `${c.sitelinks} photo${c.sitelinks === 1 ? "" : "s"} on Commons` : `from “${esc(t.text)}”`}</div>
    </div>
  </li>`;
}

function renderList() {
  const s = state.session;
  const all = allRows();
  renderSections(all);
  const list = $("item-list");
  if (!s) {
    list.innerHTML = "";
    return;
  }
  const cur = state.filter[state.section];
  const q = normalize(state.search);
  const rows = all.filter((r) => {
    const rs = rowState(r);
    if (rs.section !== state.section || rs.state !== cur) return false;
    if (r.kind === "item") {
      const it = r.it;
      if (state.classFilter && !it.class_labels.includes(state.classFilter)) return false;
      const hasCoords = it.item.coords.length > 0;
      if (state.locFilter === "coords" && !hasCoords) return false;
      if (state.locFilter === "nocoords" && hasCoords) return false;
      if (state.locFilter === "article" && !it.item.article_point) return false;
      if (q && !normalize([it.item.qid, ...it.item.names, ...it.class_labels].join(" ")).includes(q)) return false;
    } else if (r.kind === "new" || r.kind === "newlink") {
      if (q && !normalize([r.n.label, r.n.category].join(" ")).includes(q)) return false;
    } else if (r.kind === "facts") {
      if (q && !normalize([r.t.qid, r.t.label, ...r.t.classes].join(" ")).includes(q)) return false;
    } else if (r.kind === "type") {
      if (q && !normalize([r.ti.value, r.ti.key].join(" ")).includes(q)) return false;
    } else if (r.kind === "find" || r.kind === "findlink") {
      if (q && !normalize([r.f.name, r.f.name_en ?? "", r.f.kind_en, r.f.address ?? ""].join(" ")).includes(q)) return false;
    } else {
      const t = r.t;
      if (state.tagKey && t.key !== state.tagKey) return false;
      if (state.tagSource && t.source !== state.tagSource) return false;
      if (q && !normalize([t.text, t.key, tagTargetName(t), t.candidates[0]?.label ?? ""].join(" ")).includes(q)) return false;
    }
    return true;
  });
  // Best first, so the easy ones go quickly; linked objects missing links
  // before names, and names that cover many objects before the rest.
  const score = (r: Row) =>
    r.kind === "item"
      ? 2 + (r.it.candidates[0]?.score ?? -1)
      : r.kind === "tag"
        ? r.t.candidates[0].score
        : r.kind === "newlink"
          ? 4
          : r.kind === "type"
            ? r.ti.objects.length / 1000
            : r.kind === "find"
              ? (r.f.items.length ? 1 : 0) + (r.f.objects.length ? 0.5 : 0) + Math.min(r.f.facts.length, 5) / 10
              : r.kind === "findlink"
                ? 4
                : r.kind === "facts"
                  ? // Heritage first, then items with more to read.
                    (r.t.heritage ? 2 : 0) + factLangs(r.t).length * 0.5 + (r.t.commons_category ? 0.2 : 0)
                  : hasExisting(r.n)
                    ? r.n.existing[0].score
                    : Math.min(r.n.photos, 50) / 50;
  rows.sort((a, b) => score(b) - score(a) || (a.kind === "tag" && b.kind === "tag" ? b.t.members.length - a.t.members.length : 0));
  state.rows = rows;
  state.visible = rows.flatMap((r) => (r.kind === "item" ? [r.it] : []));
  state.tagVisible = rows.flatMap((r) => (r.kind === "tag" ? [r.t] : []));
  list.innerHTML =
    rows
      .map((r, i) =>
        r.kind === "item"
          ? itemRowHtml(r.it, i)
          : r.kind === "tag"
            ? tagRowHtml(r.t, i)
            : r.kind === "new"
              ? newRowHtml(r.n, i)
              : r.kind === "facts"
                ? factRowHtml(r.t, i)
                : r.kind === "type"
                  ? typeRowHtml(r.ti, i)
                  : r.kind === "find"
                    ? findRowHtml(r.f, i)
                    : r.kind === "findlink"
                      ? findLinkRowHtml(r.f, r.q, i)
                      : newLinkRowHtml(r.n, r.q, i),
      )
      .join("") ||
    `<li class="none">Nothing here${q || state.classFilter || state.locFilter || state.tagKey || state.tagSource ? " with these filters" : ""}.</li>`;
  list.querySelectorAll<HTMLLIElement>("li[data-i]").forEach((li) =>
    li.addEventListener("click", () => selectRow(state.rows[Number(li.dataset.i)], true)),
  );
  $("summary").textContent = `${rows.length} shown · ${s.area.name} · ${s.feature_count.toLocaleString()} OSM objects`;
  refreshMap();
}

function selectRow(r: Row | null | undefined, fit: boolean) {
  if (!r) return;
  if (r.kind === "item") {
    state.mode = "items";
    select(r.it, fit);
  } else if (r.kind === "new") {
    state.mode = "new";
    selectNew(r.n, fit);
  } else if (r.kind === "newlink") {
    state.mode = "newlink";
    state.newLinkQ = r.q;
    selectNew(r.n, fit);
  } else if (r.kind === "facts") {
    state.mode = "facts";
    selectFacts(r.t, fit);
  } else if (r.kind === "type") {
    state.mode = "type";
    selectType(r.ti, fit);
  } else if (r.kind === "find") {
    state.mode = "find";
    selectFind(r.f, fit);
  } else if (r.kind === "findlink") {
    state.mode = "findlink";
    state.findLinkQ = r.q;
    selectFind(r.f, fit);
  } else {
    state.mode = "tags";
    selectTag(r.t, fit);
  }
}

/** Marks the selected row in the list. */
function markSelected() {
  const cur = selectedRow();
  document.querySelectorAll<HTMLLIElement>("#item-list li[data-i]").forEach((li) => {
    const r = state.rows[Number(li.dataset.i)];
    const sel = !!cur && !!r && rowKey(r) === rowKey(cur);
    li.classList.toggle("sel", sel);
    if (sel) li.scrollIntoView({ block: "nearest" });
  });
}

/** After a decision: the next row of the list as it was before. */
function advance(before: Row[], current: Row | null) {
  const i = current ? before.findIndex((x) => rowKey(x) === rowKey(current)) : -1;
  const keys = new Set(state.rows.map(rowKey));
  const next = before.slice(i + 1).find((x) => keys.has(rowKey(x)));
  if (next) selectRow(state.rows.find((x) => rowKey(x) === rowKey(next)), true);
  else if (current) selectRow(current, false);
}

$("search-input").addEventListener("input", (e) => {
  state.search = (e.target as HTMLInputElement).value;
  renderList();
});
$("loc-select").addEventListener("change", (e) => {
  state.locFilter = (e.target as HTMLSelectElement).value;
  renderList();
});
$("class-select").addEventListener("change", (e) => {
  state.classFilter = (e.target as HTMLSelectElement).value;
  renderList();
});

function select(it: MatchItem | null, fit: boolean) {
  state.selected = it;
  state.candidateIdx = 0;
  if (it) {
    // Show the accepted candidate when coming back to a decided item.
    const d = state.decisions[it.item.qid];
    if (d && d.kind !== "rejected") {
      const i = it.candidates.findIndex((c) => d.members.includes(c.primary));
      if (i >= 0) state.candidateIdx = i;
    }
  }
  markSelected();
  renderDetail();
  $("detail").scrollTop = 0;
  if (it) showDetailPane();
  refreshSelection();
  if (it && fit) fitItem(it);
}

/** iPhone: the list and the item (map and detail) are separate screens. */
function showDetailPane() {
  if (document.body.classList.contains("pane-detail")) return;
  document.body.classList.add("pane-detail");
  map.resize();
}

$("back-btn").addEventListener("click", () => document.body.classList.remove("pane-detail"));

function pickCandidate(i: number) {
  const it = state.selected;
  if (!it || i < 0 || i >= it.candidates.length) return;
  state.candidateIdx = i;
  renderDetail();
  refreshSelection();
}

function move(delta: number) {
  if (!state.rows.length) return;
  const cur = selectedRow();
  const i = cur ? state.rows.findIndex((r) => rowKey(r) === rowKey(cur)) : -1;
  const j = Math.max(0, Math.min(state.rows.length - 1, i + delta));
  selectRow(state.rows[j], true);
}

// ---------------------------------------------------------------------------
// Detail panel

function tagChoices(it: MatchItem) {
  let c = state.tagChoice[it.item.qid];
  // Choices restored from the drafts may predate a new proposal: fill in its keys.
  const complete = c && it.proposed.every((p) => c[p.key] && (!p.wiki_key || c[p.wiki_key]));
  if (!complete) {
    const saved = c;
    c = {};
    const linked = it.status === "linked";
    for (const p of it.proposed) {
      // On a linked object only the missing keys are worth ticking.
      const on = p.default_on && (!linked || missingOf(it).includes(p.key));
      c[p.key] = { on, value: p.value, picked: on ? p.value.split(";") : [] };
      if (p.wiki_key) {
        const v = articlesOf(c[p.key].picked);
        const wikiOn = on && v != null && (!linked || missingOf(it).includes(p.wiki_key));
        c[p.wiki_key] = { on: wikiOn, value: v ?? "", picked: [] };
      }
    }
    if (saved) for (const k of Object.keys(c)) if (saved[k]) c[k] = saved[k];
    state.tagChoice[it.item.qid] = c;
  }
  return c;
}

/// "hu:Volánbusz;hu:V-Busz" for the ticked items, or null when one has no
/// article in the primary language.
function articlesOf(qids: string[]): string | null {
  const wp = state.session?.entity_wikipedia ?? {};
  const a = qids.filter(Boolean).map((q) => wp[q]);
  return a.length && a.every(Boolean) ? a.join(";") : null;
}

/// The Wikipedia row under operator:wikidata etc., following the ticked items.
function wikiRow(p: ProposedTag, ch: TagChoice, choices: Record<string, TagChoice>) {
  const key = p.wiki_key!;
  const picked = p.items.length > 1 ? ch.picked : ch.on ? p.value.split(";") : [];
  const v = articlesOf(picked);
  const wc = choices[key] ?? (choices[key] = { on: false, value: "", picked: [] });
  wc.value = v ?? "";
  if (v == null) wc.on = false;
  const why = picked.length ? "no article in this language for every ticked item" : "nothing ticked";
  return `<label class="tagrow"><input type="checkbox" data-tagon="${esc(key)}" ${wc.on ? "checked" : ""} ${v == null ? "disabled" : ""}>
    <span class="k">${esc(key)}</span><span class="v">${v == null ? `<span class="ename">${why}</span>` : `<code>${esc(v)}</code>`}</span></label>`;
}

/// " Pátzay Pál; Kisfaludi Strobl Zsigmond" after a Q-id list.
function entityNames(value: string) {
  const labels = state.session?.entity_labels ?? {};
  if (!/^Q\d+(;Q\d+)*$/.test(value)) return "";
  const names = value.split(";").map((q) => (labels[q] ? wdLink(q, labels[q]) : ""));
  return ` <span class="ename">${names.filter(Boolean).join("; ")}</span>`;
}

function wdLink(qid: string, text: string) {
  return link(`https://www.wikidata.org/wiki/${qid}`, text);
}

/// One checkbox per item, for a tag that may hold several (operators, artists...).
function multiItemRow(p: ProposedTag, ch: TagChoice) {
  const labels = state.session?.entity_labels ?? {};
  const rows = p.items
    .map((q) => {
      const ended = p.ended.includes(q);
      const period = p.periods[q] ? ` <span class="period">${esc(p.periods[q])}${ended ? ", ended" : ""}</span>` : "";
      return `<div class="valrow ${ended ? "ended" : ""}">
        <input type="checkbox" data-tagitem="${esc(p.key)}" data-q="${esc(q)}" ${ch.picked.includes(q) ? "checked" : ""}>
        ${wdLink(q, labels[q] ?? q)} <code>${esc(q)}</code>${period}</div>`;
    })
    .join("");
  return `<div class="tagrow multi"><span class="cbspace"></span><span class="k">${esc(p.key)}</span><div class="vals">${rows}</div></div>`;
}

/// Another item on a same-named object nearby, or on one nearby whose item
/// names the same Commons category: Wikidata probably has the thing twice,
/// and the fix is a merge there, not a second OSM object.
function twinNote(it: MatchItem) {
  const parts: string[] = [];
  if (!it.item.classes.length)
    parts.push(`Wikidata gives this item no class (P31), so the type of the candidates cannot be checked.`);
  for (const t of it.twins) {
    const f = state.session?.features[t.osm];
    // Wikidata merges the newer item into the older one.
    const [from, to] = [t.qid, it.item.qid].sort((a, b) => Number(b.slice(1)) - Number(a.slice(1)));
    const merge = `https://www.wikidata.org/wiki/Special:MergeItems?fromid=${from}&toid=${to}`;
    parts.push(
      `${link(osmUrl(t.osm), t.osm)} ${esc(featureName(f))}${f ? ` (${esc(typeSummary(f))})` : ""} already carries ${wdLink(t.qid, t.qid)}` +
        (t.category ? `, which names the same Commons category, ${link(`https://commons.wikimedia.org/wiki/Category:${encodeURIComponent(t.category.replace(/ /g, "_"))}`, t.category)}` : "") +
        `: ` +
        `probably the same thing twice on Wikidata. Compare the two and ${link(merge, "merge them")} rather than linking another object.`,
    );
  }
  return parts.length ? `<div class="nocoord-note">${parts.join("<br>")}</div>` : "";
}

/// A company works from the building; it is not the building.
function companyNote(it: MatchItem) {
  if (it.kind !== "company") return "";
  const wrong = it.linked.filter((r) => state.session?.features[r]?.tags.wikidata === it.item.qid);
  const fix = wrong.length
    ? ` OSM has it in <code>wikidata</code> on ${wrong.map((r) => link(osmUrl(r), r)).join(", ")}: add <code>operator:wikidata</code> here and remove the <code>wikidata</code> tag in JOSM.`
    : "";
  return `<div class="nocoord-note">A company or agency: it is linked as the operator of the building (<code>operator:wikidata</code>), not as the building itself.${fix}</div>`;
}

function link(url: string, text: string) {
  return `<a href="#" data-url="${esc(url)}">${esc(text)}</a>`;
}

function renderCandidate(c: Candidate, i: number, it: MatchItem) {
  const s = state.session!;
  const f = s.features[c.primary];
  const chosen = i === state.candidateIdx;
  const d = state.decisions[it.item.qid];
  const accepted = d && d.kind !== "rejected" && d.members.includes(c.primary);
  const tags = f
    ? Object.entries(f.tags)
        .map(([k, v]) => `<tr><td>${esc(k)}</td><td>${esc(v)}</td></tr>`)
        .join("")
    : "";
  const parts = c.optional?.length ? "stops" : c.primary.startsWith("r") ? "routes" : "ways";
  const more = c.members.length > 1 ? ` <span class="badge">${c.members.length} ${parts}</span>` : "";
  return `<div class="cand ${chosen ? "chosen" : ""} ${accepted ? "accepted" : ""}" data-i="${i}">
    <div class="cand-head">
      <span class="num">${i + 1}</span>
      <div class="cand-title">
        <b>${esc(featureName(f) || "(no name)")}</b>${more}
        <div class="sub">${f ? esc(typeSummary(f)) : ""}</div>
      </div>
      ${c.manual ? `<span class="badge">entered</span>` : `<div class="score-pill" style="--s:${c.score}">${Math.round(c.score * 100)}</div>`}
    </div>
    <div class="reasons">${c.reasons.map(esc).join(" · ")}</div>
    ${chosen ? optionalBox(it.item.qid, c.primary, c.optional ?? []) : ""}
    <div class="cand-actions">
      ${link(osmUrl(c.primary), c.primary)}
      ${accepted ? `<span class="badge done">linked</span>` : ""}
      <button class="btn small josm-only" data-josm="${i}">Load in JOSM</button>
    </div>
    ${chosen ? `<details><summary>All tags</summary><table class="tags">${tags}</table></details>` : ""}
  </div>`;
}

// ---------------------------------------------------------------------------
// Linking an item to an OSM object the matcher did not offer

function pickObjectBox(it: MatchItem) {
  return objectEntryBox(it.candidates.length > 0);
}

/** Type and id of an OSM object the matcher did not offer: for an item, and
 * for an item made from a Commons category. */
function objectEntryBox(offered: boolean) {
  const open = offered ? "" : "open";
  return `<details class="pick-object" ${open}>
    <summary>${offered ? "None of these? Enter the OSM object" : "It is on OSM: enter the object"}</summary>
    <div class="pick-row">
      <select id="pick-type" aria-label="Object type">
        <option value="node">Node</option><option value="way">Way</option><option value="relation">Relation</option>
      </select>
      <input id="pick-id" type="text" inputmode="numeric" autocomplete="off" placeholder="ID, or its openstreetmap.org link" />
      <button class="btn small" id="pick-go">Show</button>
    </div>
    <p class="muted">The object is read from OSM and shown on the map with its name and distance. Nothing is linked until you press Link.</p>
  </details>`;
}

/** "123" with the chosen type, "n123"/"w45"/"r6", or an openstreetmap.org link. */
function parseObjectRef(text: string, type: string): OsmRef | null {
  const t = text.trim();
  const url = t.match(/(node|way|relation)\/(\d+)/i);
  if (url) return `${url[1][0].toLowerCase()}${url[2]}`;
  const short = t.match(/^([nwr])\s*(\d+)$/i);
  if (short) return `${short[1].toLowerCase()}${short[2]}`;
  if (/^\d+$/.test(t)) return `${type[0]}${t}`;
  return null;
}

function distanceM(a: [number, number], b: [number, number]) {
  const rad = Math.PI / 180;
  const dLat = (b[1] - a[1]) * rad;
  const dLon = (b[0] - a[0]) * rad;
  const h = Math.sin(dLat / 2) ** 2 + Math.cos(a[1] * rad) * Math.cos(b[1] * rad) * Math.sin(dLon / 2) ** 2;
  return 2 * 6_371_000 * Math.asin(Math.sqrt(h));
}

function bindPickObject(el: HTMLElement, it: MatchItem) {
  bindObjectEntry(
    el,
    (r) => {
      const known = it.candidates.findIndex((c) => c.primary === r || c.members.includes(r));
      if (known >= 0) pickCandidate(known);
      return known >= 0;
    },
    (r, f) => {
      const d = it.item.coords.length ? Math.min(...it.item.coords.map((c) => distanceM(c, f.center))) : null;
      const reasons = ["entered by you"];
      if (d != null) reasons.push(d < 1000 ? `${Math.round(d)} m from the item's point` : `${(d / 1000).toFixed(1)} km from the item's point`);
      else reasons.push("the item has no coordinates to compare with");
      if (f.tags.wikidata) reasons.push(`already has wikidata=${f.tags.wikidata}`);
      it.candidates.push({ primary: r, members: [r], optional: [], score: 0, distance_m: d, name_score: 0, matched_name: null, type_score: 0, reasons, manual: true });
      state.candidateIdx = it.candidates.length - 1;
      renderDetail();
      refreshSelection();
      fitItem(it);
    },
  );
}

/** Reads the entered object from OSM: `known` handles one already offered
 * (true when it did), `found` the object read. */
function bindObjectEntry(el: HTMLElement, known: (r: OsmRef) => boolean, found: (r: OsmRef, f: Feature) => void) {
  const input = el.querySelector<HTMLInputElement>("#pick-id");
  const type = el.querySelector<HTMLSelectElement>("#pick-type");
  const go = el.querySelector<HTMLButtonElement>("#pick-go");
  if (!input || !type || !go) return;
  const show = async () => {
    const r = parseObjectRef(input.value, type.value);
    if (!r) return toast("Enter the object's number, or paste its openstreetmap.org link.", true);
    if (known(r)) return;
    const f = await busy("Reading the object from OSM", () => invoke<Feature | null>("osm_object", { osm: r }));
    if (f === undefined) return;
    if (!f) return toast(`${r} is not on OSM, or it was deleted.`, true);
    state.session!.features[r] = f;
    found(r, f);
  };
  go.addEventListener("click", (e) => {
    e.preventDefault();
    show();
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      show();
    }
  });
}

/** Item -> its image's Commons categories, asked when the item is opened. */
const imageCats = new Map<string, string[]>();

function fetchImageCats(w: { qid: string; image: string | null; commons_category: string | null }) {
  if (!w.image || w.commons_category || imageCats.has(w.qid)) return;
  imageCats.set(w.qid, []);
  invoke<string[]>("image_categories", { file: w.image })
    .then((cs) => {
      imageCats.set(w.qid, cs);
      if (cs.length && state.selected?.item.qid === w.qid) renderDetail();
    })
    .catch(() => imageCats.delete(w.qid));
}

/** Category -> its Commons page, cleaned to text and links; asked when opened. */
const catDescs = new Map<string, string>();

function fetchCategoryDescription(category: string) {
  if (catDescs.has(category)) return;
  catDescs.set(category, "");
  invoke<string>("category_description", { category })
    .then((html) => {
      catDescs.set(category, cleanCommonsHtml(html));
      if (state.newSelected?.category === category) {
        if (state.mode === "newlink") renderNewLinkDetail();
        else renderNewDetail();
      }
    })
    .catch(() => catDescs.delete(category));
}

/** Text and links of a Commons page: the descriptions in each language and the
 * boxes (monument ID and the like), without images, maps, the coordinates box
 * (the map shows them) or anything that runs. Parsed inertly by DOMParser. */
function cleanCommonsHtml(html: string): string {
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc
    .querySelectorAll("script,style,img,.mw-kartographer-maplink,.geo,.wikidatainfobox,.navbox,.mw-empty-elt")
    .forEach((e) => e.remove());
  const inline = (n: Node): string => {
    if (n.nodeType === Node.TEXT_NODE) return esc(n.textContent ?? "");
    if (!(n instanceof Element)) return "";
    const inner = Array.from(n.childNodes).map(inline).join("");
    if (n.tagName === "A") {
      let href = n.getAttribute("href") ?? "";
      if (href.startsWith("/wiki/")) href = "https://commons.wikimedia.org" + href;
      else if (href.startsWith("//")) href = "https:" + href;
      return /^https?:\/\//.test(href) ? `<a href="#" data-url="${esc(href)}">${inner}</a>` : inner;
    }
    if (n.tagName === "B" || n.tagName === "STRONG") return `<b>${inner}</b>`;
    if (n.tagName === "BR") return " ";
    return inner;
  };
  const blocks: string[] = [];
  const root = doc.querySelector(".mw-parser-output") ?? doc.body;
  const walk = (el: Element) => {
    for (const c of Array.from(el.children)) {
      if (c.tagName === "TABLE") {
        // Coordinates are on the map; other boxes say what the thing is.
        if (/Object location|Camera location/.test(c.textContent ?? "")) continue;
        for (const tr of Array.from(c.querySelectorAll("tr"))) {
          const cells = Array.from(tr.children).map((td) => inline(td).replace(/\s+/g, " ").trim()).filter(Boolean);
          if (cells.length) blocks.push(cells.join(": "));
        }
      } else if (c.classList.contains("description") || ["P", "LI", "DD", "DT", "H2", "H3", "H4"].includes(c.tagName)) {
        const t = inline(c).replace(/\s+/g, " ").trim();
        if (t) blocks.push(t);
      } else {
        walk(c);
      }
    }
  };
  walk(root);
  return blocks.map((b) => `<p>${b}</p>`).join("");
}

function commonsDescription(n: NewItem) {
  fetchCategoryDescription(n.category);
  const d = catDescs.get(n.category);
  return d ? `<div class="commons-desc">${d}</div>` : "";
}

const DECIDED: Record<string, string> = {
  accepted: "Linked, not saved yet",
  exported: "Saved",
  rejected: "Not a match",
};

/** The buttons under an item or a name: Link, Not this one, Skip. */
function actionBar(main: { label: string; enabled: boolean; reject: boolean } | null) {
  const keys = !mobile;
  return `<div class="action-bar">
    ${main ? `<button class="btn primary" id="link-btn" ${main.enabled ? "" : "disabled"}>${esc(main.label)}${keys ? " <kbd>L</kbd>" : ""}</button>` : ""}
    ${main?.reject ? `<button class="btn" id="reject-btn">Not this one${keys ? " <kbd>N</kbd>" : ""}</button>` : ""}
    <button class="btn" id="next-btn">${main ? "Skip" : "Next"}${keys ? " <kbd>S</kbd>" : ""}</button>
  </div>`;
}

function bindActionBar(el: HTMLElement, link: () => void, reject: () => void) {
  el.querySelector("#link-btn")?.addEventListener("click", link);
  el.querySelector("#reject-btn")?.addEventListener("click", reject);
  el.querySelector("#next-btn")?.addEventListener("click", () => move(1));
}

function renderDetail() {
  if (state.mode === "tags") return renderTagDetail();
  if (state.mode === "new") return renderNewDetail();
  if (state.mode === "newlink") return renderNewLinkDetail();
  if (state.mode === "facts") return renderFactsDetail();
  if (state.mode === "find") return renderFindDetail();
  if (state.mode === "type") return renderTypeDetail();
  if (state.mode === "findlink") return renderFindLinkDetail();
  const el = $("detail");
  const it = state.selected;
  if (!it || !state.session) {
    if (state.session) el.innerHTML = `<div class="empty"><p>Select an item from the list or the map.</p></div>`;
    return;
  }
  const w = it.item;
  fetchImageCats(w);
  const d = shownDecision(state.decisions[w.qid], it.status);
  const choices = tagChoices(it);
  const img = w.image
    ? `<img class="thumb" loading="lazy" src="https://commons.wikimedia.org/wiki/Special:FilePath/${encodeURIComponent(w.image)}?width=360" alt="">`
    : "";
  const links = [
    link(`https://www.wikidata.org/wiki/${w.qid}`, w.qid),
    ...Object.entries(w.sitelinks)
      .filter(([l]) => l === state.session!.primary_lang || l === "en" || l === "de")
      .map(([l, t]) => link(`https://${l}.wikipedia.org/wiki/${encodeURIComponent(t.replace(/ /g, "_"))}`, `${l}: ${t}`)),
  ];
  const status = d
    ? `<div class="banner ${d.kind}">${DECIDED[d.kind]} · <a href="#" id="undo">Undo</a></div>`
    : it.status === "linked"
      ? `<div class="banner linked">Already on OSM: ${it.linked.map((r) => link(osmUrl(r), r)).join(", ")}</div>`
      : it.status === "excluded"
        ? `<div class="banner other">Not mappable: ${esc(it.excluded_because ?? "")}</div>`
        : it.status === "demolished"
          ? `<div class="banner other">Wikidata records it as demolished or dissolved${w.dissolved_year != null ? ` (${w.dissolved_year})` : ""}</div>`
          : w.demolished
            ? `<div class="banner other">Wikidata records it as dissolved or demolished${w.dissolved_year != null ? ` in ${w.dissolved_year}` : ""}. Check that what is mapped here, a suburb, a ruin or the building, is the same thing.</div>`
            : "";
  const isLinked = it.status === "linked";
  // The objects the tags would go on: the linked ones, or the chosen candidate.
  const targets: Feature[] = (isLinked ? it.targets : (it.candidates[state.candidateIdx]?.members ?? []))
    .map((r) => state.session!.features[r])
    .filter((f): f is Feature => !!f);
  const tagRows = it.proposed
    // A linked item lacks wikidata only on a street relation whose ways carry it.
    .filter((p) => !(isLinked && p.key === "wikidata" && !missingOf(it).includes("wikidata")))
    .map((p) => {
      const ch = choices[p.key];
      const cats = p.key === "wikimedia_commons" ? (imageCats.get(w.qid) ?? []).map((c) => `Category:${c}`) : [];
      const values = [p.value, ...p.alternatives, ...cats.filter((c) => c !== p.value && !p.alternatives.includes(c))];
      const valueUi =
        values.length > 1
          ? `<select data-tagval="${esc(p.key)}">${values
              .map((v) => `<option value="${esc(v)}" ${v === ch.value ? "selected" : ""}>${esc(v)}</option>`)
              .join("")}</select>`
          : `<span class="v"><code>${esc(p.value)}</code>${entityNames(p.value)}${
              p.periods[p.value] ? ` <span class="period">${esc(p.periods[p.value])}${p.ended.includes(p.value) ? ", ended" : ""}</span>` : ""
            }</span>`;
      const have = targets.map((f) => f.tags[p.key]).find((v) => v != null);
      const multi = p.items.length > 1;
      const note =
        have == null
          ? ""
          : have === ch.value
            ? `<div class="tagnote">already on OSM</div>`
            : `<div class="tagnote">OSM has <code>${esc(have)}</code>${entityNames(have)}; it is kept</div>`;
      const wiki = p.wiki_key ? wikiRow(p, ch, choices) : "";
      const catNote =
        cats.length && have == null
          ? `<div class="tagnote">The image is in ${cats
              .map((c) => link(`https://commons.wikimedia.org/wiki/${encodeURIComponent(c.replace(/ /g, "_"))}`, c))
              .join(", ")}. If one is about this item only, pick it above instead of the file.</div>`
          : "";
      if (multi) return multiItemRow(p, ch) + note + wiki;
      return `<label class="tagrow"><input type="checkbox" data-tagon="${esc(p.key)}" ${ch.on ? "checked" : ""} ${p.key === "wikidata" ? "disabled" : ""}>
        <span class="k">${esc(p.key)}</span>${valueUi}</label>${note}${catNote}${wiki}`;
    })
    .join("");
  const enrichCount = linksToAdd(choices, missingOf(it));
  const optionalTargets = it.optional_targets ?? [];
  const mainTargets = it.targets.filter((r) => !optionalTargets.includes(r));
  const sameTargets = mainTargets.length === it.linked.length && mainTargets.every((r) => it.linked.includes(r));
  const targetNote = sameTargets
    ? ""
    : `<p class="muted">Tags go to the street relation${mainTargets.length > 1 ? "s" : ""} ${mainTargets
        .map((r) => link(osmUrl(r), r))
        .join(", ")}, not to ${mainTargets.length > 1 ? "their" : "its"} ways.</p>`;
  const cands = isLinked
    ? `<p class="muted">Linked object${it.linked.length > 1 ? "s" : ""}: ${it.linked.map((r) => link(osmUrl(r), r)).join(", ")}</p>
       ${targetNote}
       ${optionalBox(it.item.qid, it.linked[0], optionalTargets)}`
    : it.candidates.length
      ? it.candidates.map((c, i) => renderCandidate(c, i, it)).join("")
      : `<p class="muted">No OSM object nearby looks like this item.</p>`;

  el.innerHTML = `
    ${status}
    <div class="item-head">
      ${img}
      <h2>${esc(itemLabel(it))}</h2>
      <div class="desc">${esc(w.description ?? "")}</div>
      <div class="classes">${it.class_labels.map((c) => `<span class="chip">${esc(c)}</span>`).join("")}
        ${w.heritage ? `<span class="chip heritage">heritage</span>` : ""}</div>
      <div class="links">${links.join(" · ")}</div>
      ${
        w.article_point
          ? `<div class="nocoord-note">No coordinates on Wikidata. The ${esc(w.article_point.wiki)} Wikipedia article ${link(
              `https://${w.article_point.wiki}.wikipedia.org/wiki/${encodeURIComponent(w.article_point.title.replace(/ /g, "_"))}`,
              w.article_point.title,
            )} puts it here, and candidates are found around that point.${
              w.place_unsure ? " Wikidata gives it no class, so check that it is a place." : ""
            }</div>`
          : w.found_by_name
          ? `<div class="nocoord-note">Wikidata has no location for this item. It is listed only because its name equals an OSM name here; check that it is the same thing.</div>`
          : w.coords.length
          ? ""
          : `<div class="nocoord-note">No coordinates on Wikidata. Placed here through ${
              w.located_via ? link(`https://www.wikidata.org/wiki/${w.located_via}`, w.located_via) : "the settlement"
            }; candidates are found by name${w.address ? " and address" : ""} within that place.</div>`
      }
      ${w.address ? `<div class="desc">Address: ${esc(w.address)}</div>` : ""}
      ${companyNote(it)}
      ${twinNote(it)}
    </div>
    <h3>${isLinked ? "Links that will be added" : "Tags that will be added"}</h3>
    <div class="tagbox">${tagRows}</div>
    <h3>${isLinked ? "On OSM" : it.candidates.length > 1 ? "Which OSM object is it?" : "OSM object"}</h3>
    <div class="cands">${cands}</div>
    ${isLinked || d || it.status === "excluded" ? "" : pickObjectBox(it)}
    ${actionBar(
      d
        ? null
        : isLinked
          ? {
              label: `Add ${enrichCount} link${enrichCount === 1 ? "" : "s"}`,
              enabled: enrichCount > 0,
              reject: false,
            }
          : it.candidates.length && it.status !== "excluded" && it.status !== "demolished"
            ? { label: "Link", enabled: true, reject: true }
            : null,
    )}`;

  el.querySelectorAll<HTMLAnchorElement>("a[data-url]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(a.dataset.url!);
    }),
  );
  el.querySelectorAll<HTMLDivElement>(".cand").forEach((c) =>
    c.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("button,a,details,label")) return;
      pickCandidate(Number(c.dataset.i));
    }),
  );
  el.querySelectorAll<HTMLButtonElement>("[data-josm]").forEach((b) =>
    b.addEventListener("click", () => loadInJosm(it.candidates[Number(b.dataset.josm)])),
  );
  el.querySelectorAll<HTMLInputElement>("[data-optional]").forEach((cb) =>
    cb.addEventListener("change", () => {
      const r = cb.dataset.optional!;
      const out = (state.leftOut[it.item.qid] ?? []).filter((x) => x !== r);
      if (!cb.checked) out.push(r);
      state.leftOut[it.item.qid] = out;
      refreshSelection();
    }),
  );
  el.querySelectorAll<HTMLInputElement>("[data-tagon]").forEach((cb) =>
    cb.addEventListener("change", () => {
      choices[cb.dataset.tagon!].on = cb.checked;
      // Drawn again: a Wikipedia row follows the items ticked above it, and the
      // button counts the links to add.
      const top = $("detail").scrollTop;
      renderDetail();
      $("detail").scrollTop = top;
    }),
  );
  el.querySelectorAll<HTMLInputElement>("[data-tagitem]").forEach((cb) =>
    cb.addEventListener("change", () => {
      const key = cb.dataset.tagitem!;
      const p = it.proposed.find((x) => x.key === key)!;
      const ch = choices[key];
      const picked = new Set(ch.picked);
      if (cb.checked) picked.add(cb.dataset.q!);
      else picked.delete(cb.dataset.q!);
      ch.picked = p.items.filter((q) => picked.has(q));
      ch.value = ch.picked.join(";");
      ch.on = ch.picked.length > 0;
      // Ticking an operator ticks its article too, if every one has one.
      if (p.wiki_key && cb.checked && articlesOf(ch.picked) != null) choices[p.wiki_key] = { on: true, value: "", picked: [] };
      renderDetail();
    }),
  );
  el.querySelectorAll<HTMLSelectElement>("[data-tagval]").forEach((sel) =>
    sel.addEventListener("change", () => {
      choices[sel.dataset.tagval!].value = sel.value;
      choices[sel.dataset.tagval!].on = true;
      renderDetail();
    }),
  );
  bindPickObject(el, it);
  bindActionBar(el, () => accept(state.candidateIdx), reject);
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    undo();
  });
}

// ---------------------------------------------------------------------------
// Task 3: Identify mappable things from Wikipedia (§ 4.11)

/** What the mapper set for a find's new item. */
interface FindForm {
  labels: Record<string, string>;
  descs: Record<string, string>;
  cls: [string, string] | null;
  address: boolean;
}
const findForms = new Map<string, FindForm>();
/** A find's facts, shown and ticked like task 7's. */
const findFacts = new Map<string, FactsState>();
/** The OSM object chosen for a find's new item (task 5). */
const findObject = new Map<string, number>();

function findKey(f: Find) {
  return `find:r${state.session!.area.relation_id}:${f.key}`;
}

function findForm(f: Find): FindForm {
  let x = findForms.get(f.key);
  if (!x) {
    const lang = f.lang || state.session!.primary_lang;
    const labels: Record<string, string> = { [lang]: f.name };
    if (lang !== "en") labels.en = f.name_en ?? "";
    const c = f.classes[0];
    x = {
      labels,
      descs: { [lang]: "", ...(lang !== "en" ? { en: "" } : {}) },
      cls: c ? [c.qid, c.label] : null,
      address: !!f.address,
    };
    findForms.set(f.key, x);
  }
  return x;
}

function findFactsState(f: Find): FactsState {
  let st = findFacts.get(f.key);
  if (!st) {
    const picks: Record<number, string | null> = {};
    f.facts.forEach((x, i) => (picks[i] = defaultPick(x)));
    st = {
      status: "done",
      found: {
        sources: state.finds!.sources,
        facts: f.facts,
        dropped: [],
        model: state.finds!.model,
      },
      on: new Set(),
      picks,
      added: new Set(),
    };
    findFacts.set(f.key, st);
  }
  return st;
}

/** Items some OSM object here carries in `wikidata`, for this session. */
let carriedCache: { s: Session | null; set: Set<string> } = { s: null, set: new Set() };
function carriedItems(): Set<string> {
  const s = state.session;
  if (carriedCache.s !== s) {
    const set = new Set<string>();
    for (const f of Object.values(s?.features ?? {})) for (const q of (f.tags["wikidata"] ?? "").split(";")) if (q) set.add(q.trim());
    carriedCache = { s, set };
  }
  return carriedCache.set;
}

/** The OSM objects a find's item may go on: named like it, of its sort, with no item yet. */
function linkable(f: Find): Feature[] {
  return f.objects.filter((o) => !o.tags["wikidata"]);
}

/** Words for a find's sort (finds::SORTS). */
const SORT_WORDS: Record<string, string> = {
  church: "a church",
  castle: "a castle",
  museum: "a museum",
  station: "a station",
  railway: "a railway line",
  watercourse: "a watercourse",
  water: "a lake or reservoir",
  spring: "a spring",
  landform: "a landform",
  cave: "a cave",
  mine: "a mine",
  monument: "a monument",
  park: "a park",
  sports: "a sports ground",
  structure: "a structure",
  building: "a building",
  settlement: "a settlement",
  other: "a thing",
};

/** The item made for a find (not one the mapper said exists). */
function findMade(f: Find): string | null {
  const d = state.decisions[findKey(f)];
  return d?.kind === "created" && d.tags["how"] !== "exists" ? d.tags["wikidata"] : null;
}

/** After an analysis: what was found in this area's articles before. */
/** finds::VERSION: finds checked by an older version are checked again. */
const FINDS_VERSION = 2;

async function loadFinds() {
  const s = state.session;
  if (!s) return;
  state.finds = await invoke<Finds>("load_finds", {
    relation: s.area.relation_id,
  }).catch(() => null);
  // Read before the checks of this version: checked again against Wikidata and OSM (no model is asked).
  if (state.finds?.finds.length && (state.finds.version ?? 0) < FINDS_VERSION) {
    const r = await busy("Checking the things found in the area's articles", () =>
      invoke<Finds>("recheck_finds", { relation: s.area.relation_id, known: knownForFinds() }),
    );
    if (r) state.finds = r;
  }
  for (const f of state.finds?.finds ?? []) for (const o of f.objects) s.features[o.osm] ??= o;
}

function knownForFinds() {
  const s = state.session!;
  return {
    area_q: s.area.tags["wikidata"] ?? null,
    area_name: s.area.name,
    lang: s.primary_lang,
    items: s.items.map((it) => [it.item.qid, it.item.names.length ? it.item.names : [itemLabel(it)]]),
    categories: (s.new_items ?? []).filter((n) => !state.decisions[newKey(n)]).map((n) => [n.category, n.label]),
  };
}

/** Headings of the article dialog, by why an article is offered (finds::area_articles). */
const ARTICLE_GROUPS: Record<string, string> = {
  "the area's article": "The area",
  "a part of the area": "Its parts (from OSM and Wikidata)",
  "a list about the area": "Lists",
  "about the area": "Topics: its sights, architecture, economy…",
  "linked from the area's article": "Linked from the area's article",
  "in the area's category": "In the area's Wikipedia category",
};

/** Which articles to read: the area's, its parts', lists about it, or any title. */
async function findsDialog() {
  const s = state.session;
  if (!s) return;
  const areaQ = s.area.tags["wikidata"];
  const info = await invoke<{ key: boolean }>("openai_info");
  if (!info.key && !(await openaiDialog())) return;
  const articles = areaQ
    ? ((await busy("Finding the area's articles", () => invoke<ArticleRef[]>("find_articles", { areaQ, lang: s.primary_lang }))) ?? [])
    : [];
  const read = state.finds?.read ?? [];
  const wasRead = (a: ArticleRef) => read.some((r) => r.lang === a.lang && r.title === a.title);
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "";
  dlg.onclick = null;
  dlg.innerHTML = `
    <h2>Read the area's articles</h2>
    <p>An OpenAI model reads each article ticked and names the things standing here that have a name of their own:
    buildings, monuments, parks, natural features. Each is checked against its sentence and against the items and Commons
    categories already known here; nothing reaches Wikidata until you create it. Town articles are long: each costs more
    than reading one item.</p>
    <div class="article-list">${
      articles.length
        ? [...new Set(articles.map((a) => a.why))]
            .map(
              (why) =>
                `<div class="article-group">${esc(ARTICLE_GROUPS[why] ?? why)}</div>` +
                articles
                  .map((a, i) => [a, i] as const)
                  .filter(([a]) => a.why === why)
                  .map(
                    ([a, i]) => `<label class="tagrow"><input type="checkbox" data-art="${i}" ${wasRead(a) ? "disabled" : i === 0 ? "checked" : ""}>
                      <span>${a.lang !== s.primary_lang ? `${esc(a.lang)}: ` : ""}${esc(a.title)}${wasRead(a) ? ` <span class="muted">· read</span>` : ""}</span></label>`,
                  )
                  .join(""),
            )
            .join("")
        : `<p class="muted">Wikidata names no article for this area.</p>`
    }</div>
    <div class="login-row"><input id="art-other" type="text" placeholder="Another article: its title in the ${esc(s.primary_lang)} Wikipedia" /></div>
    <p id="dlg-status" class="muted"></p>
    <div class="dlg-actions"><button class="btn" id="close-dlg">Cancel</button><button class="btn primary" id="art-read">Read</button></div>`;
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  dlg.querySelector("#art-read")!.addEventListener("click", async () => {
    const chosen = articles.filter((_, i) => dlg.querySelector<HTMLInputElement>(`[data-art="${i}"]`)?.checked);
    const other = dlg.querySelector<HTMLInputElement>("#art-other")!.value.trim();
    if (other)
      chosen.push({
        lang: s.primary_lang,
        title: other,
        why: "entered by you",
      });
    if (!chosen.length) return;
    dlg.close();
    const r = await busy(`Reading ${chosen.length} article${chosen.length === 1 ? "" : "s"}`, () =>
      invoke<Finds>("read_finds", {
        relation: s.area.relation_id,
        articles: chosen,
        known: knownForFinds(),
      }),
    );
    if (!r) return;
    const before = state.finds?.finds.length ?? 0;
    state.finds = r;
    for (const f of r.finds) for (const o of f.objects) s.features[o.osm] ??= o;
    toast(`${r.finds.length - before} new thing${r.finds.length - before === 1 ? "" : "s"} found.`);
    state.section = "finds";
    renderList();
  });
  dlg.showModal();
}

function findRowHtml(f: Find, i: number) {
  const sel = state.mode === "find" && state.findSelected?.key === f.key;
  const o = f.objects[0];
  const d = state.decisions[findKey(f)];
  const it = findItem(d, f);
  const notIt = d?.kind === "rejected" ? d.tags["not"] : undefined;
  const maybe = f.items.filter((c) => c.qid !== notIt);
  const may = it
    ? `${f.status === "mapped" ? "mapped as" : "on Wikidata as"} ${it.label || it.qid}`
    : maybe.length
      ? `may be ${maybe[0].label || maybe[0].qid}`
      : f.category
        ? `Commons: ${f.category}`
        : "";
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "find", f }).state]}"></i>
    <div class="main">
      <div class="title">${esc(f.name)}</div>
      <div class="sub">${esc(f.kind_en)}${f.address ? ` · ${esc(f.address)}` : ""}</div>
      <div class="sub osm">${esc(may || (o ? `→ ${featureName(o) || typeSummary(o)}` : "not on OSM by name"))}</div>
    </div>
  </li>`;
}

function findLinkRowHtml(f: Find, q: string, i: number) {
  const sel = state.mode === "findlink" && state.findSelected?.key === f.key;
  const o = linkable(f)[findObject.get(f.key) ?? 0];
  const made = findMade(f) === q;
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "findlink", f, q }).state]}"></i>
    <div class="main">
      <div class="title">${esc(made ? findForm(f).labels[f.lang] || f.name : f.item?.label || f.name)}${made ? ` <span class="badge">new</span>` : ""}</div>
      <div class="sub">${esc(q)} · ${made ? "made from Wikipedia" : "named in Wikipedia"}</div>
      <div class="sub osm">${o ? `→ ${esc(featureName(o) || typeSummary(o))}` : "not on OSM by name"}</div>
    </div>
  </li>`;
}

function selectFind(f: Find, fit: boolean) {
  state.findSelected = f;
  markSelected();
  renderDetail();
  $("detail").scrollTop = 0;
  showDetailPane();
  refreshSelection();
  if (fit && f.objects.length) {
    const b = new LngLatBounds();
    for (const o of f.objects) {
      b.extend([o.bbox.min_lon, o.bbox.min_lat]);
      b.extend([o.bbox.max_lon, o.bbox.max_lat]);
    }
    map.fitBounds(b, { padding: 80, maxZoom: 18, duration: 400 });
  }
}

function refreshFindSelection() {
  const f = state.findSelected;
  const chosen = f && state.mode === "findlink" ? (findObject.get(f.key) ?? 0) : -1;
  const shown = f ? (state.mode === "findlink" ? linkable(f) : f.objects) : [];
  src("sel")?.setData(empty);
  src("cands")?.setData({
    type: "FeatureCollection",
    features: shown.map((o, idx) => ({
      type: "Feature" as const,
      properties: { idx, n: idx + 1, chosen: idx === chosen, linked: false },
      geometry: geomToGeoJSON(o),
    })),
  });
}

function sourceOf(f: Find) {
  return state.finds!.sources[f.source];
}

function renderFindDetail() {
  const el = $("detail");
  const f = state.findSelected;
  if (!f || !state.session || !state.finds) {
    el.innerHTML = state.session ? `<div class="empty"><p>Read the area's articles, then select a thing from the list.</p></div>` : "";
    return;
  }
  const dd = state.decisions[findKey(f)];
  // A found item turned down leaves the find open: as if undecided.
  const notIt = dd?.kind === "rejected" ? dd.tags["not"] : undefined;
  const d = notIt ? undefined : dd;
  const it = d ? null : findItem(dd, f);
  const form = findForm(f);
  const st = findFactsState(f);
  const src = sourceOf(f);
  const keys = !mobile;
  const banner = d
    ? `<div class="banner ${d.kind === "created" ? "accepted" : "rejected"}">${
        d.kind === "rejected"
          ? "Not an item"
          : d.tags["how"] === "exists"
            ? `On Wikidata as ${wdLink(d.tags["wikidata"], d.tags["wikidata"])}`
            : `Created ${wdLink(d.tags["wikidata"], d.tags["wikidata"])}; link it under Link OSM to Wikidata`
      }${d.tags["how"] === "made" ? "" : ` · <a href="#" id="find-undo">Undo</a>`}</div>`
    : "";
  const carrying = it ? f.objects.filter((o) => o.tags["wikidata"] === it.qid) : [];
  const osmLine = (o: Feature) => `${link(osmUrl(o.osm), o.osm)} ${esc(featureName(o) || typeSummary(o))}`;
  const found = it
    ? `<div class="banner accepted">On Wikidata as ${wdLink(it.qid, it.label || it.qid)}${it.description ? ` · ${esc(it.description)}` : ""}</div>
      <div class="muted">Same name, ${esc(SORT_WORDS[f.sort] ?? "a thing")} on Wikidata too, and ${
        it.linked ? "the sentence links its article" : carrying.length ? "on an OSM object here" : "located here"
      }. Nothing to create.</div>
      ${
        carrying.length
          ? `<h3>Mapped</h3><ul class="members">${carrying.map((o) => `<li>${osmLine(o)}</li>`).join("")}</ul>`
          : linkable(f).length
            ? `<h3>On OSM without its item</h3><ul class="members">${linkable(f)
                .map((o) => `<li>${osmLine(o)}</li>`)
                .join("")}</ul><div class="muted">Offered under Link OSM to Wikidata. <a href="#" id="find-golink">Go there</a></div>`
            : `<div class="muted">No OSM object here has its name: map it with <code>wikidata=${esc(it.qid)}</code>.</div>`
      }`
    : "";
  const maybe = f.items.filter((c) => c.qid !== notIt);
  const exists = maybe.length
    ? `<h3>Is it on Wikidata already?</h3><ul class="members">${maybe
        .map(
          (c) =>
            `<li>${wdLink(c.qid, c.label || c.qid)} <span class="muted">${esc(c.description)} (${esc(c.qid)})${
              c.linked ? " · linked in the article" : ""
            }</span> ${d ? "" : `<button class="btn small" data-exists="${esc(c.qid)}">This is it</button>`}</li>`,
        )
        .join("")}</ul>`
    : "";
  const cat = f.category
    ? `<div class="nocoord-note">The Commons category ${link(
        `https://commons.wikimedia.org/wiki/Category:${encodeURIComponent(f.category.replace(/ /g, "_"))}`,
        f.category,
      )} may be it. Created from there (task 1) the item gets the category and its photos' coordinates. ${
        d ? "" : `<a href="#" id="find-cat">Go to the category</a>`
      }</div>`
    : "";
  const langs = Object.keys(form.labels);
  const fields = langs
    .map(
      (l) => `<div class="login-row"><label class="muted">${esc(l)}</label>
        <input type="text" data-flabel="${esc(l)}" value="${esc(form.labels[l] ?? "")}" placeholder="Label" ${d ? "disabled" : ""}/>
        <input type="text" data-fdesc="${esc(l)}" value="${esc(form.descs[l] ?? "")}" placeholder="Description (optional)" ${d ? "disabled" : ""}/></div>`,
    )
    .join("");
  const classes = f.classes
    .map(
      (c) =>
        `<button class="btn small${form.cls?.[0] === c.qid ? " primary" : ""}" data-fcls="${esc(c.qid)}" data-label="${esc(c.label)}" title="${esc(
          c.description,
        )}" ${d ? "disabled" : ""}>${esc(c.label || c.qid)} <span class="muted">${esc(c.qid)}</span></button>`,
    )
    .join(" ");
  const objects = f.objects.length
    ? `<ul class="members">${f.objects
        .map((o) => `<li>${link(osmUrl(o.osm), o.osm)} ${esc(featureName(o) || typeSummary(o))}</li>`)
        .join(
          "",
        )}</ul><div class="muted">Offered for linking under Link OSM to Wikidata once the item exists. Nothing from OSM goes into Wikidata.</div>`
    : `<div class="muted">No OSM object here has this name.</div>`;
  const ready = Object.values(form.labels).some((l) => l.trim()) && !!form.cls;
  const also = f.names.length ? `<div class="desc muted">Also: ${f.names.map(esc).join(" · ")}</div>` : "";
  const turnedDown = notIt
    ? `<div class="muted">You said ${wdLink(notIt, f.item?.label || notIt)} is not it · <a href="#" id="find-undo">Undo</a></div>`
    : "";
  const create = `<button class="btn primary" id="find-create" ${ready && !wdBusy ? "" : "disabled"}>Create on Wikidata${keys && !it ? " <kbd>L</kbd>" : ""}</button>`;
  el.innerHTML = `
    ${banner}
    <div class="item-head">
      <h2>${esc(f.name)}</h2>
      <div class="desc">${esc(f.kind)}${f.kind !== f.kind_en ? ` · ${esc(f.kind_en)}` : ""}${f.address ? ` · ${esc(f.address)}` : ""}</div>
      ${also}
      <blockquote class="find-quote">“${esc(f.quote)}” — ${link(src.url, sourceName(src))}</blockquote>
    </div>
    ${found}${turnedDown}${exists}${cat}
    ${it ? `<details class="find-other"><summary>It is something else: make a new item</summary>` : ""}
    <h3>New item</h3>
    ${fields}
    <div class="muted">Instance of: ${form.cls ? `<b>${esc(form.cls[1] || form.cls[0])}</b> (${esc(form.cls[0])})` : "pick one"}</div>
    <div class="class-picks">${classes}</div>
    ${d ? "" : `<div class="login-row"><input id="find-cls-search" type="search" placeholder="Search another class" /></div><div id="find-cls-hits" class="class-picks"></div>`}
    ${
      f.address
        ? `<label class="tagrow"><input type="checkbox" id="find-addr" ${form.address ? "checked" : ""} ${d ? "disabled" : ""}> <span>Street address (P6375): ${esc(f.address)}</span></label>`
        : ""
    }
    <div class="muted">Located in ${esc(state.session.area.name)} (P131) and its country. The class${f.address ? " and address" : ""} are referenced to the article like the facts.</div>
    ${f.facts.length ? `<h3>Facts from the text</h3><div class="facts">${factRowsHtml(st)}</div>` : ""}
    ${it ? `<div class="action-bar">${create}</div></details>` : `<h3>On OSM</h3>${objects}`}
    <div class="action-bar">
      ${d || it ? "" : create}
      ${it ? `<button class="btn" id="find-notit">Not this item${keys ? " <kbd>N</kbd>" : ""}</button>` : ""}
      ${d || it ? "" : `<button class="btn" id="find-reject">Not an item${keys ? " <kbd>N</kbd>" : ""}</button>`}
      <button class="btn" id="next-btn">${d ? "Next" : "Skip"}${keys ? " <kbd>S</kbd>" : ""}</button>
    </div>
    <p class="muted" id="qs-note">${wdAccountNote()}</p>`;
  bindLinks(el);
  bindFactRows(el, st);
  el.querySelectorAll<HTMLInputElement>("[data-flabel]").forEach((i) =>
    i.addEventListener("input", () => {
      form.labels[i.dataset.flabel!] = i.value;
      const b = el.querySelector<HTMLButtonElement>("#find-create");
      if (b) b.disabled = !(Object.values(form.labels).some((l) => l.trim()) && !!form.cls);
    }),
  );
  el.querySelectorAll<HTMLInputElement>("[data-fdesc]").forEach((i) =>
    i.addEventListener("input", () => (form.descs[i.dataset.fdesc!] = i.value)),
  );
  el.querySelectorAll<HTMLButtonElement>("[data-fcls]").forEach((b) =>
    b.addEventListener("click", () => {
      form.cls = [b.dataset.fcls!, b.dataset.label ?? ""];
      redrawKeepingScroll();
    }),
  );
  el.querySelector<HTMLInputElement>("#find-addr")?.addEventListener(
    "change",
    (e) => (form.address = (e.target as HTMLInputElement).checked),
  );
  let ticket = 0;
  el.querySelector<HTMLInputElement>("#find-cls-search")?.addEventListener("input", async (e) => {
    const text = (e.target as HTMLInputElement).value;
    const box = el.querySelector<HTMLElement>("#find-cls-hits")!;
    const mine = ++ticket;
    if (text.trim().length < 2) return void (box.innerHTML = "");
    const hits = await invoke<[string, string, string][]>("search_items", {
      text,
      lang: "en",
    }).catch(() => []);
    if (mine !== ticket) return;
    box.innerHTML = hits
      .map(
        ([q, l, dsc]) =>
          `<button class="btn small" data-hit="${esc(q)}" data-label="${esc(l)}" title="${esc(dsc)}">${esc(l || q)} <span class="muted">${esc(q)}</span></button>`,
      )
      .join(" ");
    box.querySelectorAll<HTMLButtonElement>("[data-hit]").forEach((b) =>
      b.addEventListener("click", () => {
        form.cls = [b.dataset.hit!, b.dataset.label ?? ""];
        if (!f.classes.some((c) => c.qid === b.dataset.hit))
          f.classes.push({
            qid: b.dataset.hit!,
            label: b.dataset.label ?? "",
            description: b.title,
            linked: false,
          });
        redrawKeepingScroll();
      }),
    );
  });
  el.querySelectorAll<HTMLButtonElement>("[data-exists]").forEach((b) =>
    b.addEventListener("click", () => decideFind(f, "exists", b.dataset.exists!)),
  );
  el.querySelector("#find-cat")?.addEventListener("click", (e) => {
    e.preventDefault();
    const n = state.session!.new_items.find((x) => x.category === f.category);
    if (!n) return;
    state.section = "create";
    const r = allRows().find((x) => x.kind === "new" && x.n.category === n.category);
    if (r) state.filter.create = rowState(r).state;
    renderList();
    selectRow({ kind: "new", n }, true);
  });
  el.querySelector("#find-create")?.addEventListener("click", () => createFind(f));
  el.querySelector("#find-reject")?.addEventListener("click", () => decideFind(f, "rejected"));
  el.querySelector("#find-notit")?.addEventListener("click", () => decideFind(f, "notit", f.item?.qid));
  el.querySelector("#find-golink")?.addEventListener("click", (e) => {
    e.preventDefault();
    const q = f.item?.qid;
    if (!q) return;
    state.section = "link";
    state.filter.link = "likely";
    renderList();
    selectRow({ kind: "findlink", f, q }, true);
  });
  el.querySelector("#next-btn")?.addEventListener("click", () => move(1));
  el.querySelector("#find-undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    decideFind(f, null);
  });
  el.querySelector("#wd-logout")?.addEventListener("click", async (e) => {
    e.preventDefault();
    await invoke("wikidata_logout");
    wdUser = null;
    redrawKeepingScroll();
  });
}

async function decideFind(f: Find, kind: "exists" | "rejected" | "notit" | null, q?: string) {
  const key = findKey(f);
  if (kind === null) {
    // A made item stays made: only "exists" and "not an item" are undone.
    if (state.decisions[key]?.tags["how"] === "made") return;
    await setDecision(key, null).catch((e) => toast(String(e), true));
    renderList();
    markSelected();
    renderDetail();
    return;
  }
  await decideAndAdvance(
    key,
    kind === "exists"
      ? {
          kind: "created",
          members: [],
          tags: { wikidata: q!, how: "exists" },
          at: 0,
        }
      : kind === "notit"
        ? { kind: "rejected", members: [], tags: { not: q! }, at: 0 }
        : { kind: "rejected", members: [], tags: {}, at: 0 },
  );
}

async function createFind(f: Find) {
  const finds = state.finds;
  const prior = state.decisions[findKey(f)];
  if (!finds || (prior && !(prior.kind === "rejected" && prior.tags["not"])) || wdBusy) return;
  const form = findForm(f);
  if (!form.cls || !Object.values(form.labels).some((l) => l.trim())) return;
  if (!(await wikidataUser()) && !(await wikidataLogin())) return;
  const st = findFactsState(f);
  const idx = factsToAdd(f.facts, st.on, st.picks, st.added);
  const item = {
    labels: form.labels,
    descriptions: form.descs,
    class: form.cls[0],
    area: state.session!.area.tags["wikidata"] ?? null,
    address: form.address && f.address ? [f.lang, f.address] : null,
    source: sourceOf(f),
    facts: idx.map((i) => ({ fact: f.facts[i], qid: st.picks[i] ?? null })),
  };
  wdBusy = f.key;
  redrawKeepingScroll();
  const before = state.rows.slice();
  try {
    const q = await invoke<string>("create_found", {
      item,
      sources: finds.sources,
      model: finds.model,
    });
    await setDecision(findKey(f), {
      kind: "created",
      members: [],
      tags: { wikidata: q, how: "made" },
      at: 0,
    });
    toast(`Created ${q}.${f.objects.length ? " Link it to OSM under Link OSM to Wikidata." : ""}`);
  } catch (e) {
    toast(String(e), true);
    if (/log in/i.test(String(e))) wdUser = undefined;
    wdBusy = null;
    redrawKeepingScroll();
    return;
  }
  wdBusy = null;
  renderList();
  advance(before, { kind: "find", f });
}

function renderFindLinkDetail() {
  const el = $("detail");
  const f = state.findSelected;
  const q = state.findLinkQ;
  if (!f || !q || !state.session) return;
  const d = state.decisions[q];
  const chosen = findObject.get(f.key) ?? 0;
  const keys = !mobile;
  const objs = linkable(f);
  const made = findMade(f) === q;
  el.innerHTML = `
    ${d ? `<div class="banner ${d.kind}">${DECIDED[d.kind] ?? ""}${d.kind === "exported" ? "" : ` · <a href="#" id="undo">Undo</a>`}</div>` : ""}
    <div class="item-head">
      <h2>${esc(made ? findForm(f).labels[f.lang] || f.name : f.item?.label || f.name)}</h2>
      <div class="desc">${wdLink(q, q)}, ${made ? "made from" : "named in"} ${link(sourceOf(f).url, sourceName(sourceOf(f)))}.</div>
    </div>
    <h3>${objs.length > 1 ? "Which OSM object is it?" : objs.length ? "OSM object" : "Not on OSM"}</h3>
    ${
      objs.length
        ? `<ul class="members">${objs
            .map(
              (
                o,
                i,
              ) => `<li><label><input type="radio" name="fobj" data-fobj="${i}" ${i === chosen ? "checked" : ""} ${d ? "disabled" : ""}>
                ${link(osmUrl(o.osm), o.osm)} ${esc(featureName(o) || typeSummary(o))}</label></li>`,
            )
            .join("")}</ul><div class="muted">Gets <code>wikidata=${esc(q)}</code>.</div>`
        : `<div class="muted">No OSM object here has its name. Map it with <code>wikidata=${esc(q)}</code>.</div>`
    }
    <div class="action-bar">
      ${!d && objs.length ? `<button class="btn primary" id="link-btn">Link${keys ? " <kbd>L</kbd>" : ""}</button>` : ""}
      ${d ? "" : `<button class="btn" id="reject-btn">Not this one${keys ? " <kbd>N</kbd>" : ""}</button>`}
      <button class="btn" id="next-btn">${d ? "Next" : "Skip"}${keys ? " <kbd>S</kbd>" : ""}</button>
    </div>`;
  bindLinks(el);
  el.querySelectorAll<HTMLInputElement>("[data-fobj]").forEach((r) =>
    r.addEventListener("change", () => {
      findObject.set(f.key, Number(r.dataset.fobj));
      refreshFindSelection();
    }),
  );
  bindActionBar(
    el,
    () => decideFindLink("accepted"),
    () => decideFindLink("rejected"),
  );
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    decideFindLink(null);
  });
}

async function decideFindLink(kind: "accepted" | "rejected" | null) {
  const f = state.findSelected;
  const q = state.findLinkQ;
  if (!f || !q) return;
  const d = state.decisions[q];
  const objs = linkable(f);
  if (kind && (d || (kind === "accepted" && !objs.length))) return;
  if (!kind && (!d || d.kind === "exported")) return;
  const o = objs[findObject.get(f.key) ?? 0];
  const before = state.rows.slice();
  try {
    await setDecision(
      q,
      kind === "accepted"
        ? { kind, members: [o.osm], tags: { wikidata: q }, at: 0 }
        : kind === "rejected"
          ? { kind, members: [], tags: {}, at: 0 }
          : null,
    );
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  if (kind) advance(before, { kind: "findlink", f, q });
  else selectRow({ kind: "findlink", f, q }, false);
}

// ---------------------------------------------------------------------------
// Task 4: Create items for house and vehicle types (§ 4.12)

interface TypeForm {
  labels: Record<string, string>;
  descs: Record<string, string>;
  cls: [string, string];
  parent: [string, string] | null;
  area: boolean;
}
const typeForms = new Map<string, TypeForm>();

function typeKey(ti: TypeItem) {
  return `type:${ti.key}=${ti.value}`;
}

function typeForm(ti: TypeItem): TypeForm {
  let f = typeForms.get(typeKey(ti));
  if (!f) {
    const s = state.session!;
    const lang = s.primary_lang;
    const house = ti.key === "building:design";
    const labels: Record<string, string> = {
      en: house ? `${ti.value} house type` : ti.value,
    };
    const descs: Record<string, string> = {
      en: house ? `house type in ${s.area.name}` : ti.class[1],
    };
    if (lang !== "en") {
      labels[lang] = ti.value;
      descs[lang] = "";
    }
    f = { labels, descs, cls: ti.class, parent: ti.parent, area: house };
    typeForms.set(typeKey(ti), f);
  }
  return f;
}

/** The link to offer for a type made into an item, until the analysis finds the item itself. */
function typeLinks(): TagSuggestion[] {
  const s = state.session;
  if (!s) return [];
  const have = new Set(s.tag_suggestions.map((t) => t.id));
  return (s.type_items ?? []).flatMap((ti): TagSuggestion[] => {
    const d = state.decisions[typeKey(ti)];
    if (d?.kind !== "created" || !ti.objects.length) return [];
    const id = `${ti.objects[0]}|${ti.link_key}|${ti.value}`;
    if (have.has(id)) return [];
    const q = d.tags["wikidata"];
    const kept = typeLinkCache.get(id);
    if (kept && kept.candidates[0].qid === q) return [kept];
    const t: TagSuggestion = {
      id,
      key: ti.link_key,
      primary: ti.objects[0],
      members: ti.objects,
      text: ti.value,
      source: "design",
      from_tag: ti.key,
      candidates: [
        {
          qid: q,
          label: typeForm(ti).labels.en || q,
          description: null,
          sitelinks: 0,
          born: null,
          died: null,
          human: false,
          score: 1,
          reasons: [`the item you made for ${ti.key}=${ti.value}`],
        },
      ],
      confident: true,
      linked: false,
    };
    typeLinkCache.set(id, t);
    return [t];
  });
}

/** The same row object across redraws: the list marks the selected row by it. */
const typeLinkCache = new Map<string, TagSuggestion>();

function typeRowHtml(ti: TypeItem, i: number) {
  const sel = state.mode === "type" && state.typeSelected === ti;
  const d = state.decisions[typeKey(ti)];
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "type", ti }).state]}"></i>
    <div class="main">
      <div class="title">${esc(ti.value)}</div>
      <div class="sub"><code>${esc(ti.key)}</code> · ${esc(ti.class[1])}</div>
      <div class="sub osm">${ti.objects.length} OSM object${ti.objects.length === 1 ? "" : "s"}${d?.kind === "created" ? ` · ${esc(d.tags["wikidata"])}` : ""}</div>
    </div>
  </li>`;
}

function selectType(ti: TypeItem, fit: boolean) {
  state.typeSelected = ti;
  markSelected();
  renderDetail();
  $("detail").scrollTop = 0;
  showDetailPane();
  refreshSelection();
  if (fit) {
    const b = new LngLatBounds();
    for (const r of ti.objects) {
      const f = state.session?.features[r];
      if (f) b.extend(f.center);
    }
    if (!b.isEmpty()) map.fitBounds(b, { padding: 80, maxZoom: 18, duration: 400 });
  }
}

function refreshTypeSelection() {
  const ti = state.typeSelected;
  src("sel")?.setData(empty);
  src("cands")?.setData({
    type: "FeatureCollection",
    features: (ti?.objects ?? []).flatMap((r) => {
      const f = state.session?.features[r];
      return f
        ? [
            {
              type: "Feature" as const,
              properties: { chosen: true, linked: false },
              geometry: geomToGeoJSON(f),
            },
          ]
        : [];
    }),
  });
}

/** A class search under the type form: picks P31 or P279. */
function bindClassSearch(el: HTMLElement, input: string, box: string, pick: (q: string, label: string) => void) {
  let ticket = 0;
  el.querySelector<HTMLInputElement>(input)?.addEventListener("input", async (e) => {
    const text = (e.target as HTMLInputElement).value;
    const hitsBox = el.querySelector<HTMLElement>(box)!;
    const mine = ++ticket;
    if (text.trim().length < 2) return void (hitsBox.innerHTML = "");
    const hits = await invoke<[string, string, string][]>("search_items", {
      text,
      lang: "en",
    }).catch(() => []);
    if (mine !== ticket) return;
    hitsBox.innerHTML = hits
      .map(
        ([q, l, dsc]) =>
          `<button class="btn small" data-hit="${esc(q)}" data-label="${esc(l)}" title="${esc(dsc)}">${esc(l || q)} <span class="muted">${esc(q)}</span></button>`,
      )
      .join(" ");
    hitsBox
      .querySelectorAll<HTMLButtonElement>("[data-hit]")
      .forEach((b) => b.addEventListener("click", () => pick(b.dataset.hit!, b.dataset.label ?? "")));
  });
}

function renderTypeDetail() {
  const el = $("detail");
  const ti = state.typeSelected;
  const s = state.session;
  if (!ti || !s) {
    el.innerHTML = s ? `<div class="empty"><p>Select a type from the list.</p></div>` : "";
    return;
  }
  const d = state.decisions[typeKey(ti)];
  const form = typeForm(ti);
  const house = ti.key === "building:design";
  const keys = !mobile;
  const ready = Object.values(form.labels).some((l) => l.trim());
  const fields = Object.keys(form.labels)
    .map(
      (l) => `<div class="login-row"><label class="muted">${esc(l)}</label>
        <input type="text" data-tlabel="${esc(l)}" value="${esc(form.labels[l] ?? "")}" placeholder="Label" ${d ? "disabled" : ""}/>
        <input type="text" data-tdesc="${esc(l)}" value="${esc(form.descs[l] ?? "")}" placeholder="Description" ${d ? "disabled" : ""}/></div>`,
    )
    .join("");
  const members = ti.objects
    .slice(0, 30)
    .map((r) => {
      const f = s.features[r];
      return `<li>${link(osmUrl(r), r)} ${f ? esc(featureName(f) || [f.tags["addr:street"], f.tags["addr:housenumber"]].filter(Boolean).join(" ") || typeSummary(f)) : ""}</li>`;
    })
    .join("");
  el.innerHTML = `
    ${
      d
        ? `<div class="banner ${d.kind === "created" ? "accepted" : "rejected"}">${
            d.kind === "created"
              ? `Created ${wdLink(d.tags["wikidata"], d.tags["wikidata"])}: <code>${esc(ti.link_key)}</code> is offered for its objects under Fill secondary wiki tags on OSM`
              : `Not an item · <a href="#" id="type-undo">Undo</a>`
          }</div>`
        : ""
    }
    <div class="item-head">
      <h2>${esc(ti.value)}</h2>
      <div class="desc"><code>${esc(ti.key)}=${esc(ti.value)}</code> on ${ti.objects.length} OSM object${ti.objects.length === 1 ? "" : "s"} here, and no Wikidata item for it${
        house ? " (none names the tag in P1282, and no object of this design carries one)" : ""
      }.</div>
    </div>
    <h3>New item</h3>
    ${fields}
    <div class="muted">Instance of (P31): <b>${esc(form.cls[1] || form.cls[0])}</b> (${esc(form.cls[0])})</div>
    ${d ? "" : `<div class="login-row"><input id="type-cls" type="search" placeholder="Another class for instance of" /></div><div id="type-cls-hits" class="class-picks"></div>`}
    ${
      house
        ? `<div class="muted">Subclass of (P279): ${form.parent ? `<b>${esc(form.parent[1] || form.parent[0])}</b> (${esc(form.parent[0])})` : "none"}</div>
           ${d ? "" : `<div class="login-row"><input id="type-parent" type="search" placeholder="A narrower class: house, apartment building…" /></div><div id="type-parent-hits" class="class-picks"></div>`}
           <div class="muted">OpenStreetMap tag (P1282): <code>${esc(ti.tag ?? "")}</code>, by which the app finds the item again.</div>
           <label class="tagrow"><input type="checkbox" id="type-area" ${form.area ? "checked" : ""} ${d ? "disabled" : ""}> <span>Located in ${esc(s.area.name)} (P131) and its country</span></label>`
        : ""
    }
    <div class="muted">Architects, dates and pictures are added on Wikidata from sources: nothing from OSM goes into Wikidata.</div>
    <h3>${ti.objects.length} OSM object${ti.objects.length === 1 ? "" : "s"} of this type</h3>
    <ul class="members">${members}${ti.objects.length > 30 ? `<li>… and ${ti.objects.length - 30} more</li>` : ""}</ul>
    <div class="muted">Once the item exists, each gets <code>${esc(ti.link_key)}</code> under Fill secondary wiki tags on OSM.</div>
    <div class="action-bar">
      ${d ? "" : `<button class="btn primary" id="type-create" ${ready && !wdBusy ? "" : "disabled"}>Create on Wikidata${keys ? " <kbd>L</kbd>" : ""}</button>`}
      ${d ? "" : `<button class="btn" id="type-reject">Not an item${keys ? " <kbd>N</kbd>" : ""}</button>`}
      <button class="btn" id="next-btn">${d ? "Next" : "Skip"}${keys ? " <kbd>S</kbd>" : ""}</button>
    </div>
    <p class="muted" id="qs-note">${wdAccountNote()}</p>`;
  bindLinks(el);
  el.querySelectorAll<HTMLInputElement>("[data-tlabel]").forEach((i) =>
    i.addEventListener("input", () => {
      form.labels[i.dataset.tlabel!] = i.value;
      const b = el.querySelector<HTMLButtonElement>("#type-create");
      if (b) b.disabled = !Object.values(form.labels).some((l) => l.trim());
    }),
  );
  el.querySelectorAll<HTMLInputElement>("[data-tdesc]").forEach((i) =>
    i.addEventListener("input", () => (form.descs[i.dataset.tdesc!] = i.value)),
  );
  el.querySelector<HTMLInputElement>("#type-area")?.addEventListener("change", (e) => (form.area = (e.target as HTMLInputElement).checked));
  bindClassSearch(el, "#type-cls", "#type-cls-hits", (q, l) => {
    form.cls = [q, l];
    redrawKeepingScroll();
  });
  bindClassSearch(el, "#type-parent", "#type-parent-hits", (q, l) => {
    form.parent = [q, l];
    redrawKeepingScroll();
  });
  el.querySelector("#type-create")?.addEventListener("click", () => createType(ti));
  el.querySelector("#type-reject")?.addEventListener("click", () =>
    decideAndAdvance(typeKey(ti), {
      kind: "rejected",
      members: [],
      tags: {},
      at: 0,
    }),
  );
  el.querySelector("#next-btn")?.addEventListener("click", () => move(1));
  el.querySelector("#type-undo")?.addEventListener("click", async (e) => {
    e.preventDefault();
    await setDecision(typeKey(ti), null).catch((x) => toast(String(x), true));
    renderList();
    markSelected();
    renderDetail();
  });
  el.querySelector("#wd-logout")?.addEventListener("click", async (e) => {
    e.preventDefault();
    await invoke("wikidata_logout");
    wdUser = null;
    redrawKeepingScroll();
  });
}

async function createType(ti: TypeItem) {
  if (state.decisions[typeKey(ti)] || wdBusy) return;
  const form = typeForm(ti);
  if (!Object.values(form.labels).some((l) => l.trim())) return;
  if (!(await wikidataUser()) && !(await wikidataLogin())) return;
  const s = state.session!;
  const item = {
    labels: form.labels,
    descriptions: form.descs,
    class: form.cls[0],
    parent: form.parent?.[0] ?? null,
    tag: ti.tag,
    area: form.area ? (s.area.tags["wikidata"] ?? null) : null,
  };
  wdBusy = typeKey(ti);
  redrawKeepingScroll();
  const before = state.rows.slice();
  try {
    const q = await invoke<string>("create_type", { item, value: ti.value });
    await setDecision(typeKey(ti), {
      kind: "created",
      members: [],
      tags: { wikidata: q },
      at: 0,
    });
    toast(
      `Created ${q}. Its ${ti.objects.length} object${ti.objects.length === 1 ? "" : "s"} get ${ti.link_key} under Fill secondary wiki tags on OSM.`,
    );
  } catch (e) {
    toast(String(e), true);
    if (/log in/i.test(String(e))) wdUser = undefined;
    wdBusy = null;
    redrawKeepingScroll();
    return;
  }
  wdBusy = null;
  renderList();
  advance(before, { kind: "type", ti });
}

// ---------------------------------------------------------------------------
// Task 7: Extend Wikidata from text (§ 4.10)

/** An item whose texts can be read: from the analysis, or made from a Commons category in task 1. */
interface FactTarget {
  qid: string;
  label: string;
  description: string | null;
  classes: string[];
  sitelinks: Record<string, string>;
  commons_category: string | null;
  image: string | null;
  coords: Coord[];
  heritage: boolean;
  it?: MatchItem;
  n?: NewItem;
}

interface FactsState {
  status: "reading" | "done" | "error";
  found?: FoundFacts;
  error?: string;
  on: Set<number>;
  picks: Record<number, string | null>;
  added: Set<number>;
}
/** By Q-id, for this session. */
const factsBy = new Map<string, FactsState>();
let factsNote = "";
let factsBusy = false;

listen<string>("facts-note", (e) => {
  factsNote = e.payload;
  if (!$("progress").hidden) $("progress-stage").textContent = e.payload;
  const el = document.getElementById("facts-note");
  if (el) el.textContent = factsNote;
});

/** The articles read: the area's language, then English. */
function factLangs(t: { sitelinks: Record<string, string> }) {
  return [...new Set([state.session!.primary_lang, "en"])].filter((l) => t.sitelinks[l]);
}

/** Task 7's rows: items with an article or a Commons text; people, works and events are left out. */
function factTargets(): FactTarget[] {
  const s = state.session;
  if (!s) return [];
  const out: FactTarget[] = s.items
    .filter((it) => it.status !== "excluded")
    .map((it) => ({
      qid: it.item.qid,
      label: itemLabel(it),
      description: it.item.description,
      classes: it.class_labels,
      sitelinks: it.item.sitelinks,
      commons_category: it.item.commons_category,
      image: it.item.image,
      coords: it.item.coords,
      heritage: it.item.heritage,
      it,
    }));
  const known = new Set(out.map((t) => t.qid));
  for (const n of s.new_items ?? []) {
    const q = state.decisions[newKey(n)]?.kind === "created" ? state.decisions[newKey(n)].tags["wikidata"] : null;
    if (!q || known.has(q)) continue;
    known.add(q);
    out.push({
      qid: q,
      label: n.label,
      description: null,
      classes: n.classes.map(([, l]) => l),
      sitelinks: {},
      commons_category: n.category,
      image: null,
      coords: [n.object_coord ?? n.coord],
      heritage: false,
      n,
    });
  }
  return out.filter((t) => factLangs(t).length || t.commons_category || t.image);
}

function factKey(t: FactTarget) {
  return `facts:${t.qid}`;
}

function factRequest(t: FactTarget) {
  return {
    qid: t.qid,
    label: t.label,
    description: t.description,
    classes: t.classes,
    sitelinks: t.sitelinks,
    langs: factLangs(t),
    commons_category: t.commons_category,
    image: t.image,
  };
}

/** What an item has on Wikidata now, by Q-id: shown before reading, beside its OSM object's tags. */
const factNow = new Map<string, { status: "loading" | "done" | "error"; now?: ItemNow; error?: string }>();

function loadFactNow(t: FactTarget) {
  if (factNow.has(t.qid)) return;
  factNow.set(t.qid, { status: "loading" });
  invoke<ItemNow>("fact_current", { qid: t.qid, lang: state.session?.primary_lang ?? "en" })
    .then((now) => factNow.set(t.qid, { status: "done", now }))
    .catch((e) => factNow.set(t.qid, { status: "error", error: String(e) }))
    .finally(() => {
      if (state.mode === "facts" && state.factSelected?.qid === t.qid) redrawKeepingScroll();
    });
}

/** OSM tags that say most about a thing: shown first. */
const KEY_TAGS = [
  "name",
  "start_date",
  "architect",
  "architect:wikidata",
  "building",
  "building:levels",
  "height",
  "building:architecture",
  "building:material",
  "historic",
  "heritage",
  "denomination",
  "artist_name",
  "subject:wikidata",
  "wikidata",
  "wikipedia",
  "wikimedia_commons",
];

/** The item's OSM objects: linked by the analysis, or the category's object. */
function factObjects(t: FactTarget): Feature[] {
  const s = state.session;
  if (!s) return [];
  const ids = t.it ? t.it.linked : t.n ? t.n.objects : [];
  return ids.map((id) => s.features[id]).filter((f): f is Feature => !!f);
}

/** What is there now: Wikidata's values of the properties read, and the OSM object's tags. */
function itemNowHtml(t: FactTarget) {
  const x = factNow.get(t.qid);
  const wd =
    !x || x.status === "loading"
      ? `<p class="muted">Loading Wikidata…</p>`
      : x.status === "error"
        ? `<p class="dlg-error">${esc(x.error ?? "")}</p>`
        : `<div class="muted">${x.now!.statements} statement${x.now!.statements === 1 ? "" : "s"} in all${
            x.now!.current.length ? "; of those a reading can add:" : "; none of those a reading can add."
          }</div>${
            x.now!.current.length
              ? `<table class="now-table">${x
                  .now!.current.map((c) => `<tr><th>${esc(c.label)}</th><td>${c.values.map(esc).join("<br>")}</td></tr>`)
                  .join("")}</table>`
              : ""
          }`;
  const objs = factObjects(t);
  const osm = objs.length
    ? objs
        .slice(0, 3)
        .map((o) => {
          const keys = Object.keys(o.tags).sort((a, b) => {
            const [ia, ib] = [KEY_TAGS.indexOf(a), KEY_TAGS.indexOf(b)];
            return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || a.localeCompare(b);
          });
          const row = (k: string) => `<tr><th>${esc(k)}</th><td>${esc(o.tags[k])}</td></tr>`;
          const main = keys.filter((k) => KEY_TAGS.includes(k));
          const rest = keys.filter((k) => !KEY_TAGS.includes(k));
          return `<div>${link(osmUrl(o.osm), o.osm)}</div><table class="now-table">${main.map(row).join("")}</table>${
            rest.length
              ? `<details><summary class="muted">${rest.length} more tag${rest.length === 1 ? "" : "s"}</summary><table class="now-table">${rest
                  .map(row)
                  .join("")}</table></details>`
              : ""
          }`;
        })
        .join("")
    : `<p class="muted">No OSM object linked to it here.</p>`;
  return `<div class="now-cols"><div><h4>Wikidata</h4>${wd}</div><div><h4>OSM</h4>${osm}</div></div>`;
}

/** The texts an item's facts would be read from, by Q-id: shown before anything is sent to the model. */
const factTexts = new Map<string, { status: "loading" | "done" | "error"; texts: SourceText[]; error?: string }>();

function loadFactTexts(t: FactTarget) {
  if (factTexts.has(t.qid)) return;
  factTexts.set(t.qid, { status: "loading", texts: [] });
  invoke<SourceText[]>("fact_texts", { req: factRequest(t) })
    .then((texts) => factTexts.set(t.qid, { status: "done", texts }))
    .catch((e) => factTexts.set(t.qid, { status: "error", texts: [], error: String(e) }))
    .finally(() => {
      if (state.mode === "facts" && state.factSelected?.qid === t.qid) redrawKeepingScroll();
    });
}

/** The texts, each folded under its name and size; the first open until the model has read them. */
function factTextsHtml(t: FactTarget, read: boolean) {
  const x = factTexts.get(t.qid);
  if (!x || x.status === "loading") return `<p class="muted">Loading the texts…</p>`;
  if (x.status === "error") return `<p class="dlg-error">${esc(x.error ?? "")}</p>`;
  const texts = x.texts.filter((s) => s.text.trim());
  if (!texts.length) return `<p class="muted">The article and Commons pages have no text to read.</p>`;
  const chars = texts.reduce((n, s) => n + s.text.length, 0);
  const words = (s: string) => s.split(/\s+/).filter(Boolean).length;
  const empty = x.texts.length - texts.length;
  return `<p class="muted">${texts.length} text${texts.length === 1 ? "" : "s"}, ${chars.toLocaleString()} characters (about ${Math.ceil(
    chars / 4,
  ).toLocaleString()} tokens)${empty ? `; ${empty} empty` : ""}${chars < 400 ? ". Little to read: a model will find little in it." : ""}</p>
    ${texts
      .map(
        (s, i) => `<details class="source-text" ${i === 0 && !read ? "open" : ""}>
          <summary>${esc(sourceName(s))} <span class="muted">· ${words(s.text).toLocaleString()} words</span> · ${link(s.url, "open")}</summary>
          <div class="source-body">${esc(s.text)}</div></details>`,
      )
      .join("")}`;
}

function sourceName(s: { site: string; lang: string; title: string }) {
  return s.site === "commonswiki" ? `Commons: ${s.title}` : `${s.lang}: ${s.title}`;
}

function factRowHtml(t: FactTarget, i: number) {
  const sel = state.mode === "facts" && state.factSelected?.qid === t.qid;
  const langs = factLangs(t);
  // Commons only: the category's title, which often names what the label (an address) does not.
  const what = [
    ...langs.map((l) => `${l} article`),
    ...(t.commons_category ? [langs.length ? "Commons" : `Commons: ${t.commons_category}`] : []),
  ].join(", ");
  const d = state.decisions[factKey(t)];
  const added = d?.kind === "created" ? Object.keys(d.tags).length : 0;
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "facts", t }).state]}"></i>
    <div class="main">
      <div class="title">${esc(t.label)}${t.heritage ? ` <span class="badge">heritage</span>` : ""}${t.n ? ` <span class="badge">new</span>` : ""}</div>
      <div class="sub">${esc(t.classes.slice(0, 2).join(", ") || t.description || "")}</div>
      <div class="sub osm">${added ? `${added} propert${added === 1 ? "y" : "ies"} added` : esc(what)}</div>
    </div>
  </li>`;
}

function selectFacts(t: FactTarget, fit: boolean) {
  state.factSelected = t;
  markSelected();
  renderDetail();
  $("detail").scrollTop = 0;
  showDetailPane();
  refreshSelection();
  if (fit && t.coords.length) {
    const b = new LngLatBounds();
    t.coords.forEach((c) => b.extend(c));
    map.fitBounds(b, { padding: 80, maxZoom: 17, duration: 400 });
  }
}

function refreshFactSelection() {
  const t = state.factSelected;
  src("cands")?.setData(empty);
  src("sel")?.setData({
    type: "FeatureCollection",
    features: (t?.coords ?? []).map((c) => ({
      type: "Feature" as const,
      properties: {},
      geometry: { type: "Point" as const, coordinates: c },
    })),
  });
}

function factRowsHtml(st: FactsState): string {
  const f = st.found!;
  return f.facts
    .map((x, i) => {
      const pick = st.picks[i] ?? null;
      const present = factPresent(x, pick);
      const added = st.added.has(i);
      const src = f.sources[x.source];
      const value =
        x.kind === "item"
          ? `<select data-factpick="${i}" ${added ? "disabled" : ""}><option value="">${
              x.candidates.length ? "Pick the item…" : "No item found"
            }</option>${x.candidates
              .map(
                (c) =>
                  `<option value="${esc(c.qid)}" ${c.qid === pick ? "selected" : ""}>${esc(c.label || c.qid)}${
                    c.description ? ` — ${esc(c.description)}` : ""
                  } (${esc(c.qid)})${c.linked ? " · linked in the article" : ""}</option>`,
              )
              .join("")}</select>${pick ? ` ${wdLink(pick, "open")}` : ""}
              <div class="tagnote">The text says <b>${esc(x.value)}</b></div>`
          : `<code>${esc(x.display)}</code>`;
      const quals = x.qualifiers.length ? `<div class="tagnote">${x.qualifiers.map((q) => esc(q.display)).join(" · ")}</div>` : "";
      const note = added
        ? `<div class="tagnote fact-added">Added to Wikidata</div>`
        : present
          ? `<div class="tagnote">Already on Wikidata</div>`
          : factConflict(x, pick)
            ? `<div class="tagnote">Wikidata has ${x.existing_display.map(esc).join(", ")}</div>`
            : x.existing_display.length && x.kind === "item"
              ? `<div class="tagnote">Wikidata also has ${x.existing_display.map(esc).join(", ")}</div>`
              : "";
      return `<div class="factrow${present || added ? " done" : ""}">
        <label><input type="checkbox" data-facton="${i}" ${st.on.has(i) && !present ? "checked" : ""} ${present || added ? "disabled" : ""}>
          <span class="k">${esc(x.label)}</span> <span class="pid">${esc(x.property)}</span></label>
        <div class="v">${value}</div>${quals}
        <blockquote>“${esc(x.quote)}” — ${link(src.url, sourceName(src))}</blockquote>${note}</div>`;
    })
    .join("");
}

function renderFactsDetail() {
  const el = $("detail");
  const t = state.factSelected;
  if (!t || !state.session) {
    el.innerHTML = state.session ? `<div class="empty"><p>Select an item from the list or the map.</p></div>` : "";
    return;
  }
  const d = state.decisions[factKey(t)];
  const st = factsBy.get(t.qid);
  const langs = factLangs(t);
  loadFactTexts(t);
  loadFactNow(t);
  const what = [
    ...langs.map((l) => `the ${l} article`),
    ...(t.commons_category ? ["the Commons category"] : []),
    ...(t.image ? ["the image's description"] : []),
  ];
  const links = [
    link(`https://www.wikidata.org/wiki/${t.qid}`, t.qid),
    ...langs.map((l) =>
      link(`https://${l}.wikipedia.org/wiki/${encodeURIComponent(t.sitelinks[l].replace(/ /g, "_"))}`, `${l}: ${t.sitelinks[l]}`),
    ),
    ...(t.commons_category
      ? [link(`https://commons.wikimedia.org/wiki/Category:${encodeURIComponent(t.commons_category.replace(/ /g, "_"))}`, "Commons")]
      : []),
  ];
  const img = t.image
    ? `<img class="thumb" loading="lazy" src="https://commons.wikimedia.org/wiki/Special:FilePath/${encodeURIComponent(t.image)}?width=360" alt="">`
    : "";
  const banner = d
    ? `<div class="banner ${d.kind === "created" ? "accepted" : "rejected"}">${
        d.kind === "created"
          ? `Extended: ${Object.entries(d.tags)
              .map(([p, v]) => `${esc(p)} ${esc(v)}`)
              .join(", ")}`
          : "Nothing to add"
      } · <a href="#" id="facts-undo">Undo</a></div>`
    : "";
  let body: string;
  let n = 0;
  if (!st) {
    body = `<p class="muted">Reads ${what.join(", ")} with an OpenAI model, which proposes Wikidata statements: when it was built,
      who designed or made it, its style, material, size, former names and the like. Each comes with the sentence it is from;
      nothing is added until you tick it.</p>
      <div class="facts-actions"><button class="btn primary" id="facts-read">Read with OpenAI <kbd>R</kbd></button>
      <a href="#" id="facts-key">OpenAI key…</a></div>`;
  } else if (st.status === "reading") {
    body = `<p class="muted" id="facts-note">${esc(factsNote || "Reading…")}</p>`;
  } else if (st.status === "error") {
    body = `<p class="dlg-error">${esc(st.error ?? "")}</p>
      <div class="facts-actions"><button class="btn" id="facts-read">Try again</button> <a href="#" id="facts-key">OpenAI key…</a></div>`;
  } else {
    const f = st.found!;
    n = factsToAdd(f.facts, st.on, st.picks, st.added).length;
    const dropped = f.dropped.length
      ? `<details class="facts-dropped"><summary>${f.dropped.length} more left out</summary><ul>${f.dropped
          .map((x) => `<li>${esc(x.property)} ${esc(x.value)}: ${esc(x.why)}</li>`)
          .join("")}</ul></details>`
      : "";
    body = `<p class="muted">Read by ${esc(f.model)} from ${f.sources.map((s) => link(s.url, sourceName(s))).join(", ")}.
        Check each against its quote. Added ones are referenced as imported from that Wikimedia project (P143), with the revision
        read (P4656) and today's date. <a href="#" id="facts-read">Read again</a></p>
      ${factRowsHtml(st) || `<p class="muted">The model found nothing to add.</p>`}${dropped}
      <p class="muted" id="qs-note">${wdUser ? `Added in one edit as <b>${esc(wdUser)}</b> on Wikidata` : wdUser === null ? "You will be asked to log in to Wikidata." : ""}</p>`;
  }
  const keys = !mobile;
  el.innerHTML = `
    ${banner}
    <div class="item-head">
      ${img}
      <h2>${esc(t.label)}</h2>
      <div class="desc">${esc(t.description ?? "")}</div>
      <div class="classes">${t.classes.map((c) => `<span class="chip">${esc(c)}</span>`).join("")}
        ${t.heritage ? `<span class="chip heritage">heritage</span>` : ""}</div>
      <div class="links">${links.join(" · ")}</div>
    </div>
    <h3>What is there now</h3>
    ${itemNowHtml(t)}
    <h3>The texts</h3>
    <div class="source-texts">${factTextsHtml(t, st?.status === "done")}</div>
    <h3>Facts for Wikidata</h3>
    <div class="facts">${body}</div>
    <div class="action-bar">
      ${
        st?.status === "done"
          ? `<button class="btn primary" id="facts-add" ${n && !factsBusy ? "" : "disabled"}>${
              factsBusy ? "Adding…" : `Add ${n} statement${n === 1 ? "" : "s"}`
            }${keys ? " <kbd>L</kbd>" : ""}</button>`
          : ""
      }
      ${d ? "" : `<button class="btn" id="facts-none">Nothing to add${keys ? " <kbd>N</kbd>" : ""}</button>`}
      <button class="btn" id="next-btn">${d ? "Next" : "Skip"}${keys ? " <kbd>S</kbd>" : ""}</button>
    </div>`;
  el.querySelectorAll<HTMLAnchorElement>("a[data-url]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(a.dataset.url!);
    }),
  );
  el.querySelector("#facts-read")?.addEventListener("click", (e) => {
    e.preventDefault();
    readFacts(t);
  });
  el.querySelector("#facts-key")?.addEventListener("click", (e) => {
    e.preventDefault();
    openaiDialog();
  });
  el.querySelector("#facts-add")?.addEventListener("click", () => addFacts(t));
  el.querySelector("#facts-none")?.addEventListener("click", () => nothingToAdd(t));
  el.querySelector("#next-btn")?.addEventListener("click", () => move(1));
  el.querySelector("#facts-undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    undoFacts(t);
  });
  if (st) bindFactRows(el, st);
}

/** Ticking a fact or picking its item draws the detail again. */
function bindFactRows(el: HTMLElement, st: FactsState) {
  el.querySelectorAll<HTMLInputElement>("[data-facton]").forEach((cb) =>
    cb.addEventListener("change", () => {
      const i = Number(cb.dataset.facton);
      if (cb.checked) st.on.add(i);
      else st.on.delete(i);
      redrawKeepingScroll();
    }),
  );
  el.querySelectorAll<HTMLSelectElement>("[data-factpick]").forEach((sel) =>
    sel.addEventListener("change", () => {
      st.picks[Number(sel.dataset.factpick)] = sel.value || null;
      redrawKeepingScroll();
    }),
  );
}

function redrawKeepingScroll() {
  const top = $("detail").scrollTop;
  renderDetail();
  $("detail").scrollTop = top;
}

function factsShown(qid: string) {
  return state.mode === "facts" && state.factSelected?.qid === qid;
}

async function readFacts(t: FactTarget) {
  const info = await invoke<{ key: boolean }>("openai_info");
  if (!info.key && !(await openaiDialog())) return;
  factsNote = "";
  factsBy.set(t.qid, {
    status: "reading",
    on: new Set(),
    picks: {},
    added: new Set(),
  });
  if (factsShown(t.qid)) redrawKeepingScroll();
  wikidataUser();
  try {
    const found = await invoke<FoundFacts>("read_facts", {
      req: factRequest(t),
    });
    const picks: Record<number, string | null> = {};
    found.facts.forEach((f, i) => (picks[i] = defaultPick(f)));
    factsBy.set(t.qid, {
      status: "done",
      found,
      on: new Set(),
      picks,
      added: new Set(),
    });
  } catch (e) {
    factsBy.set(t.qid, {
      status: "error",
      error: String(e),
      on: new Set(),
      picks: {},
      added: new Set(),
    });
  }
  if (factsShown(t.qid)) redrawKeepingScroll();
}

async function addFacts(t: FactTarget) {
  const st = factsBy.get(t.qid);
  if (!st?.found || factsBusy) return;
  const idx = factsToAdd(st.found.facts, st.on, st.picks, st.added);
  if (!idx.length) return;
  if (!(await wikidataUser()) && !(await wikidataLogin())) return;
  factsBusy = true;
  redrawKeepingScroll();
  const before = state.rows.slice();
  try {
    const chosen = idx.map((i) => ({
      fact: st.found!.facts[i],
      qid: st.picks[i] ?? null,
    }));
    const n = await invoke<number>("add_facts", {
      qid: t.qid,
      chosen,
      sources: st.found.sources,
      model: st.found.model,
    });
    idx.forEach((i) => st.added.add(i));
    const prev = state.decisions[factKey(t)];
    await setDecision(factKey(t), {
      kind: "created",
      members: [],
      tags: addedSummary(prev?.kind === "created" ? prev.tags : {}, chosen),
      at: 0,
    });
    toast(`Added ${n} statement${n === 1 ? "" : "s"} to ${t.qid}.`);
  } catch (e) {
    toast(String(e), true);
    if (/log in/i.test(String(e))) wdUser = undefined;
  } finally {
    factsBusy = false;
  }
  renderList();
  // More may be left to tick: stay unless everything offered is done.
  const left = factsToAdd(st.found.facts, new Set(st.found.facts.map((_, i) => i)), st.picks, st.added).length;
  if (left) {
    markSelected();
    redrawKeepingScroll();
  } else advance(before, { kind: "facts", t });
}

async function nothingToAdd(t: FactTarget) {
  await decideAndAdvance(factKey(t), {
    kind: "rejected",
    members: [],
    tags: {},
    at: 0,
  });
}

async function undoFacts(t: FactTarget) {
  try {
    await setDecision(factKey(t), null);
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  markSelected();
  renderDetail();
}

/** The OpenAI key and model. True once a key is kept. */
async function openaiDialog(): Promise<boolean> {
  const info = await invoke<{
    key: boolean;
    model: string;
    default_model: string;
  }>("openai_info");
  return new Promise((resolve) => {
    const dlg = $("report-dialog") as HTMLDialogElement;
    dlg.className = "";
    dlg.onclick = null;
    dlg.innerHTML = `
      <h2>OpenAI key</h2>
      <p>Facts for Wikidata are read from an item's articles by an OpenAI model, billed to your key. The texts go to OpenAI;
      nothing reaches Wikidata until you tick it. The key is kept in the Keychain.</p>
      <div class="login-row"><input id="oa-key" type="password" autocomplete="off" placeholder="${
        info.key ? "A key is kept; paste a new one to replace it" : "sk-…"
      }" /></div>
      <div class="login-row"><label class="muted" for="oa-model">Model</label>
        <input id="oa-model" type="text" list="oa-models" value="${esc(info.model)}" placeholder="${esc(info.default_model)}" />
        <datalist id="oa-models"></datalist></div>
      <p id="oa-model-note" class="muted"></p>
      <p id="dlg-status" class="muted"></p>
      <div class="dlg-actions">
        ${info.key ? `<button class="btn" id="oa-remove">Remove the key</button>` : ""}
        <button class="btn" id="close-dlg">Cancel</button>
        <button class="btn primary" id="oa-save">Save</button></div>`;
    let kept = info.key;
    const status = dlg.querySelector<HTMLElement>("#dlg-status")!;
    // The models this key may use: offered in the field, and a model it lacks is named.
    const modelInput = dlg.querySelector<HTMLInputElement>("#oa-model")!;
    const note = dlg.querySelector<HTMLElement>("#oa-model-note")!;
    let offered: string[] = [];
    const checkModel = () => {
      const m = modelInput.value.trim() || info.default_model;
      note.textContent =
        offered.length && !offered.includes(m)
          ? `This key is not offered ${m}: the newest mini model it has will be used instead.`
          : `Default: ${info.default_model}.`;
    };
    modelInput.addEventListener("input", checkModel);
    if (info.key)
      invoke<string[]>("openai_models")
        .then((ms) => {
          offered = ms;
          dlg.querySelector("#oa-models")!.innerHTML = ms.map((m) => `<option value="${esc(m)}"></option>`).join("");
          checkModel();
        })
        .catch(() => {});
    dlg.querySelector("#oa-save")!.addEventListener("click", async () => {
      const key = dlg.querySelector<HTMLInputElement>("#oa-key")!.value.trim();
      // The default is not stored: a later version's default then applies.
      const typed = modelInput.value.trim();
      const model = typed === info.default_model ? "" : typed;
      if (!key && !info.key) {
        status.textContent = "Paste the key.";
        status.className = "dlg-error";
        return;
      }
      try {
        await invoke("openai_set", { key: key || null, model });
        kept = true;
        dlg.close();
      } catch (e) {
        status.textContent = String(e);
        status.className = "dlg-error";
      }
    });
    dlg.querySelector("#oa-remove")?.addEventListener("click", async () => {
      await invoke("openai_set", {
        key: "",
        model: dlg.querySelector<HTMLInputElement>("#oa-model")!.value.trim(),
      });
      kept = false;
      dlg.close();
    });
    dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
    dlg.addEventListener("close", () => resolve(kept), { once: true });
    dlg.showModal();
  });
}

$("openai-btn").addEventListener("click", () => openaiDialog());

// ---------------------------------------------------------------------------
// Decisions

async function setDecision(qid: string, decision: Decision | null) {
  await invoke("set_decision", { qid, decision });
  if (decision) state.decisions[qid] = decision;
  else delete state.decisions[qid];
}

/// After a decision, step to the next item of the list as it was before.
async function decideAndAdvance(qid: string, decision: Decision | null) {
  const before = state.rows.slice();
  const cur = selectedRow();
  try {
    await setDecision(qid, decision);
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  advance(before, cur);
}

/// Adds the ticked tags to the objects that already carry this item's wikidata.
function enrich() {
  const it = state.selected;
  if (!it || it.status !== "linked") return;
  const tags: Record<string, string> = {};
  for (const [k, v] of Object.entries(tagChoices(it))) if (v.on && missingOf(it).includes(k)) tags[k] = v.value;
  if (!Object.keys(tags).length) return;
  // Tags saved earlier in this session stay in the decision, so they do not
  // count as missing again; the save finds them on the object and skips them.
  const before = state.decisions[it.item.qid];
  const kept = before?.kind === "exported" ? before.tags : {};
  decideAndAdvance(it.item.qid, {
    kind: "accepted",
    members: keptMembers(it.item.qid, it.targets),
    tags: { ...kept, ...tags },
    at: 0,
  });
}

function accept(i: number) {
  const it = state.selected;
  if (!it) return;
  if (it.status === "linked") return enrich();
  const c = it.candidates[i];
  if (!c) return;
  const tags: Record<string, string> = {};
  for (const [k, v] of Object.entries(tagChoices(it))) if (v.on) tags[k] = v.value;
  // The office on the building now: it moves to operator:wikidata, the building's item takes wikidata.
  if (c.moves) {
    const ops = (tags["operator:wikidata"] ?? "").split(";").filter(Boolean);
    if (!ops.includes(c.moves)) tags["operator:wikidata"] = [c.moves, ...ops].join(";");
    tags["wikidata"] = it.item.qid;
  }
  decideAndAdvance(it.item.qid, {
    kind: "accepted",
    members: keptMembers(it.item.qid, c.members),
    tags,
    at: 0,
  });
}

function reject() {
  const it = state.selected;
  if (!it) return;
  decideAndAdvance(it.item.qid, {
    kind: "rejected",
    members: [],
    tags: {},
    at: 0,
  });
}

async function undo() {
  const it = state.selected;
  if (!it || !state.decisions[it.item.qid]) return;
  await setDecision(it.item.qid, null);
  renderList();
  updateExportButton();
  select(it, false);
}

async function loadInJosm(c: Candidate | undefined) {
  if (!c) return;
  try {
    await invoke("josm_load", { objects: c.members });
    toast("Loaded in JOSM");
  } catch (e) {
    toast(String(e), true);
  }
}

// ---------------------------------------------------------------------------
// Export

function pendingCount() {
  return Object.values(state.decisions).filter((d) => d.kind === "accepted").length;
}

function updateExportButton() {
  const n = pendingCount();
  const b = $("export-btn") as HTMLButtonElement;
  b.disabled = n === 0;
  b.textContent = n ? `Save ${n} change${n === 1 ? "" : "s"}…` : "Save…";
}

$("export-btn").addEventListener("click", () => openReview());

/** The comment typed in the review, kept when the review is reopened. */
let reviewComment = "";

async function openReview(notice?: string) {
  const r = await busy("Reading the current state from OSM", () => invoke<Review>("prepare_save"));
  if (r) showReview(r, notice);
}

function markExported() {
  for (const d of Object.values(state.decisions)) if (d.kind === "accepted") d.kind = "exported";
  updateExportButton();
  renderList();
}

/** Every changed object with all its tags before and after. */
function changeTable(c: Change) {
  const keys = [...new Set([...Object.keys(c.before), ...Object.keys(c.after)])].sort();
  const label = (q: string) => state.session?.items.find((i) => i.item.qid === q)?.item.label ?? state.session?.entity_labels[q] ?? "";
  const sources = c.sources
    .map((q) => (/^Q\d+$/.test(q) ? `${link(`https://www.wikidata.org/wiki/${q}`, q)} ${esc(label(q))}` : esc(q)))
    .join(", ");
  const rows = keys
    .map((k) => {
      const b = c.before[k];
      const a = c.after[k];
      const cls = b === undefined ? "added" : a === undefined ? "removed" : a !== b ? "changed" : "";
      return `<tr class="${cls}"><td>${esc(k)}</td><td>${b === undefined ? "" : esc(b)}</td><td>${a === undefined ? "" : esc(a)}</td></tr>`;
    })
    .join("");
  return `<section class="chg">
    <h4>${link(osmUrl(c.osm), c.osm)} v${c.version}${c.before.name ? ` · ${esc(c.before.name)}` : ""}<span class="muted"> · ${sources}</span></h4>
    <table class="tagdiff"><tr><th>Key</th><th>Before</th><th>After</th></tr>${rows}</table>
  </section>`;
}

function showReview(r: Review, notice?: string) {
  const dlg = $("report-dialog") as HTMLDialogElement;
  const rows = (xs: Skipped[]) =>
    xs.map((x) => `<li><code>${esc(x.qid)}</code> ${link(osmUrl(x.osm), x.osm)}: ${esc(x.reason)}</li>`).join("");
  const added = r.changes.reduce((n, c) => n + Object.keys(c.after).filter((k) => !(k in c.before)).length, 0);
  dlg.className = "review";
  dlg.innerHTML = `
    <h2>Review: ${r.changes.length} objects, ${added} tags added</h2>
    ${notice ? `<p class="dlg-error">${esc(notice)}</p>` : ""}
    <div class="modes" id="review-tabs">
      <button class="mode on" data-tab="table">Diff (before vs. after)</button>
      <button class="mode" data-tab="xml">Upload XML</button>
    </div>
    <div class="review-body" id="review-table">
      ${r.changes.map(changeTable).join("")}
      ${r.skipped.length ? `<h3>Skipped</h3><ul>${rows(r.skipped)}</ul>` : ""}
      ${r.kept.length ? `<h3>Existing values kept</h3><ul>${rows(r.kept)}</ul>` : ""}
    </div>
    <div class="review-body" id="review-xml" hidden>
      <h3>Changeset</h3><pre id="xml-changeset"></pre>
      <h3>osmChange <span class="muted">(changeset="0" becomes the number of the changeset opened above)</span></h3>
      <pre id="xml-osc"></pre>
    </div>
    <h3>Changeset comment</h3>
    <textarea id="cs-comment" rows="2" placeholder="Required for the upload"></textarea>
    <div class="upload-row">
      <label>Upload to <select id="cs-server">${r.servers
        .map((s) => `<option value="${s.key}"${s.key === r.server ? " selected" : ""}>${esc(s.label)}</option>`)
        .join("")}</select></label>
      <span id="osm-user" class="muted"></span>
    </div>
    <div class="login-row" id="login-row" hidden>
      <input id="login-code" type="text" placeholder="Paste the code OSM shows after you log in" />
      <button class="btn" id="login-done">Done</button>
    </div>
    <p id="dlg-status" class="muted"></p>
    <div class="dlg-actions">
      <button class="btn" id="close-dlg">Cancel</button>
      <button class="btn" id="save-josm">${mobile ? "Share JOSM file…" : "Save for JOSM…"}</button>
      <button class="btn primary" id="upload-osm" disabled>Upload to OSM</button>
    </div>`;
  const q = <T extends HTMLElement>(sel: string) => dlg.querySelector(sel) as T;
  const comment = q<HTMLTextAreaElement>("#cs-comment");
  const server = q<HTMLSelectElement>("#cs-server");
  const status = q<HTMLElement>("#dlg-status");
  const uploadBtn = q<HTMLButtonElement>("#upload-osm");
  comment.value = reviewComment;
  let user: string | null = null;

  const setStatus = (msg: string, error = false) => {
    status.textContent = msg;
    status.className = error ? "dlg-error" : "muted";
  };
  const refreshButtons = () => {
    uploadBtn.disabled = !user || !comment.value.trim();
    const test = r.servers.find((s) => s.key === server.value)?.test;
    uploadBtn.textContent = test ? "Upload copies to the test server" : "Upload to OSM";
  };
  const refreshXml = async () => {
    try {
      const x = await invoke<UploadXml>("upload_xml", {
        comment: comment.value,
        server: server.value,
      });
      q("#xml-changeset").textContent = x.changeset;
      q("#xml-osc").textContent = x.osmchange;
    } catch (e) {
      setStatus(String(e), true);
    }
  };
  const refreshUser = async () => {
    const who = q<HTMLElement>("#osm-user");
    who.textContent = "checking login…";
    user = await invoke<string | null>("osm_user", {
      server: server.value,
    }).catch(() => null);
    who.innerHTML = user ? `as <b>${esc(user)}</b> · <a href="#" id="logout">log out</a>` : `<a href="#" id="login">Log in…</a>`;
    who.querySelector("#logout")?.addEventListener("click", async (e) => {
      e.preventDefault();
      await invoke("osm_logout", { server: server.value });
      refreshUser();
    });
    who.querySelector("#login")?.addEventListener("click", async (e) => {
      e.preventDefault();
      try {
        const url = await invoke<string>("osm_login_url", {
          server: server.value,
        });
        await openUrl(url);
        q("#login-row").hidden = false;
        q<HTMLInputElement>("#login-code").focus();
      } catch (err) {
        setStatus(String(err), true);
      }
    });
    refreshButtons();
  };

  q("#review-tabs").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-tab]");
    if (!b) return;
    q("#review-tabs").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    q("#review-table").hidden = b.dataset.tab !== "table";
    q("#review-xml").hidden = b.dataset.tab !== "xml";
  });
  dlg.onclick = (e) => {
    const a = (e.target as HTMLElement).closest<HTMLAnchorElement>("a[data-url]");
    if (a) {
      e.preventDefault();
      openUrl(a.dataset.url!);
    }
  };
  comment.addEventListener("input", () => {
    reviewComment = comment.value;
    refreshButtons();
    refreshXml();
  });
  server.addEventListener("change", () => {
    invoke("set_upload_server", { server: server.value });
    q("#login-row").hidden = true;
    refreshXml();
    refreshUser();
  });
  q("#login-done").addEventListener("click", async () => {
    const code = q<HTMLInputElement>("#login-code").value.trim();
    if (!code) return;
    setStatus("Logging in…");
    try {
      user = await invoke<string>("osm_login_code", {
        server: server.value,
        code,
      });
      q("#login-row").hidden = true;
      setStatus("");
      refreshUser();
    } catch (e) {
      setStatus(String(e), true);
    }
  });
  q("#close-dlg").addEventListener("click", () => dlg.close());
  q("#save-josm").addEventListener("click", async () => {
    const area = state.session?.area.name ?? "osm";
    const date = new Date().toISOString().slice(0, 10);
    const name = `${area.replace(/[^\p{L}\p{N}]+/gu, "-")}-wikidata-${date}.osm`;
    if (mobile) return shareJosm(name, setStatus);
    const path = await saveDialog({
      defaultPath: name,
      filters: [{ name: "JOSM file", extensions: ["osm"] }],
    });
    if (!path) return;
    try {
      const rep = await invoke<ExportReport>("save_josm", { path });
      markExported();
      showSaved(rep);
    } catch (e) {
      setStatus(String(e), true);
    }
  });
  uploadBtn.addEventListener("click", async () => {
    dlg.querySelectorAll<HTMLButtonElement>(".dlg-actions button").forEach((b) => (b.disabled = true));
    setStatus("Uploading…");
    try {
      const res = await invoke<UploadResult>("upload", {
        comment: comment.value,
        server: server.value,
      });
      if (!res.test) {
        markExported();
        reviewComment = "";
      }
      showUploaded(res);
    } catch (e) {
      const msg = String(e);
      if (msg.startsWith("Changed on OSM since the review")) {
        dlg.close();
        openReview(`${msg}. The review below shows the current state.`);
        return;
      }
      setStatus(msg, true);
      dlg.querySelectorAll<HTMLButtonElement>(".dlg-actions button").forEach((b) => (b.disabled = false));
      refreshButtons();
    }
  });

  refreshXml();
  refreshUser();
  if (!dlg.open) dlg.showModal();
}

/** iPhone and iPad: the JOSM file goes to the Share sheet (AirDrop, iCloud Drive). */
async function shareJosm(name: string, setStatus: (msg: string, error?: boolean) => void) {
  try {
    const { xml, report } = await invoke<{ xml: string; report: ExportReport }>("josm_share", { name });
    const file = new File([xml], name, { type: "application/xml" });
    try {
      await navigator.share({ files: [file] });
    } catch (e) {
      if ((e as DOMException).name === "AbortError") return; // closed without sharing
      throw e;
    }
    await invoke("josm_shared");
    markExported();
    showSaved(report, true);
  } catch (e) {
    setStatus(String(e), true);
  }
}

function showSaved(r: ExportReport, shared = false) {
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "";
  dlg.innerHTML = `
    <h2>${shared ? "Shared for JOSM" : "Saved for JOSM"}</h2>
    <p><b>${r.modified}</b> objects changed in <code>${esc(r.path)}</code>.</p>
    <p id="dlg-status" class="muted"></p>
    <div class="dlg-actions">
      ${shared ? "" : `<button class="btn" id="josm-open">Open in JOSM</button>`}
      <button class="btn primary" id="close-dlg">Close</button>
    </div>`;
  dlg.querySelector("#josm-open")?.addEventListener("click", async () => {
    const st = dlg.querySelector("#dlg-status")!;
    try {
      await invoke("josm_open_file", { path: r.path });
      st.textContent = "Opened in JOSM";
    } catch (e) {
      st.textContent = String(e);
      st.className = "dlg-error";
    }
  });
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  if (!dlg.open) dlg.showModal();
}

// ---------------------------------------------------------------------------
// About

/** The company, as in the Heritage app's About box (Company in AboutView.swift). */
const COMPANY: [string, string][] = [
  ["Company", "Basilical e.U."],
  ["Proprietor", "Peter Kristof Velösy, BA MA MSc"],
  ["Registered seat", "Vienna, Austria"],
  ["Address", "Roschegasse 26/2/7, 1110 Vienna, Austria"],
  ["Commercial register", "Firmenbuch FN 632621 a"],
  ["Register court", "Handelsgericht Wien"],
];

/** Every source the app shows or writes from, under the licence that asks to be named. */
const CREDITS: [string, string, string][] = [
  ["OpenStreetMap", "Map data © OpenStreetMap contributors, ODbL", "https://www.openstreetmap.org/copyright"],
  ["Wikidata", "Items and their links, CC0", "https://www.wikidata.org"],
  ["Wikimedia Commons", "Images and categories, each under its own licence", "https://commons.wikimedia.org"],
  ["QLever", "Wikidata queries, University of Freiburg", "https://qlever.dev"],
  ["OpenFreeMap", "Basemap, with OpenMapTiles", "https://openfreemap.org"],
  ["MapLibre GL JS", "Map display, BSD licence", "https://maplibre.org"],
];

async function showAbout() {
  const a = await invoke<{
    version: string;
    build: string | null;
    icon: string | null;
  }>("about_info");
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "about";
  dlg.innerHTML = `
    <div class="about-head">
      <img src="${a.icon ?? iconUrl}" alt="" width="96" height="96" />
      <h2>Basilical Map Enricher</h2>
      <p class="muted">Version ${esc(a.version)}${a.build ? ` (${esc(a.build)})` : ""}</p>
      <p>Adds Wikidata, Wikipedia and Wikimedia Commons links to OpenStreetMap objects.</p>
      <p>© 2026 Basilical e.U. · ${link("https://basilical.com", "basilical.com")} · ${link("mailto:info@basilical.com", "info@basilical.com")}</p>
    </div>
    <h3>Legal</h3>
    <dl class="about-list">${COMPANY.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${esc(v)}</dd>`).join("")}</dl>
    <h3>Data and maps</h3>
    <dl class="about-list">${CREDITS.map(([k, v, u]) => `<dt>${link(u, k)}</dt><dd>${esc(v)}</dd>`).join("")}</dl>
    <p class="muted">Not affiliated with the OpenStreetMap Foundation or the Wikimedia Foundation.</p>
    <div class="dlg-actions"><button class="btn primary" id="close-dlg">Close</button></div>`;
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  // Replaces the review's handler, which stays on the shared dialog.
  dlg.onclick = (e) => {
    const el = (e.target as HTMLElement).closest<HTMLAnchorElement>("a[data-url]");
    if (el) {
      e.preventDefault();
      openUrl(el.dataset.url!);
    }
  };
  dlg.showModal();
}

$("about-btn").addEventListener("click", showAbout);

/** The decisions file could not be read: say so, and where it was kept. */
function showSetAside(path: string) {
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "";
  dlg.onclick = null;
  dlg.innerHTML = `
    <h2>Saved decisions could not be read</h2>
    <p>The app starts without them. Nothing was deleted: the file was kept as</p>
    <p><code>${esc(path)}</code></p>
    <div class="dlg-actions"><button class="btn primary" id="close-dlg">OK</button></div>`;
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  dlg.showModal();
}

// ---------------------------------------------------------------------------
// Setup and menu

/** The setup (extract, area, options) is shown until an area is analysed,
 * then only when asked for: on a phone it takes the whole screen. */
function showSetup(open: boolean) {
  document.body.classList.toggle("setup-open", open);
  map.resize();
}

$("area-btn").addEventListener("click", () => showSetup(!document.body.classList.contains("setup-open") || !state.session));

function closeMenu() {
  $("menu").hidden = true;
}

$("menu-btn").addEventListener("click", (e) => {
  e.stopPropagation();
  $("menu").hidden = !$("menu").hidden;
});
document.addEventListener("click", (e) => {
  if (!(e.target as HTMLElement).closest(".menu-wrap")) closeMenu();
});
$("menu").addEventListener("click", closeMenu);

// ---------------------------------------------------------------------------
// Rules

type NameExample = {
  kind: string;
  name: string;
  person?: string;
  surname?: boolean;
};
type NameLanguage = {
  code: string;
  name: string;
  examples?: NameExample[];
} & Record<string, unknown>;
const LANGUAGES = names.languages as NameLanguage[];

const rulesTable = (rows: [string, string][]) =>
  `<table class="rules-table">${rows.map(([rule, what]) => `<tr><th>${esc(rule)}</th><td>${what}</td></tr>`).join("")}</table>`;

/** A language's word lists and its examples, each with what is looked up. */
function languageRules(l: NameLanguage): string {
  const lists = WORD_LISTS.filter(([k]) => (l[k] as string[] | undefined)?.length).map(
    ([k, label]): [string, string] => [label, (l[k] as string[]).map(esc).join(", ")],
  );
  const looks = (e: NameExample) =>
    e.kind === "borrowed"
      ? "names a street: nothing"
      : e.kind === "former"
        ? `also compared as <b>${esc(e.person ?? "")}</b>`
      : e.person
        ? `<b>${esc(e.person)}</b>${e.surname ? " (surname)" : ""}`
        : "nothing";
  const examples = (l.examples ?? []).map((e): [string, string] => [esc(e.name), looks(e)]);
  return `${rulesTable(lists)}${examples.length ? `<h3>Examples: the name, and what is looked up</h3>${rulesTable(examples)}` : ""}`;
}

function showRules() {
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "rules";
  dlg.innerHTML = `
    <h2>Rules</h2>
    <div class="rules-body">${RULES.map(
      ([title, rows]) => `<h3>${esc(title)}</h3>${rulesTable(rows.map(([r, w]) => [esc(r), esc(w)]))}`,
    ).join("")}
      <h3>Names in each language</h3>
      ${rulesTable(NAME_METHOD.map(([r, w]) => [esc(r), esc(w)]))}
      <nav class="rules-langs">${LANGUAGES.map((l) => `<a href="#" data-lang="${l.code}">${esc(l.name)}</a>`).join("")}</nav>
      ${LANGUAGES.map((l) => `<h4 class="rules-lang" id="rules-${l.code}">${esc(l.name)}</h4>${languageRules(l)}`).join("")}
    </div>
    <div class="dlg-actions"><button class="btn primary" id="close-dlg">Close</button></div>`;
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  dlg.onclick = (e) => {
    const a = (e.target as HTMLElement).closest<HTMLAnchorElement>("a[data-lang]");
    if (a) {
      e.preventDefault();
      $(`rules-${a.dataset.lang}`).scrollIntoView({ behavior: "smooth" });
    }
  };
  dlg.showModal();
}

$("rules-btn").addEventListener("click", showRules);

function showUploaded(r: UploadResult) {
  const dlg = $("report-dialog") as HTMLDialogElement;
  dlg.className = "";
  dlg.innerHTML = `
    <h2>${r.test ? "Uploaded to the test server" : "Uploaded"}</h2>
    <p><b>${r.elements}</b> objects in changeset ${link(r.url, String(r.changeset))}.</p>
    ${r.test ? `<p class="muted">Copies on the test server; your decisions are still waiting to be saved.</p>` : ""}
    <div class="dlg-actions"><button class="btn primary" id="close-dlg">Close</button></div>`;
  dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
  if (!dlg.open) dlg.showModal();
}

// ---------------------------------------------------------------------------
// Keyboard

document.addEventListener("keydown", (e) => {
  const t = e.target as HTMLElement;
  if (t.closest("input, select, textarea") || ($("report-dialog") as HTMLDialogElement).open) return;
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const k = e.key.toLowerCase();
  if (k === "arrowdown") {
    e.preventDefault();
    move(1);
  } else if (k === "arrowup") {
    e.preventDefault();
    move(-1);
  } else if (state.mode === "newlink" && (k === "l" || k === "a" || k === "enter")) {
    decideNewLink("accepted");
  } else if (state.mode === "newlink" && (k === "n" || k === "x")) {
    decideNewLink("rejected");
  } else if (state.mode === "newlink" && (k === "u" || k === "backspace")) {
    decideNewLink(null);
  } else if (state.mode === "new" && /^[1-8]$/.test(k)) {
    pickExisting(Number(k) - 1);
  } else if (state.mode === "new" && k === "c") {
    checkCreated(false);
  } else if (state.mode === "new" && (k === "l" || k === "a" || k === "enter")) {
    createOnWikidata();
  } else if (state.mode === "new" && (k === "n" || k === "x")) {
    rejectNew();
  } else if (state.mode === "new" && (k === "u" || k === "backspace")) {
    undoNew();
  } else if (state.mode === "type" && (k === "l" || k === "a" || k === "enter")) {
    if (state.typeSelected) createType(state.typeSelected);
  } else if (state.mode === "type" && (k === "n" || k === "x")) {
    if (state.typeSelected && !state.decisions[typeKey(state.typeSelected)])
      decideAndAdvance(typeKey(state.typeSelected), {
        kind: "rejected",
        members: [],
        tags: {},
        at: 0,
      });
  } else if (state.mode === "find" && (k === "l" || k === "a" || k === "enter")) {
    // A find whose item is known is made only from its "something else" form, by click.
    const f = state.findSelected;
    if (f && !findItem(state.decisions[findKey(f)], f)) createFind(f);
  } else if (state.mode === "find" && (k === "n" || k === "x")) {
    const f = state.findSelected;
    const d = f ? state.decisions[findKey(f)] : undefined;
    if (f && !d && f.item) decideFind(f, "notit", f.item.qid);
    else if (f && (!d || (d.kind === "rejected" && d.tags["not"]))) decideFind(f, "rejected");
  } else if (state.mode === "find" && (k === "u" || k === "backspace")) {
    if (state.findSelected) decideFind(state.findSelected, null);
  } else if (state.mode === "findlink" && (k === "l" || k === "a" || k === "enter")) {
    decideFindLink("accepted");
  } else if (state.mode === "findlink" && (k === "n" || k === "x")) {
    decideFindLink("rejected");
  } else if (state.mode === "findlink" && (k === "u" || k === "backspace")) {
    decideFindLink(null);
  } else if (state.mode === "facts" && k === "r") {
    if (state.factSelected && factsBy.get(state.factSelected.qid)?.status !== "reading") readFacts(state.factSelected);
  } else if (state.mode === "facts" && (k === "l" || k === "a" || k === "enter")) {
    if (state.factSelected) addFacts(state.factSelected);
  } else if (state.mode === "facts" && (k === "n" || k === "x")) {
    if (state.factSelected && !state.decisions[factKey(state.factSelected)]) nothingToAdd(state.factSelected);
  } else if (state.mode === "facts" && (k === "u" || k === "backspace")) {
    if (state.factSelected && state.decisions[factKey(state.factSelected)]) undoFacts(state.factSelected);
  } else if (
    (state.mode === "new" ||
      state.mode === "newlink" ||
      state.mode === "facts" ||
      state.mode === "find" ||
      state.mode === "findlink" ||
      state.mode === "type") &&
    k !== "s"
  ) {
    return;
  } else if (state.mode === "tags" && /^[1-8]$/.test(k)) {
    pickEntity(Number(k) - 1);
  } else if (k === "s") {
    move(1);
  } else if (state.mode === "tags" && (k === "l" || k === "a" || k === "enter")) {
    acceptTag();
  } else if (state.mode === "tags" && (k === "n" || k === "x")) {
    decideTag("rejected");
  } else if (state.mode === "tags" && (k === "u" || k === "backspace")) {
    undoTag();
  } else if (/^[1-8]$/.test(k)) {
    pickCandidate(Number(k) - 1);
  } else if (k === "l" || k === "a" || k === "enter") {
    accept(state.candidateIdx);
  } else if (k === "n" || k === "x") {
    if (state.selected?.status !== "linked") reject();
  } else if (k === "u" || k === "backspace") {
    undo();
  } else if (k === "j") {
    loadInJosm(state.selected?.candidates[state.candidateIdx]);
  }
});

// ---------------------------------------------------------------------------
// Start

(async () => {
  renderList();
  showSetup(true);
  const info = await invoke<StartInfo>("start_info");
  mobile = info.mobile;
  document.documentElement.classList.toggle("mobile", mobile);
  state.decisions = info.decisions;
  lastRelation = info.last_relation;
  await restoreDrafts();
  if (info.decisions_set_aside)
    showSetAside(info.decisions_set_aside);
  updateExportButton();
  if (info.autorun === "about") return showAbout();
  if (info.autorun === "rules") return showRules();
  if (info.autorun === "names") {
    showRules();
    return document.querySelector(".rules-langs")?.scrollIntoView();
  }
  if (info.last_pbf && (await openFile(info.last_pbf))) {
    // Autorun is for checking the screens in the simulator, offline alike.
    if (!info.autorun) await updateStatus();
    const b = state.file?.boundaries.find((x) => x.id === info.last_relation);
    if (b) {
      chooseBoundary(b);
      if (info.autorun) {
        await analyze();
        if (info.autorun === "nocoords") {
          state.locFilter = "nocoords";
          ($("loc-select") as HTMLSelectElement).value = "nocoords";
          renderList();
        }
        if (state.rows[0]) selectRow(state.rows[0], true);
        if (info.autorun === "tags") {
          const t = state.session?.tag_suggestions.find((x) => open_(x) && tagSiblings(x).length);
          state.section = "add";
          state.filter.add = t?.confident === false ? "check" : "likely";
          renderList();
          if (t) selectRow({ kind: "tag", t }, true);
        }
        if (info.autorun === "create" || info.autorun === "commons") {
          state.section = info.autorun;
          state.filter[info.autorun] = info.autorun === "create" ? "has_object" : "likely";
          renderList();
          if (state.rows[0]) selectRow(state.rows[0], true);
        }
        if (info.autorun === "menu") $("task-menu").hidden = false;
        if (info.autorun === "area") {
          const b = state.session!.area.bbox;
          map.fitBounds([[b.min_lon, b.min_lat], [b.max_lon, b.max_lat]], { padding: 40, duration: 0 });
        }
        if (info.autorun === "review") {
          for (const it of state.visible.filter((x) => x.status === "suggested").slice(0, 3)) {
            select(it, false);
            accept(0);
            await new Promise((r) => setTimeout(r, 300));
          }
          await openReview();
        }
      }
    }
  }
})();

// ---------------------------------------------------------------------------
// Secondary tags from OSM names and text tags

const open_ = (t: TagSuggestion) => !t.linked && !state.decisions[t.id];
/** Tag keys in plain words, for the list. */
const KEY_LABEL: Record<string, string> = {
  "name:etymology:wikidata": "Named after",
  "subject:wikidata": "Subject",
  "architect:wikidata": "Architect",
  "artist:wikidata": "Artist",
  "buried:wikidata": "Buried here",
  "operator:wikidata": "Operator",
  "owner:wikidata": "Owner",
  "model:wikidata": "Model",
  "building:design:wikidata": "House type",
  wikimedia_commons: "Commons category",
};

const SOURCE_LABEL: Record<string, string> = {
  existing: "OSM",
  street: "other parts of this street",
  etymology_tag: "name:etymology",
  name: "name",
  surname: "surname in the name",
  text_tag: "tag",
  commons: "Commons",
  design: "the type",
};

/** A candidate's page: the Wikidata item, or the Commons category. */
function candidateUrl(value: string) {
  return value.startsWith("Category:")
    ? `https://commons.wikimedia.org/wiki/${encodeURIComponent(value.replace(/ /g, "_"))}`
    : `https://www.wikidata.org/wiki/${value}`;
}

$("tagkey-select").addEventListener("change", (e) => {
  state.tagKey = (e.target as HTMLSelectElement).value;
  renderList();
});
$("source-select").addEventListener("change", (e) => {
  state.tagSource = (e.target as HTMLSelectElement).value;
  renderList();
});

function tagTargetName(t: TagSuggestion) {
  return featureName(state.session?.features[t.primary]) || t.primary;
}

/// The other open names on the same object for the same key: a second
/// architect, the other patron saint.
function tagSiblings(t: TagSuggestion) {
  return (state.session?.tag_suggestions ?? []).filter(
    (x) => x !== t && x.primary === t.primary && x.key === t.key && open_(x) && x.candidates.length,
  );
}

function selectTag(t: TagSuggestion | null, fit: boolean) {
  state.tagSelected = t;
  state.entityIdx = 0;
  state.alsoPick = {};
  for (const x of t ? tagSiblings(t) : []) state.alsoPick[x.id] = x.confident ? 0 : null;
  const d = t ? state.decisions[t.id] : undefined;
  if (t && d && d.kind !== "rejected") {
    const i = t.candidates.findIndex((c) => c.qid === d.tags[t.key]);
    if (i >= 0) state.entityIdx = i;
  }
  markSelected();
  renderTagDetail();
  $("detail").scrollTop = 0;
  if (t) showDetailPane();
  refreshTagSelection();
  if (t && fit) {
    const b = new LngLatBounds();
    for (const m of t.members) {
      const f = state.session?.features[m];
      if (f) {
        b.extend([f.bbox.min_lon, f.bbox.min_lat]);
        b.extend([f.bbox.max_lon, f.bbox.max_lat]);
      }
    }
    if (!b.isEmpty()) map.fitBounds(b, { padding: 80, maxZoom: 18, duration: 400 });
  }
}

function pickEntity(i: number) {
  const t = state.tagSelected;
  if (!t || i < 0 || i >= t.candidates.length) return;
  state.entityIdx = i;
  renderTagDetail();
}

function refreshTagSelection() {
  const t = state.tagSelected;
  src("sel")?.setData(empty);
  if (!t || !state.session) {
    src("cands")?.setData(empty);
    return;
  }
  const feats: GeoJSON.Feature[] = [];
  for (const m of t.members) {
    const f = state.session.features[m];
    if (f)
      feats.push({
        type: "Feature",
        properties: { chosen: true, linked: false },
        geometry: geomToGeoJSON(f),
      });
  }
  src("cands")?.setData({ type: "FeatureCollection", features: feats });
}

function renderTagDetail() {
  const el = $("detail");
  const t = state.tagSelected;
  if (!t || !state.session) {
    if (state.session) el.innerHTML = `<div class="empty"><p>Select a tag suggestion from the list.</p></div>`;
    return;
  }
  const d = state.decisions[t.id];
  const banner = t.linked
    ? `<div class="banner linked">Already on OSM: ${esc(t.key)}=${esc(t.candidates.map((c) => c.qid).join(";"))}</div>`
    : d
    ? `<div class="banner ${d.kind}">${DECIDED[d.kind]}${d.tags[t.key] ? `: ${esc(t.key)}=${esc(d.tags[t.key])}` : ""} · <a href="#" id="undo">Undo</a></div>`
    : "";
  const members = t.members
    .slice(0, 40)
    .map((m) => `<li>${link(osmUrl(m), m)} ${esc(featureName(state.session!.features[m]))}</li>`)
    .join("");
  const ents = t.candidates
    .map((c, i) => {
      const years = c.born || c.died ? ` <span class="years">(${c.born ?? "?"}–${c.died ?? ""})</span>` : "";
      return `<div class="cand entity ${i === state.entityIdx ? "chosen" : ""}" data-i="${i}">
        <div class="cand-head">
          <span class="num">${i + 1}</span>
          <div class="cand-title"><b>${esc(c.label)}</b>${years}
            <div class="sub">${esc(c.description ?? "")}</div></div>
          <div class="score-pill" style="--s:${c.score}">${Math.round(c.score * 100)}</div>
        </div>
        <div class="reasons">${c.reasons.map(esc).join(" · ")}</div>
        <div class="cand-actions">${link(candidateUrl(c.qid), t.source === "commons" ? "Open on Commons" : c.qid)}</div>
      </div>`;
    })
    .join("");
  const sibs = t.linked || d ? [] : tagSiblings(t);
  const also = sibs.length
    ? `<h3>Also on this object</h3>
    <div class="also">${sibs
      .map((x) => {
        const pick = state.alsoPick[x.id];
        const opts = x.candidates
          .map((c, i) => {
            const years = c.born || c.died ? ` (${c.born ?? "?"}–${c.died ?? ""})` : "";
            return `<option value="${i}" ${i === (pick ?? 0) ? "selected" : ""}>${esc(c.label + years)} · ${c.qid}</option>`;
          })
          .join("");
        return `<div class="also-row">
          <label><input type="checkbox" data-also="${esc(x.id)}" ${pick !== null ? "checked" : ""} /> ${esc(x.text)}</label>
          <select data-also-pick="${esc(x.id)}">${opts}</select>
        </div>`;
      })
      .join("")}</div>
    <div class="also-hint">Ticked names are accepted together with this one, as one ${esc(t.key)} list.</div>`
    : "";
  el.innerHTML = `
    ${banner}
    <div class="item-head">
      <h2>${esc(KEY_LABEL[t.key] ?? t.key)} <code class="keyname">${esc(t.key)}</code></h2>
      ${
        t.source === "commons"
          ? `<div class="desc">A Commons category that no Wikidata item knows. Its photos were taken here, and its name or address matches the object.</div>`
          : `<div class="desc">From ${esc(SOURCE_LABEL[t.source] ?? t.source)}${
              t.from_tag !== "name" ? ` (<code>${esc(t.from_tag)}</code>)` : ""
            }: <b>${esc(t.text)}</b></div>`
      }
      ${t.source === "surname" ? `<div class="nocoord-note">Only a surname: many people could be meant, and the word may not be a name at all.</div>` : ""}
    </div>
    <h3>On ${t.members.length} OSM object${t.members.length > 1 ? "s" : ""}</h3>
    <ul class="members">${members}${t.members.length > 40 ? `<li>… and ${t.members.length - 40} more</li>` : ""}</ul>
    <h3>${
      t.linked ? "On OSM" : t.source === "commons" ? (t.candidates.length > 1 ? "Which category?" : "Category") : t.candidates.length > 1 ? "Who or what is meant?" : "Who or what is meant"
    }</h3>
    <div class="cands">${ents}</div>
    ${also}
    ${actionBar(t.linked || d ? null : { label: "Link", enabled: true, reject: true })}`;
  el.querySelectorAll<HTMLAnchorElement>("a[data-url]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(a.dataset.url!);
    }),
  );
  el.querySelectorAll<HTMLDivElement>(".cand").forEach((c) =>
    c.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("button,a")) return;
      pickEntity(Number(c.dataset.i));
    }),
  );
  el.querySelectorAll<HTMLInputElement>("[data-also]").forEach((b) =>
    b.addEventListener("change", () => {
      const sel = el.querySelector<HTMLSelectElement>(`[data-also-pick="${CSS.escape(b.dataset.also!)}"]`);
      state.alsoPick[b.dataset.also!] = b.checked ? Number(sel?.value ?? 0) : null;
    }),
  );
  el.querySelectorAll<HTMLSelectElement>("[data-also-pick]").forEach((sel) =>
    sel.addEventListener("change", () => {
      state.alsoPick[sel.dataset.alsoPick!] = Number(sel.value);
      const b = el.querySelector<HTMLInputElement>(`[data-also="${CSS.escape(sel.dataset.alsoPick!)}"]`);
      if (b) b.checked = true;
    }),
  );
  bindActionBar(el, acceptTag, () => decideTag("rejected"));
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    undoTag();
  });
}

function acceptTag() {
  decideTag("accepted");
}

async function decideTag(kind: "accepted" | "rejected") {
  const t = state.tagSelected;
  if (!t || t.linked) return;
  const c = t.candidates[state.entityIdx];
  const decision: Decision =
    kind === "accepted"
      ? { kind, members: t.members, tags: { [t.key]: c.qid }, at: 0 }
      : { kind, members: [], tags: {}, at: 0 };
  const before = state.rows.slice();
  try {
    await setDecision(t.id, decision);
    // Each ticked sibling is its own decision; the export joins them into one list.
    if (kind === "accepted") {
      for (const x of tagSiblings(t)) {
        const pick = state.alsoPick[x.id];
        if (pick === null || pick === undefined) continue;
        await setDecision(x.id, {
          kind,
          members: x.members,
          tags: { [x.key]: x.candidates[pick].qid },
          at: 0,
        });
      }
    }
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  advance(before, { kind: "tag", t });
}

async function undoTag() {
  const t = state.tagSelected;
  if (!t || !state.decisions[t.id]) return;
  await setDecision(t.id, null);
  renderList();
  updateExportButton();
  selectTag(t, false);
}

// ---------------------------------------------------------------------------
// Update status from OSM

// ---------------------------------------------------------------------------
// Commons categories with no Wikidata item. Task 1 creates the item, task 2
// connects the category to an item that exists; both on Wikidata, through
// QuickStatements. Back in the app, Wikidata is asked which item has the
// category as its sitelink, and the item's OSM link becomes a row of task 5.

/** Decisions on categories are keyed by the category. */
function newKey(n: NewItem) {
  return `Category:${n.category}`;
}

/** "None of these": the category's possible items turned down. */
function existsKey(n: NewItem) {
  return `exists|${n.category}`;
}

/** Possible items left to choose from: then the category is task 2's. */
function hasExisting(n: NewItem) {
  return (n.existing ?? []).length > 0 && state.decisions[existsKey(n)]?.kind !== "rejected";
}

/** Categories opened in QuickStatements and not yet found on Wikidata. */
const handedOff = new Set<string>(
  (() => {
    try {
      return JSON.parse(localStorage.getItem("handedOff") ?? "[]") as string[];
    } catch {
      return [];
    }
  })(),
);

function saveHandedOff() {
  try {
    localStorage.setItem("handedOff", JSON.stringify([...handedOff]));
  } catch {
    // Kept for this run only.
  }
}

/** What the mapper set for the item to create, per category: a label and a
 * description in English and in the area's language. The title starts in
 * English, the language Commons names categories in; the mapper moves it
 * when it is the local name. */
const newForm: Record<
  string,
  {
    labels: Record<string, string>;
    descs: Record<string, string>;
    cls: [string, string] | null;
  }
> = {};

/** Work not yet turned into a decision, kept on disk so that iOS closing the
 * app in the background loses nothing: ticked tags, objects left out, the
 * items being created, the changeset comment, the categories handed to
 * QuickStatements. Decisions themselves are saved by the app on every click. */
interface Drafts {
  tagChoice?: typeof state.tagChoice;
  leftOut?: typeof state.leftOut;
  newForm?: typeof newForm;
  comment?: string;
  handedOff?: string[];
}

let draftTimer: ReturnType<typeof setTimeout> | undefined;

function saveDrafts() {
  clearTimeout(draftTimer);
  draftTimer = undefined;
  const drafts: Drafts = {
    tagChoice: state.tagChoice,
    leftOut: state.leftOut,
    newForm,
    comment: reviewComment,
    handedOff: [...handedOff],
  };
  invoke("save_drafts", { drafts }).catch((e) => console.error("drafts not saved", e));
}

function scheduleDrafts() {
  clearTimeout(draftTimer);
  // Soon, not on backgrounding: iOS freezes the page the moment the app
  // leaves the screen, so a save sent then only arrives when it comes back.
  draftTimer = setTimeout(saveDrafts, 50);
}

async function restoreDrafts() {
  const d = await invoke<Drafts | null>("load_drafts").catch(() => null);
  if (!d) return;
  Object.assign(state.tagChoice, d.tagChoice ?? {});
  Object.assign(state.leftOut, d.leftOut ?? {});
  Object.assign(newForm, d.newForm ?? {});
  reviewComment = d.comment ?? reviewComment;
  for (const c of d.handedOff ?? []) handedOff.add(c);
}

// Every edit is a click, a tick or a keystroke: save right after each. The
// save on hiding covers the desktop (a window closed mid-edit).
for (const ev of ["input", "change", "click"]) document.addEventListener(ev, scheduleDrafts, true);
document.addEventListener("visibilitychange", () => document.hidden && saveDrafts());
window.addEventListener("pagehide", saveDrafts);

function formOf(n: NewItem) {
  const f = (newForm[n.category] ??= {
    labels: { en: n.label },
    descs: {},
    cls: n.classes[0] ?? null,
  });
  // A class found by search, restored from the drafts, is offered again.
  if (f.cls && !n.classes.some(([q]) => q === f.cls![0])) n.classes.push(f.cls);
  return f;
}

/** English, then the area's language. */
function newLangs() {
  return [...new Set(["en", state.session?.primary_lang ?? "en"])];
}

function langName(code: string) {
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

const NEW_KIND: Record<NewItem["kind"], string> = {
  house: "House",
  street: "Street",
  other: "",
};

function newRowHtml(n: NewItem, i: number) {
  const sel = state.mode === "new" && state.newSelected === n;
  const s = state.session!;
  const f = n.objects[0] ? s.features[n.objects[0]] : undefined;
  const e = hasExisting(n) ? n.existing[0] : undefined;
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "new", n }).state]}"></i>
    <div class="main">
      <div class="title">${esc(n.label)}</div>
      <div class="sub">${esc([NEW_KIND[n.kind], `${n.photos} photo${n.photos === 1 ? "" : "s"} on Commons`].filter(Boolean).join(" · "))}</div>
      ${
        e
          ? `<div class="sub osm">→ ${esc(e.label)} (${esc(e.qid)})${n.existing.length > 1 ? ` · ${n.existing.length} possible items` : ""}</div>`
          : f
            ? `<div class="sub osm">→ ${esc(featureName(f) || typeSummary(f))}</div>`
            : ""
      }
    </div>
  </li>`;
}

function newLinkRowHtml(n: NewItem, q: string, i: number) {
  const sel = state.mode === "newlink" && state.newLinkQ === q;
  const s = state.session!;
  const f = n.objects[0] ? s.features[n.objects[0]] : undefined;
  return `<li data-i="${i}" class="${sel ? "sel" : ""}">
    <i class="dot ${ROW_DOT[rowState({ kind: "newlink", n, q }).state]}"></i>
    <div class="main">
      <div class="title">${esc(newForm[n.category]?.labels.en || n.label)} <span class="badge">new</span></div>
      <div class="sub">${esc(q)} · from Commons</div>
      ${f ? `<div class="sub osm">→ ${esc(featureName(f) || typeSummary(f))}</div>` : ""}
    </div>
  </li>`;
}

function selectNew(n: NewItem | null, fit: boolean) {
  state.newSelected = n;
  state.existIdx = 0;
  markSelected();
  renderDetail();
  $("detail").scrollTop = 0;
  if (n) showDetailPane();
  refreshNewSelection();
  if (n && fit) {
    const b = new LngLatBounds();
    b.extend(n.coord);
    for (const m of n.objects) {
      const f = state.session?.features[m];
      if (f) {
        b.extend([f.bbox.min_lon, f.bbox.min_lat]);
        b.extend([f.bbox.max_lon, f.bbox.max_lat]);
      }
    }
    map.fitBounds(b, { padding: 80, maxZoom: 18, duration: 400 });
  }
}

function refreshNewSelection() {
  const n = state.newSelected;
  if (!n || !state.session) {
    src("cands")?.setData(empty);
    src("sel")?.setData(empty);
    return;
  }
  const feats: GeoJSON.Feature[] = [];
  for (const m of n.objects) {
    const f = state.session.features[m];
    if (f)
      feats.push({
        type: "Feature",
        properties: { chosen: true, linked: false },
        geometry: geomToGeoJSON(f),
      });
  }
  src("cands")?.setData({ type: "FeatureCollection", features: feats });
  src("sel")?.setData({
    type: "FeatureCollection",
    features: [
      {
        type: "Feature",
        properties: {},
        geometry: { type: "Point", coordinates: n.object_coord ?? n.coord },
      },
    ],
  });
  src("photos")?.setData({
    type: "FeatureCollection",
    features: [
      ...(n.cameras ?? []).map((c) => ({
        type: "Feature" as const,
        properties: { camera: true },
        geometry: { type: "Point" as const, coordinates: c },
      })),
      ...(n.object_coord
        ? [
            {
              type: "Feature" as const,
              properties: { camera: false },
              geometry: { type: "Point" as const, coordinates: n.object_coord },
            },
          ]
        : []),
    ],
  });
}

/** The new item as the app sends it to Wikidata: the form, and from
 * Commons the sitelink, category, coordinates, area and address. */
function newItemSpec(n: NewItem) {
  const s = state.session!;
  const f = formOf(n);
  const area = s.area.tags["wikidata"];
  const labels: Record<string, string> = {};
  const descriptions: Record<string, string> = {};
  for (const l of newLangs()) {
    if (f.labels[l]?.trim()) labels[l] = f.labels[l].trim();
    if (f.descs[l]?.trim()) descriptions[l] = f.descs[l].trim();
  }
  return {
    labels,
    descriptions,
    class: f.cls![0],
    // Where the object is, from Commons' object locations; where a photo was
    // taken from is not where the thing is.
    coord: n.object_coord ?? null,
    area: area?.startsWith("Q") ? area : null,
    address: n.address ? [s.primary_lang, n.address] : null,
    category: n.category,
  };
}

/** The Wikidata account the app edits as: undefined until asked. */
let wdUser: string | null | undefined;

async function wikidataUser() {
  if (wdUser === undefined) wdUser = await invoke<string | null>("wikidata_user").catch(() => null);
  return wdUser;
}

/** The account line under the create and connect buttons. */
function wdAccountNote() {
  return wdUser
    ? `Made in one edit as <b>${esc(wdUser)}</b> on Wikidata · <a href="#" id="wd-logout">log out</a>`
    : wdUser === null
      ? "You will be asked to log in to Wikidata."
      : "";
}

/** Logs in to Wikidata: the browser shows a code, pasted here. True once logged in. */
function wikidataLogin(): Promise<boolean> {
  return new Promise((resolve) => {
    const dlg = $("report-dialog") as HTMLDialogElement;
    dlg.className = "";
    dlg.onclick = null;
    dlg.innerHTML = `
      <h2>Log in to Wikidata</h2>
      <p>The app creates items with your Wikidata account. Allow it on the Wikimedia page that opens, then paste the code it shows (or the whole address) here.</p>
      <div class="dlg-actions"><button class="btn" id="wd-open">Open the Wikimedia login</button></div>
      <div class="login-row"><input id="wd-code" type="text" placeholder="Paste the code" />
        <button class="btn primary" id="wd-done">Log in</button></div>
      <p id="dlg-status" class="muted"></p>
      <div class="dlg-actions"><button class="btn" id="close-dlg">Cancel</button></div>`;
    const status = dlg.querySelector<HTMLElement>("#dlg-status")!;
    const fail = (e: unknown) => {
      status.textContent = String(e);
      status.className = "dlg-error";
    };
    let done = false;
    dlg.querySelector("#wd-open")!.addEventListener("click", async () => {
      try {
        await openUrl(await invoke<string>("wikidata_login_url"));
        dlg.querySelector<HTMLInputElement>("#wd-code")!.focus();
      } catch (e) {
        fail(e);
      }
    });
    dlg.querySelector("#wd-done")!.addEventListener("click", async () => {
      const code = dlg.querySelector<HTMLInputElement>("#wd-code")!.value.trim();
      if (!code) return;
      status.textContent = "Logging in…";
      status.className = "muted";
      try {
        wdUser = await invoke<string>("wikidata_login_code", { code });
        done = true;
        dlg.close();
      } catch (e) {
        fail(e);
      }
    });
    dlg.querySelector("#close-dlg")!.addEventListener("click", () => dlg.close());
    dlg.addEventListener("close", () => resolve(done), { once: true });
    dlg.showModal();
  });
}

/** The category being created or connected on Wikidata right now. */
let wdBusy: string | null = null;

listen<string>("wikidata-note", (e) => {
  const el = document.getElementById("qs-note");
  if (el && wdBusy) el.textContent = e.payload;
});

/** What the item gets as coordinates: object locations only. */
function coordLine(n: NewItem) {
  const cams = (n.cameras ?? []).length;
  const taken = cams ? ` <span class="photo-key camera"></span> ${cams} photo${cams === 1 ? "" : "s"} taken from nearby, not used.` : "";
  if (n.object_coord) {
    const [lon, lat] = n.object_coord;
    return `<li><span class="photo-key object"></span> Coordinates: ${lat.toFixed(5)}, ${lon.toFixed(5)}, the object location of ${n.object_points} photo${
      n.object_points === 1 ? "" : "s"
    }.${taken}</li>`;
  }
  return `<li>No coordinates: <span class="photo-key camera"></span> its ${cams} located photo${cams === 1 ? " says" : "s say"} only where ${
    cams === 1 ? "it was" : "they were"
  } taken from, not where it is. Add them on Wikidata.</li>`;
}

/** A label and a class make an item worth creating. */
function ready(f: { labels: Record<string, string>; cls: [string, string] | null }) {
  return Object.values(f.labels).some((l) => l.trim()) && !!f.cls;
}

/** Task 1 creates, task 2 connects. */
async function createOnWikidata() {
  const n = state.newSelected;
  if (!n || state.decisions[newKey(n)]) return;
  const connect = hasExisting(n);
  if (!connect && !ready(formOf(n))) return;
  if (wdBusy) return;
  // Opened in QuickStatements by an older version: made there already?
  if (handedOff.has(n.category)) {
    await checkCreated(true);
    if (state.decisions[newKey(n)]) return;
  }
  if (!(await wikidataUser()) && !(await wikidataLogin())) return;
  wdBusy = n.category;
  renderDetail();
  try {
    let q: string;
    if (connect) {
      q = n.existing[state.existIdx].qid;
      await invoke("wikidata_connect", { qid: q, category: n.category });
    } else {
      q = await invoke<string>("wikidata_create", { item: newItemSpec(n) });
    }
    await setDecision(newKey(n), {
      kind: "created",
      members: [],
      tags: { wikidata: q },
      at: 0,
    });
    if (handedOff.delete(n.category)) saveHandedOff();
    toast(`${connect ? "Connected" : "Created"} ${q}.${n.objects.length ? " Link it to OSM under Link OSM to Wikidata." : ""}`);
  } catch (e) {
    toast(String(e), true);
    // A login Wikidata no longer accepts is asked for again next time.
    if (/log in/i.test(String(e))) wdUser = undefined;
  } finally {
    wdBusy = null;
  }
  renderList();
  renderDetail();
}

/** Task 1: not an item. Task 2: none of the possible items; the category
 * goes to task 1. */
async function rejectNew() {
  const n = state.newSelected;
  if (!n || state.decisions[newKey(n)]) return;
  const before = state.rows.slice();
  const key = hasExisting(n) ? existsKey(n) : newKey(n);
  handedOff.delete(n.category);
  saveHandedOff();
  try {
    await setDecision(key, { kind: "rejected", members: [], tags: {}, at: 0 });
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  advance(before, { kind: "new", n });
}

async function undoNew() {
  const n = state.newSelected;
  if (!n) return;
  // An item made stays on Wikidata; turning down and opening can be undone.
  if (state.decisions[newKey(n)]?.kind === "rejected") await setDecision(newKey(n), null);
  else if (handedOff.delete(n.category)) saveHandedOff();
  else if (state.decisions[existsKey(n)]) await setDecision(existsKey(n), null);
  else return;
  renderList();
  selectNew(n, false);
}

function pickExisting(i: number) {
  const n = state.newSelected;
  if (!n || !hasExisting(n) || i < 0 || i >= n.existing.length) return;
  state.existIdx = i;
  renderNewDetail();
}

/** Asks Wikidata which of the opened categories have an item now. Their OSM
 * links become rows of "Link OSM to Wikidata". */
async function checkCreated(quiet: boolean) {
  const s = state.session;
  if (!s || !handedOff.size) return;
  const open = (s.new_items ?? []).filter((n) => handedOff.has(n.category) && !state.decisions[newKey(n)]);
  if (!open.length) return;
  let found: Record<string, string>;
  try {
    found = await invoke<Record<string, string>>("category_items", {
      categories: open.map((n) => n.category),
    });
  } catch (e) {
    if (!quiet) toast(String(e), true);
    return;
  }
  let n_found = 0;
  for (const n of open) {
    const q = found[n.category];
    if (!q) continue;
    n_found++;
    await setDecision(newKey(n), {
      kind: "created",
      members: [],
      tags: { wikidata: q },
      at: 0,
    });
    handedOff.delete(n.category);
  }
  saveHandedOff();
  if (n_found) toast(`Found on Wikidata: ${n_found}. Link ${n_found === 1 ? "it" : "them"} to OSM under Link OSM to Wikidata.`);
  else if (!quiet) toast("Not on Wikidata yet. Run the batch in QuickStatements, then check again.");
  renderList();
  renderDetail();
}

// Back from the browser: look for the items made there.
window.addEventListener("focus", () => checkCreated(true));

/** To the OSM link of an item made from this category. */
function goToLink(n: NewItem, q: string) {
  state.section = "link";
  // Known to the analysis: its own row (the category's row is left out then).
  const it = state.session?.items.find((x) => x.item.qid === q);
  const r: Row = it ? { kind: "item", it } : { kind: "newlink", n, q };
  state.filter.link = rowState(r).state;
  renderList();
  selectRow(r, true);
}

/** Task 7's row for an item: an item made or connected here is read from its Commons description. */
function goToFacts(q: string) {
  const t = factTargets().find((x) => x.qid === q);
  if (!t) return toast("Nothing to read for it: no article and no Commons description.", true);
  state.section = "facts";
  const r: Row = { kind: "facts", t };
  state.filter.facts = rowState(r).state;
  renderList();
  selectRow(r, true);
}

let classSearch = 0;

async function searchClasses(text: string, box: HTMLElement) {
  const ticket = ++classSearch;
  if (text.trim().length < 2) {
    box.innerHTML = "";
    return;
  }
  let hits: [string, string, string][] = [];
  try {
    hits = await invoke<[string, string, string][]>("search_items", {
      text,
      lang: state.session?.primary_lang ?? "en",
    });
  } catch (e) {
    box.innerHTML = `<div class="muted">${esc(String(e))}</div>`;
    return;
  }
  if (ticket !== classSearch) return;
  box.innerHTML = hits
    .map(([q, l, d]) => `<button class="btn small" data-cls="${esc(q)}" data-label="${esc(l)}" title="${esc(d)}">${esc(l || q)} <span class="muted">${esc(q)}</span></button>`)
    .join(" ");
  box.querySelectorAll<HTMLButtonElement>("[data-cls]").forEach((b) =>
    b.addEventListener("click", () => {
      const n = state.newSelected;
      if (!n) return;
      formOf(n).cls = [b.dataset.cls!, b.dataset.label!];
      if (!n.classes.some(([q]) => q === b.dataset.cls)) n.classes.push([b.dataset.cls!, b.dataset.label!]);
      renderNewDetail();
    }),
  );
}

/** The buttons of an opened category: checking Wikidata comes first. */
function waitingBar(again: boolean) {
  const keys = !mobile;
  return `<div class="action-bar">
    <button class="btn primary" id="check-btn">Check Wikidata now${keys ? " <kbd>C</kbd>" : ""}</button>
    <button class="btn" id="link-btn" ${again ? "" : "disabled"}>${hasExisting(state.newSelected!) ? "Connect" : "Create"} on Wikidata</button>
    <button class="btn" id="reject-btn">${hasExisting(state.newSelected!) ? "None of these" : "Not this one"}${keys ? " <kbd>N</kbd>" : ""}</button>
    <button class="btn" id="next-btn">Skip${keys ? " <kbd>S</kbd>" : ""}</button>
  </div>`;
}

function bindLinks(el: HTMLElement) {
  el.querySelectorAll<HTMLAnchorElement>("a[data-url]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(a.dataset.url!);
    }),
  );
}

/** Tasks 1 and 2: a category with no item. */
function renderNewDetail() {
  const el = $("detail");
  const n = state.newSelected;
  const s = state.session;
  if (!n || !s) {
    if (s) el.innerHTML = `<div class="empty"><p>Select a category from the list.</p></div>`;
    return;
  }
  const d = state.decisions[newKey(n)];
  const q = d?.kind === "created" ? d.tags["wikidata"] : null;
  const connect = hasExisting(n);
  const waiting = !d && handedOff.has(n.category);
  const busy = wdBusy === n.category;
  const head = `<div class="item-head">
      <h2>${esc(n.label)}</h2>
      <div class="desc">A Commons category with no Wikidata item. ${n.photos} of its photos were taken here. ${link(candidateUrl(newKey(n)), "Open on Commons")}</div>
    </div>${commonsDescription(n)}`;
  // Done: the item, and where its OSM link went.
  if (d) {
    el.innerHTML = `${
      q
        ? `<div class="banner accepted">${connect ? "Connected to" : "Created:"} ${link(`https://www.wikidata.org/wiki/${q}`, q)}</div>`
        : `<div class="banner rejected">Not an item · <a href="#" id="undo">Undo</a></div>`
    }
    ${head}
    ${
      q
        ? `<p>Its link to OSM is a task of <b>Link OSM to Wikidata</b>; facts from its Commons description, of <b>Extend Wikidata from text</b>.</p>
          <button class="btn primary" id="go-link">Go to the OSM link</button> <button class="btn" id="go-facts">Extend it from its text</button>`
        : ""
    }
    ${actionBar(null)}`;
    bindLinks(el);
    el.querySelector("#go-link")?.addEventListener("click", () => goToLink(n, q!));
    el.querySelector("#go-facts")?.addEventListener("click", () => goToFacts(q!));
    el.querySelector("#undo")?.addEventListener("click", (e) => {
      e.preventDefault();
      undoNew();
    });
    bindActionBar(el, () => {}, () => {});
    return;
  }
  const banner = waiting
    ? `<div class="banner ambiguous">Opened in QuickStatements. If it ran, check Wikidata; if not, create it here. <a href="#" id="undo">I did not run it</a></div>`
    : "";
  if (connect) {
    const ents = n.existing
      .map(
        (c, i) => `<div class="cand entity ${i === state.existIdx ? "chosen" : ""}" data-i="${i}">
        <div class="cand-head">
          <span class="num">${i + 1}</span>
          <div class="cand-title"><b>${esc(c.label)}</b><div class="sub">${esc(c.description ?? "")}</div></div>
          <div class="score-pill" style="--s:${c.score}">${Math.round(c.score * 100)}</div>
        </div>
        <div class="reasons">${c.reasons.map(esc).join(" · ")}</div>
        <div class="cand-actions">${link(`https://www.wikidata.org/wiki/${c.qid}`, c.qid)}</div>
      </div>`,
      )
      .join("");
    el.innerHTML = `${banner}${head}
      <h3>${n.existing.length > 1 ? "Which item is it?" : "Is it this item?"}</h3>
      <div class="cands">${ents}</div>
      <div class="muted qs-note">Connecting adds the category to the item on Wikidata (Commons sitelink and Commons category).</div>
      <div class="muted qs-note" id="qs-note">${busy ? "Connecting…" : wdAccountNote()}</div>
      ${waiting ? waitingBar(true) : `<div class="action-bar">
        <button class="btn primary" id="link-btn" ${busy ? "disabled" : ""}>${busy ? "Connecting…" : "Connect on Wikidata"}${mobile || busy ? "" : " <kbd>L</kbd>"}</button>
        <button class="btn" id="reject-btn">None of these${mobile ? "" : " <kbd>N</kbd>"}</button>
        <button class="btn" id="next-btn">Skip${mobile ? "" : " <kbd>S</kbd>"}</button>
      </div>`}`;
    el.querySelectorAll<HTMLDivElement>(".cand").forEach((c) =>
      c.addEventListener("click", (e) => {
        if ((e.target as HTMLElement).closest("button,a")) return;
        pickExisting(Number(c.dataset.i));
      }),
    );
  } else {
    const f = formOf(n);
    const [lon, lat] = n.coord;
    const area = s.area.tags["wikidata"];
    const classes = n.classes
      .map(
        ([cq, cl]) =>
          `<label class="cls"><input type="radio" name="cls" value="${esc(cq)}" ${f.cls?.[0] === cq ? "checked" : ""}/> ${esc(cl)} <span class="muted">${esc(cq)}</span></label>`,
      )
      .join("");
    const objects = n.objects
      .slice(0, 20)
      .map((m) => `<li>${link(osmUrl(m), m)} ${esc(featureName(s.features[m]) || typeSummary(s.features[m]))}</li>`)
      .join("");
    el.innerHTML = `${banner}${head}
      <h3>The new item</h3>
      <div class="new-form">
        ${newLangs()
          .map(
            (l) => `<div class="new-lang">
          <div>${esc(langName(l))}</div>
          <label>Label <input type="text" data-label="${esc(l)}" value="${esc(f.labels[l] ?? "")}" placeholder="The name in ${esc(langName(l))}" /></label>
          <label>Description <input type="text" data-desc="${esc(l)}" value="${esc(f.descs[l] ?? "")}" placeholder="optional" /></label>
        </div>`,
          )
          .join("")}
        <div class="new-cls"><div>Instance of</div>${classes || `<div class="muted">Search for a class:</div>`}
          <input type="text" id="cls-search" placeholder="Search Wikidata: building, statue, school…" />
          <div id="cls-hits"></div>
        </div>
      </div>
      <h3>Also filled in, from Commons</h3>
      <ul class="members">
        <li>Commons category and sitelink: ${esc(newKey(n))}</li>
        ${coordLine(n)}
        ${area?.startsWith("Q") ? `<li>Located in: ${esc(s.area.name)} (${esc(area)})</li>` : ""}
        ${n.address ? `<li>Street address: ${esc(n.address)}</li>` : ""}
      </ul>
      <h3>On OSM</h3>
      ${
        n.objects.length
          ? `<ul class="members">${objects}</ul>${n.typed ? `<div class="muted">${esc(n.typed)}.</div>` : ""}<div class="muted">Linked under Link OSM to Wikidata once the item exists.</div>`
          : `<div class="muted">No OSM object matches it. Map it after creating the item: ${link(`https://www.openstreetmap.org/edit#map=19/${lat}/${lon}`, "edit OSM here")}.</div>`
      }
      <div class="muted qs-note" id="qs-note"></div>
      ${waiting ? waitingBar(ready(f) && !busy) : actionBar({ label: busy ? "Creating…" : "Create on Wikidata", enabled: ready(f) && !busy, reject: true })}`;
    const refresh = () => {
      if (busy) return;
      const b = el.querySelector<HTMLButtonElement>("#link-btn");
      if (b) b.disabled = !ready(f);
      $("qs-note").innerHTML = !Object.values(f.labels).some((l) => l.trim())
        ? "Needs a label."
        : !f.cls
          ? "Needs a class (instance of)."
          : wdAccountNote();
    };
    refresh();
    el.querySelectorAll<HTMLInputElement>("[data-label],[data-desc]").forEach((inp) =>
      inp.addEventListener("input", () => {
        if (inp.dataset.label) f.labels[inp.dataset.label] = inp.value;
        else f.descs[inp.dataset.desc!] = inp.value;
        refresh();
      }),
    );
    el.querySelectorAll<HTMLInputElement>("input[name=cls]").forEach((r) =>
      r.addEventListener("change", () => {
        f.cls = n.classes.find(([cq]) => cq === r.value) ?? null;
        refresh();
      }),
    );
    const hits = el.querySelector<HTMLElement>("#cls-hits");
    el.querySelector<HTMLInputElement>("#cls-search")?.addEventListener("input", (e) => {
      if (hits) searchClasses((e.target as HTMLInputElement).value, hits);
    });
  }
  bindLinks(el);
  bindActionBar(el, createOnWikidata, rejectNew);
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    undoNew();
  });
  el.querySelector("#check-btn")?.addEventListener("click", () => checkCreated(false));
  el.querySelector("#wd-logout")?.addEventListener("click", async (e) => {
    e.preventDefault();
    await invoke("wikidata_logout");
    wdUser = null;
    renderNewDetail();
  });
  // Shows the account once known.
  if (wdUser === undefined) wikidataUser().then(() => state.newSelected === n && renderNewDetail());
}

/** Task 5, for an item made or connected from a category: its OSM object
 * gets wikidata and wikimedia_commons. */
/** Created item -> the object the mapper entered for it, with why. */
const enteredNew = new Map<string, { osm: OsmRef; reasons: string[] }>();

async function decideNewLink(kind: "accepted" | "rejected" | null) {
  const n = state.newSelected;
  const q = state.newLinkQ;
  if (!n || !q) return;
  const d = state.decisions[q];
  if (kind && (d || (kind === "accepted" && !n.objects.length))) return;
  if (!kind && !d) return;
  const before = state.rows.slice();
  try {
    await setDecision(
      q,
      kind === "accepted"
        ? {
            kind,
            members: n.objects,
            tags: { wikidata: q, wikimedia_commons: newKey(n) },
            at: 0,
          }
        : kind === "rejected"
          ? { kind, members: [], tags: {}, at: 0 }
          : null,
    );
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  if (kind) advance(before, { kind: "newlink", n, q });
  else selectRow({ kind: "newlink", n, q }, false);
}

function renderNewLinkDetail() {
  const el = $("detail");
  const n = state.newSelected;
  const q = state.newLinkQ;
  const s = state.session;
  if (!n || !q || !s) return;
  const d = state.decisions[q];
  const [lon, lat] = n.coord;
  const entered = enteredNew.get(q);
  const objects = n.objects
    .slice(0, 20)
    .map(
      (m) =>
        `<li>${link(osmUrl(m), m)} ${esc(featureName(s.features[m]) || typeSummary(s.features[m]))}${
          entered?.osm === m ? ` <span class="muted">· ${entered.reasons.map(esc).join(" · ")}</span>` : ""
        }</li>`,
    )
    .join("");
  el.innerHTML = `
    ${d ? `<div class="banner ${d.kind}">${DECIDED[d.kind] ?? ""}${d.kind === "exported" ? "" : ` · <a href="#" id="undo">Undo</a>`}</div>` : ""}
    <div class="item-head">
      <h2>${esc(newForm[n.category]?.labels.en || n.label)}</h2>
      <div class="desc">${link(`https://www.wikidata.org/wiki/${q}`, q)}, ${n.existing.some((e) => e.qid === q) ? "connected to" : "made from"} the Commons category ${link(candidateUrl(newKey(n)), n.category)}. <a href="#" id="go-facts">Extend it from its text</a></div>
    </div>
    ${commonsDescription(n)}
    <h3>${n.objects.length ? "OSM object" : "Not on OSM"}</h3>
    ${
      n.objects.length
        ? `<ul class="members">${objects}</ul>${n.typed && !entered ? `<div class="muted">${esc(n.typed)}.</div>` : ""}<div class="muted">Gets <code>wikidata=${esc(q)}</code> and <code>wikimedia_commons=${esc(newKey(n))}</code>.</div>`
        : `<div class="muted">No OSM object matches it. Map it with <code>wikidata=${esc(q)}</code>: ${link(`https://www.openstreetmap.org/edit#map=19/${lat}/${lon}`, "edit OSM here")}, or enter the object if it is mapped already.</div>`
    }
    ${d ? "" : objectEntryBox(n.objects.length > 0)}
    ${d ? actionBar(null) : actionBar(n.objects.length ? { label: "Link", enabled: true, reject: true } : null)}`;
  bindLinks(el);
  el.querySelector("#go-facts")?.addEventListener("click", (e) => {
    e.preventDefault();
    goToFacts(q);
  });
  if (!d)
    bindObjectEntry(
      el,
      (r) => n.objects.includes(r),
      (r, f) => {
        const dist = distanceM(n.coord, f.center);
        const reasons = ["entered by you", dist < 1000 ? `${Math.round(dist)} m from the photos` : `${(dist / 1000).toFixed(1)} km from the photos`];
        if (f.tags.wikidata) reasons.push(`already has wikidata=${f.tags.wikidata}`);
        enteredNew.set(q, { osm: r, reasons });
        n.objects = [r];
        renderNewLinkDetail();
        refreshNewSelection();
      },
    );
  bindActionBar(el, () => decideNewLink("accepted"), () => decideNewLink("rejected"));
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    decideNewLink(null);
  });
}

/** Brings the status file to now; also run when an extract is opened, so
 * edits made since it was cut (from any computer) count. */
async function updateStatus() {
  const r = await busy("Reading OSM changes", () => invoke<StatusReport>("update_status"));
  if (!r) return;
  toast(
    "OSM changes read" +
      (r.data_timestamp ? ` to ${r.data_timestamp.replace("T", " ").replace(/:\d\dZ$/, " UTC")}` : "") +
      (r.api_checked ? `, ${r.api_checked} exported objects checked` : ""),
  );
  if (state.file) await openFile(state.file.path);
  // Re-run the area so newly linked items and tags show as done.
  if (state.session && state.boundary) {
    const keep = state.mode === "tags" ? state.tagSelected?.id : state.selected?.item.qid;
    await analyze();
    if (state.mode === "items") {
      const it = state.session?.items.find((i) => i.item.qid === keep);
      if (it) select(it, false);
    } else {
      const t = state.session?.tag_suggestions.find((x) => x.id === keep);
      if (t) selectTag(t, false);
    }
  }
}

$("status-btn").addEventListener("click", updateStatus);
