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
  BoundaryInfo,
  Candidate,
  Decision,
  Change,
  ExportReport,
  Feature,
  MatchItem,
  OsmRef,
  ProposedTag,
  TagSuggestion,
  OpenedFile,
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

const TABS: { id: string; label: string; states: ViewState[] }[] = [
  { id: "review", label: "To review", states: ["suggested", "ambiguous"] },
  { id: "suggested", label: "Suggested", states: ["suggested"] },
  { id: "ambiguous", label: "Unsure", states: ["ambiguous"] },
  { id: "enrich", label: "Add tags", states: ["enrich"] },
  { id: "accepted", label: "Accepted", states: ["accepted"] },
  { id: "rejected", label: "Rejected", states: ["rejected"] },
  { id: "no_candidate", label: "No match", states: ["no_candidate"] },
  { id: "linked", label: "Linked", states: ["linked"] },
  { id: "other", label: "Other", states: ["other"] },
  {
    id: "all",
    label: "All",
    states: ["suggested", "ambiguous", "no_candidate", "linked", "enrich", "accepted", "rejected", "other"],
  },
];

/** iPhone and iPad (from start_info). */
let mobile = false;

const state = {
  file: null as OpenedFile | null,
  boundary: null as BoundaryInfo | null,
  session: null as Session | null,
  decisions: {} as Record<string, Decision>,
  tab: "review",
  search: "",
  classFilter: "",
  locFilter: "",
  visible: [] as MatchItem[],
  selected: null as MatchItem | null,
  candidateIdx: 0,
  mode: "items" as "items" | "tags",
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

function viewState(it: MatchItem): ViewState {
  const d = state.decisions[it.item.qid];
  // Exported and since seen linked on OSM: show it as linked.
  const done = d?.kind === "exported" && it.status === "linked";
  if (d && !done) return d.kind === "rejected" ? "rejected" : "accepted";
  if (it.status === "excluded" || it.status === "demolished") return "other";
  // Linked already, but the linked object lacks tags we could add.
  if (it.status === "linked" && it.missing.length) return "enrich";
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

const empty = { type: "FeatureCollection", features: [] } as GeoJSON.FeatureCollection;
let mapReady = false;

map.on("load", () => {
  map.addSource("area", { type: "geojson", data: empty });
  map.addSource("items", { type: "geojson", data: empty });
  map.addSource("cands", { type: "geojson", data: empty });
  map.addSource("sel", { type: "geojson", data: empty });

  map.addLayer({ id: "area-fill", type: "fill", source: "area", paint: { "fill-color": "#3b82f6", "fill-opacity": 0.03 } });
  map.addLayer({
    id: "area-line", type: "line", source: "area",
    paint: { "line-color": "#6366f1", "line-width": 2, "line-dasharray": [3, 2] },
  });

  const candColor: maplibregl.ExpressionSpecification = [
    "case", ["get", "chosen"], "#d946ef", ["get", "linked"], "#3b82f6", "#f97316",
  ];
  map.addLayer({
    id: "cand-fill", type: "fill", source: "cands", filter: ["==", ["geometry-type"], "Polygon"],
    paint: { "fill-color": candColor, "fill-opacity": ["case", ["get", "chosen"], 0.35, 0.15] },
  });
  map.addLayer({
    id: "cand-line", type: "line", source: "cands", filter: ["!=", ["geometry-type"], "Point"],
    paint: { "line-color": candColor, "line-width": ["case", ["get", "chosen"], 4, 2] },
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
    paint: { "text-color": "#7c2d12", "text-halo-color": "#fff", "text-halo-width": 2 },
  });

  map.addLayer({
    id: "items", type: "circle", source: "items",
    paint: {
      "circle-radius": ["interpolate", ["linear"], ["zoom"], 10, 3, 16, 6],
      "circle-color": ["get", "color"], "circle-stroke-color": "#fff", "circle-stroke-width": 1,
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
    if (it) select(it, true);
  });
  map.on("click", (e) => {
    // Clicking a candidate shape picks it.
    const hits = map.queryRenderedFeatures(e.point, { layers: ["cand-point", "cand-line", "cand-fill"] });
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
    type: "Feature", properties: {},
    geometry: { type: "Polygon", coordinates: [...s.area.outers, ...s.area.inners] },
  });
  src("items")?.setData({
    type: "FeatureCollection",
    features: (state.mode === "tags" ? [] : state.visible).flatMap((it) =>
      it.item.coords.map((c) => ({
        type: "Feature" as const,
        properties: { qid: it.item.qid, color: STATE_COLORS[viewState(it)] },
        geometry: { type: "Point" as const, coordinates: c },
      })),
    ),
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
  if (state.mode === "tags") return refreshTagSelection();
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
        properties: { idx, n: idx + 1, chosen: chosen.has(c.primary), linked: false },
        geometry: { type: "Point", coordinates: pf.center },
      });
    }
  });
  for (const r of it.linked) {
    const f = state.session.features[r];
    if (f) feats.push({ type: "Feature", properties: { linked: true, chosen: false }, geometry: geomToGeoJSON(f) });
  }
  src("cands")?.setData({ type: "FeatureCollection", features: feats });
  src("sel")?.setData({
    type: "FeatureCollection",
    features: it.item.coords.map((c) => ({ type: "Feature", properties: {}, geometry: { type: "Point", coordinates: c } })),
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
  if (typeof path === "string" && (await openFile(path))) await updateStatus();
});

const areaInput = $("area-input") as HTMLInputElement;
const areaResults = $("area-results");

function chooseBoundary(b: BoundaryInfo) {
  state.boundary = b;
  areaInput.value = b.name;
  areaResults.hidden = true;
  ($("analyze-btn") as HTMLButtonElement).disabled = false;
}

areaInput.addEventListener("input", () => {
  const q = normalize(areaInput.value.trim());
  const all = state.file?.boundaries ?? [];
  if (!q) {
    areaResults.hidden = true;
    return;
  }
  const hits = all
    .filter((b) => normalize(b.name).includes(q) || (b.name_en && normalize(b.name_en).includes(q)))
    .sort((a, b) => {
      const sa = normalize(a.name).startsWith(q) ? 0 : 1;
      const sb = normalize(b.name).startsWith(q) ? 0 : 1;
      return sa - sb || a.name.length - b.name.length;
    })
    .slice(0, 40);
  areaResults.innerHTML = hits
    .map(
      (b, i) =>
        `<li data-i="${i}"><b>${esc(b.name)}</b><span>${b.admin_level ? `admin_level ${esc(b.admin_level)}` : esc(b.place ?? "")}` +
        ` · r${b.id}${b.wikidata ? ` · ${esc(b.wikidata)}` : ""}</span></li>`,
    )
    .join("") || `<li class="none">No boundary with that name</li>`;
  areaResults.hidden = false;
  areaResults.querySelectorAll<HTMLLIElement>("li[data-i]").forEach((li) =>
    li.addEventListener("mousedown", (e) => {
      e.preventDefault();
      chooseBoundary(hits[Number(li.dataset.i)]);
    }),
  );
});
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
      lang,
      byName: ($("byname-input") as HTMLInputElement).checked,
    }),
  );
  if (!s) return;
  state.session = s;
  state.selected = null;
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
  renderList();
  renderDetail();
  updateExportButton();
}

// ---------------------------------------------------------------------------
// List

function renderTabs() {
  const counts: Record<string, number> = {};
  for (const t of TABS) counts[t.id] = 0;
  for (const it of state.session?.items ?? []) {
    const v = viewState(it);
    for (const t of TABS) if (t.states.includes(v)) counts[t.id]++;
  }
  $("tabs").innerHTML = TABS.map(
    (t) => `<button class="tab ${t.id === state.tab ? "on" : ""}" data-tab="${t.id}">${t.label}<span>${counts[t.id]}</span></button>`,
  ).join("");
  $("tabs").querySelectorAll<HTMLButtonElement>("button").forEach((b) =>
    b.addEventListener("click", () => {
      state.tab = b.dataset.tab!;
      renderList();
    }),
  );
}

function renderList() {
  if (state.mode === "tags") return renderTagList();
  renderTabs();
  const s = state.session;
  const list = $("item-list");
  if (!s) {
    list.innerHTML = "";
    return;
  }
  const tab = TABS.find((t) => t.id === state.tab)!;
  const q = normalize(state.search);
  state.visible = s.items.filter((it) => {
    if (!tab.states.includes(viewState(it))) return false;
    if (state.classFilter && !it.class_labels.includes(state.classFilter)) return false;
    const hasCoords = it.item.coords.length > 0;
    if (state.locFilter === "coords" && !hasCoords) return false;
    if (state.locFilter === "nocoords" && hasCoords) return false;
    if (q) {
      const hay = normalize([it.item.qid, ...it.item.names, ...it.class_labels].join(" "));
      if (!hay.includes(q)) return false;
    }
    return true;
  });
  // Best suggestions first, so the easy ones go quickly.
  state.visible.sort((a, b) => (b.candidates[0]?.score ?? -1) - (a.candidates[0]?.score ?? -1));
  list.innerHTML = state.visible
    .map((it, i) => {
      const v = viewState(it);
      const best = it.candidates[0];
      const f = best ? s.features[best.primary] : undefined;
      return `<li data-i="${i}" class="${state.selected === it ? "sel" : ""}">
        <i class="dot ${v}"></i>
        <div class="main">
          <div class="title">${esc(itemLabel(it))}${it.item.heritage ? ` <span class="badge">heritage</span>` : ""}${
            it.item.found_by_name
              ? ` <span class="badge nocoord">name only</span>`
              : it.item.coords.length
                ? ""
                : ` <span class="badge nocoord">no coords</span>`
          }</div>
          <div class="sub">${esc(it.class_labels.slice(0, 2).join(", ") || it.item.description || "")}</div>
          ${f ? `<div class="sub osm">→ ${esc(featureName(f) || typeSummary(f))}</div>` : ""}
        </div>
        ${best ? `<div class="score">${Math.round(best.score * 100)}</div>` : ""}
      </li>`;
    })
    .join("");
  list.querySelectorAll<HTMLLIElement>("li").forEach((li) =>
    li.addEventListener("click", () => select(state.visible[Number(li.dataset.i)], true)),
  );
  $("summary").textContent = `${state.visible.length} of ${s.items.length} items · ${s.area.name} · ${s.feature_count.toLocaleString()} OSM objects`;
  refreshMap();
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
  document.querySelectorAll("#item-list li").forEach((li) => {
    const sel = state.visible[Number((li as HTMLElement).dataset.i)] === it;
    li.classList.toggle("sel", sel);
    if (sel) li.scrollIntoView({ block: "nearest" });
  });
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
  if (state.mode === "tags") return moveTag(delta);
  if (!state.visible.length) return;
  const i = state.selected ? state.visible.indexOf(state.selected) : -1;
  const j = Math.max(0, Math.min(state.visible.length - 1, i + delta));
  select(state.visible[j], true);
}

// ---------------------------------------------------------------------------
// Detail panel

function tagChoices(it: MatchItem) {
  let c = state.tagChoice[it.item.qid];
  if (!c) {
    c = {};
    const linked = it.status === "linked";
    for (const p of it.proposed) {
      // On a linked object only the missing keys are worth ticking.
      const on = p.default_on && (!linked || it.missing.includes(p.key));
      c[p.key] = { on, value: p.value, picked: on ? p.value.split(";") : [] };
      if (p.wiki_key) {
        const v = articlesOf(c[p.key].picked);
        const wikiOn = on && v != null && (!linked || it.missing.includes(p.wiki_key));
        c[p.wiki_key] = { on: wikiOn, value: v ?? "", picked: [] };
      }
    }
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

/// Another item on a same-named object nearby: Wikidata probably has the
/// thing twice, and the fix is a merge there, not a second OSM object.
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
      `${link(osmUrl(t.osm), t.osm)} ${esc(featureName(f))}${f ? ` (${esc(typeSummary(f))})` : ""} already carries ${wdLink(t.qid, t.qid)}: ` +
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
      <div class="score-pill" style="--s:${c.score}">${Math.round(c.score * 100)}</div>
    </div>
    <div class="reasons">${c.reasons.map(esc).join(" · ")}</div>
    ${chosen ? optionalBox(it.item.qid, c.primary, c.optional ?? []) : ""}
    <div class="cand-actions">
      ${link(osmUrl(c.primary), c.primary)}
      <button class="btn small josm-only" data-josm="${i}">Load in JOSM</button>
      <button class="btn small primary" data-accept="${i}">${accepted ? "Accepted ✓" : "Accept"}</button>
    </div>
    ${chosen ? `<details><summary>All tags</summary><table class="tags">${tags}</table></details>` : ""}
  </div>`;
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

function renderDetail() {
  if (state.mode === "tags") return renderTagDetail();
  const el = $("detail");
  const it = state.selected;
  if (!it || !state.session) {
    if (state.session) el.innerHTML = `<div class="empty"><p>Select an item from the list or the map.</p></div>`;
    return;
  }
  const w = it.item;
  fetchImageCats(w);
  const d = state.decisions[w.qid];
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
    ? `<div class="banner ${d.kind}">${d.kind === "rejected" ? "Rejected" : d.kind === "exported" ? "Exported" : "Accepted"} · <a href="#" id="undo">undo</a></div>`
    : it.status === "linked"
      ? `<div class="banner linked">Already linked in OSM: ${it.linked.map((r) => link(osmUrl(r), r)).join(", ")}</div>`
      : it.status === "excluded"
        ? `<div class="banner other">Not a mappable thing (${esc(it.excluded_because ?? "")})</div>`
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
    .filter((p) => !(isLinked && p.key === "wikidata" && !it.missing.includes("wikidata")))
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
  const enrichCount = Object.entries(choices).filter(([k, c]) => c.on && it.missing.includes(k)).length;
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
       ${optionalBox(it.item.qid, it.linked[0], optionalTargets)}
       <button class="btn primary" id="enrich-btn" ${enrichCount ? "" : "disabled"}>Add ${enrichCount} tag${enrichCount === 1 ? "" : "s"} to ${it.targets.length > 1 ? "them" : "it"} (A)</button>`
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
        w.found_by_name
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
    <h3>Tags to add</h3>
    <div class="tagbox">${tagRows}</div>
    <h3>${isLinked ? "Linked in OSM" : "Candidates"}</h3>
    <div class="cands">${cands}</div>
    <div class="item-actions">
      <button class="btn" id="reject-btn">Reject (X)</button>
      <button class="btn" id="next-btn">Next ↓</button>
    </div>`;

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
  el.querySelectorAll<HTMLButtonElement>("[data-accept]").forEach((b) =>
    b.addEventListener("click", () => accept(Number(b.dataset.accept))),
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
      // A Wikipedia row follows the items ticked above it.
      if (it.proposed.some((p) => p.key === cb.dataset.tagon && p.wiki_key)) renderDetail();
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
  el.querySelector("#reject-btn")?.addEventListener("click", reject);
  el.querySelector("#enrich-btn")?.addEventListener("click", enrich);
  el.querySelector("#next-btn")?.addEventListener("click", () => move(1));
  el.querySelector("#undo")?.addEventListener("click", (e) => {
    e.preventDefault();
    undo();
  });
}

// ---------------------------------------------------------------------------
// Decisions

async function setDecision(qid: string, decision: Decision | null) {
  await invoke("set_decision", { qid, decision });
  if (decision) state.decisions[qid] = decision;
  else delete state.decisions[qid];
}

/// After a decision, step to the next item of the list as it was before.
async function decideAndAdvance(qid: string, decision: Decision | null) {
  const before = state.visible.slice();
  const i = state.selected ? before.indexOf(state.selected) : -1;
  try {
    await setDecision(qid, decision);
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  const next = before.slice(i + 1).find((x) => state.visible.includes(x)) ?? before[i];
  if (next && state.visible.includes(next) && next !== state.selected) select(next, true);
  else select(state.selected, false);
}

/// Adds the ticked tags to the objects that already carry this item's wikidata.
function enrich() {
  const it = state.selected;
  if (!it || it.status !== "linked") return;
  const tags: Record<string, string> = {};
  for (const [k, v] of Object.entries(tagChoices(it))) if (v.on && it.missing.includes(k)) tags[k] = v.value;
  if (!Object.keys(tags).length) return;
  decideAndAdvance(it.item.qid, { kind: "accepted", members: keptMembers(it.item.qid, it.targets), tags, at: 0 });
}

function accept(i: number) {
  const it = state.selected;
  if (!it) return;
  if (it.status === "linked") return enrich();
  const c = it.candidates[i];
  if (!c) return;
  const tags: Record<string, string> = {};
  for (const [k, v] of Object.entries(tagChoices(it))) if (v.on) tags[k] = v.value;
  decideAndAdvance(it.item.qid, { kind: "accepted", members: keptMembers(it.item.qid, c.members), tags, at: 0 });
}

function reject() {
  const it = state.selected;
  if (!it) return;
  decideAndAdvance(it.item.qid, { kind: "rejected", members: [], tags: {}, at: 0 });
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
  b.textContent = n ? `Save ${n}…` : "Save…";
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
  const label = (q: string) =>
    state.session?.items.find((i) => i.item.qid === q)?.item.label ?? state.session?.entity_labels[q] ?? "";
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
      const x = await invoke<UploadXml>("upload_xml", { comment: comment.value, server: server.value });
      q("#xml-changeset").textContent = x.changeset;
      q("#xml-osc").textContent = x.osmchange;
    } catch (e) {
      setStatus(String(e), true);
    }
  };
  const refreshUser = async () => {
    const who = q<HTMLElement>("#osm-user");
    who.textContent = "checking login…";
    user = await invoke<string | null>("osm_user", { server: server.value }).catch(() => null);
    who.innerHTML = user
      ? `as <b>${esc(user)}</b> · <a href="#" id="logout">log out</a>`
      : `<a href="#" id="login">Log in…</a>`;
    who.querySelector("#logout")?.addEventListener("click", async (e) => {
      e.preventDefault();
      await invoke("osm_logout", { server: server.value });
      refreshUser();
    });
    who.querySelector("#login")?.addEventListener("click", async (e) => {
      e.preventDefault();
      try {
        const url = await invoke<string>("osm_login_url", { server: server.value });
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
      user = await invoke<string>("osm_login_code", { server: server.value, code });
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
    const path = await saveDialog({ defaultPath: name, filters: [{ name: "JOSM file", extensions: ["osm"] }] });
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
      const res = await invoke<UploadResult>("upload", { comment: comment.value, server: server.value });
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
  const a = await invoke<{ version: string; build: string | null; icon: string | null }>("about_info");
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

// ---------------------------------------------------------------------------
// Rules

type NameExample = { kind: string; name: string; person?: string; surname?: boolean };
type NameLanguage = { code: string; name: string; examples?: NameExample[] } & Record<string, unknown>;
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
  } else if (state.mode === "tags" && /^[1-8]$/.test(k)) {
    pickEntity(Number(k) - 1);
  } else if (state.mode === "tags" && (k === "a" || k === "enter")) {
    acceptTag();
  } else if (state.mode === "tags" && k === "x") {
    decideTag("rejected");
  } else if (state.mode === "tags" && (k === "u" || k === "backspace")) {
    undoTag();
  } else if (/^[1-8]$/.test(k)) {
    pickCandidate(Number(k) - 1);
  } else if (k === "a" || k === "enter") {
    accept(state.candidateIdx);
  } else if (k === "x") {
    reject();
  } else if (k === "u" || k === "backspace") {
    undo();
  } else if (k === "j") {
    loadInJosm(state.selected?.candidates[state.candidateIdx]);
  }
});

// ---------------------------------------------------------------------------
// Start

(async () => {
  renderTabs();
  const info = await invoke<StartInfo>("start_info");
  mobile = info.mobile;
  document.documentElement.classList.toggle("mobile", mobile);
  state.decisions = info.decisions;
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
        if (state.visible[0]) select(state.visible[0], true);
        if (info.autorun === "tags") {
          document.querySelector<HTMLButtonElement>('#modes button[data-mode="tags"]')?.click();
          const t = state.tagVisible.find((x) => tagSiblings(x).length);
          if (t) selectTag(t, true);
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
const TAG_TABS: { id: string; label: string; test: (t: TagSuggestion) => boolean }[] = [
  { id: "review", label: "To review", test: open_ },
  { id: "sure", label: "Sure", test: (t) => open_(t) && t.confident },
  { id: "unsure", label: "Unsure", test: (t) => open_(t) && !t.confident },
  {
    id: "accepted",
    label: "Accepted",
    test: (t) => !t.linked && !!state.decisions[t.id] && state.decisions[t.id].kind !== "rejected",
  },
  { id: "rejected", label: "Rejected", test: (t) => !t.linked && state.decisions[t.id]?.kind === "rejected" },
  // Already on OSM, in the extract or since (Update status from OSM).
  { id: "linked", label: "Linked", test: (t) => t.linked },
  { id: "all", label: "All", test: () => true },
];

const SOURCE_LABEL: Record<string, string> = {
  existing: "OSM",
  street: "other parts of this street",
  etymology_tag: "name:etymology",
  name: "name",
  surname: "surname in the name",
  text_tag: "tag",
};

document.querySelectorAll<HTMLButtonElement>("#modes button").forEach((b) =>
  b.addEventListener("click", () => {
    state.mode = b.dataset.mode as "items" | "tags";
    document.querySelectorAll("#modes button").forEach((x) => x.classList.toggle("on", x === b));
    const tags = state.mode === "tags";
    $("class-select").hidden = tags;
    $("loc-select").hidden = tags;
    $("tagkey-select").hidden = !tags;
    $("source-select").hidden = !tags;
    renderList();
    renderDetail();
    refreshMap();
  }),
);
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

function renderTagList() {
  const s = state.session;
  const all = s?.tag_suggestions ?? [];
  $("tabs").innerHTML = TAG_TABS.map(
    (t) =>
      `<button class="tab ${t.id === state.tagTab ? "on" : ""}" data-tab="${t.id}">${t.label}<span>${all.filter(t.test).length}</span></button>`,
  ).join("");
  $("tabs").querySelectorAll<HTMLButtonElement>("button").forEach((b) =>
    b.addEventListener("click", () => {
      state.tagTab = b.dataset.tab!;
      renderList();
    }),
  );
  const list = $("item-list");
  if (!s) {
    list.innerHTML = "";
    return;
  }
  const tab = TAG_TABS.find((t) => t.id === state.tagTab)!;
  const q = normalize(state.search);
  state.tagVisible = all.filter((t) => {
    if (!tab.test(t)) return false;
    if (state.tagKey && t.key !== state.tagKey) return false;
    if (state.tagSource && t.source !== state.tagSource) return false;
    if (q && !normalize([t.text, t.key, tagTargetName(t), t.candidates[0]?.label ?? ""].join(" ")).includes(q)) return false;
    return true;
  });
  // Confident and widely used first: one decision then covers many objects.
  state.tagVisible.sort(
    (a, b) =>
      Number(b.confident) - Number(a.confident) ||
      b.candidates[0].score - a.candidates[0].score ||
      b.members.length - a.members.length,
  );
  list.innerHTML = state.tagVisible
    .map((t, i) => {
      const d = state.decisions[t.id];
      const dot = t.linked
        ? "linked"
        : d
          ? d.kind === "rejected"
            ? "rejected"
            : "accepted"
          : t.confident
            ? "suggested"
            : "ambiguous";
      const c = t.candidates[0];
      const n = t.members.length;
      return `<li data-i="${i}" class="${state.tagSelected === t ? "sel" : ""}">
        <i class="dot ${dot}"></i>
        <div class="main">
          <div class="title">${esc(t.text)} <span class="sub">→ ${esc(c.label)}</span></div>
          <div class="sub">${esc(t.key)} · from ${esc(t.from_tag)}</div>
          <div class="sub osm">${esc(tagTargetName(t))}${n > 1 ? ` and ${n - 1} more` : ""}</div>
        </div>
        <div class="score">${Math.round(c.score * 100)}</div>
      </li>`;
    })
    .join("");
  list.querySelectorAll<HTMLLIElement>("li").forEach((li) =>
    li.addEventListener("click", () => selectTag(state.tagVisible[Number(li.dataset.i)], true)),
  );
  $("summary").textContent = `${state.tagVisible.length} of ${all.length} tag suggestions · ${s.area.name}`;
  refreshMap();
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
  document.querySelectorAll("#item-list li").forEach((li) => {
    const sel = state.tagVisible[Number((li as HTMLElement).dataset.i)] === t;
    li.classList.toggle("sel", sel);
    if (sel) li.scrollIntoView({ block: "nearest" });
  });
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

function moveTag(delta: number) {
  if (!state.tagVisible.length) return;
  const i = state.tagSelected ? state.tagVisible.indexOf(state.tagSelected) : -1;
  selectTag(state.tagVisible[Math.max(0, Math.min(state.tagVisible.length - 1, i + delta))], true);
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
    if (f) feats.push({ type: "Feature", properties: { chosen: true, linked: false }, geometry: geomToGeoJSON(f) });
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
    ? `<div class="banner ${d.kind}">${d.kind === "rejected" ? "Rejected" : d.kind === "exported" ? "Exported" : "Accepted"}: ${esc(
        t.key,
      )}=${esc(d.tags[t.key] ?? "")} · <a href="#" id="undo">undo</a></div>`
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
        <div class="cand-actions">${link(`https://www.wikidata.org/wiki/${c.qid}`, c.qid)}
          ${t.linked ? "" : `<button class="btn small primary" data-accept="${i}">Accept</button>`}</div>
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
      <h2>${esc(t.key)}</h2>
      <div class="desc">From ${esc(SOURCE_LABEL[t.source] ?? t.source)}${
        t.from_tag !== "name" ? ` (<code>${esc(t.from_tag)}</code>)` : ""
      }: <b>${esc(t.text)}</b></div>
      ${t.source === "surname" ? `<div class="nocoord-note">Only a surname: many people could be meant, and the word may not be a name at all.</div>` : ""}
    </div>
    <h3>${t.members.length} object${t.members.length > 1 ? "s" : ""}</h3>
    <ul class="members">${members}${t.members.length > 40 ? `<li>… and ${t.members.length - 40} more</li>` : ""}</ul>
    <h3>${t.linked ? "On OSM" : "Who or what is meant"}</h3>
    <div class="cands">${ents}</div>
    ${also}
    <div class="item-actions">
      ${t.linked ? "" : `<button class="btn" id="reject-btn">Reject (X)</button>`}
      <button class="btn" id="next-btn">Next ↓</button>
    </div>`;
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
  el.querySelectorAll<HTMLButtonElement>("[data-accept]").forEach((b) =>
    b.addEventListener("click", () => {
      state.entityIdx = Number(b.dataset.accept);
      acceptTag();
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
  el.querySelector("#reject-btn")?.addEventListener("click", () => decideTag("rejected"));
  el.querySelector("#next-btn")?.addEventListener("click", () => moveTag(1));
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
  const before = state.tagVisible.slice();
  const i = before.indexOf(t);
  try {
    await setDecision(t.id, decision);
    // Each ticked sibling is its own decision; the export joins them into one list.
    if (kind === "accepted") {
      for (const x of tagSiblings(t)) {
        const pick = state.alsoPick[x.id];
        if (pick === null || pick === undefined) continue;
        await setDecision(x.id, { kind, members: x.members, tags: { [x.key]: x.candidates[pick].qid }, at: 0 });
      }
    }
  } catch (e) {
    toast(String(e), true);
    return;
  }
  renderList();
  updateExportButton();
  const next = before.slice(i + 1).find((x) => state.tagVisible.includes(x));
  if (next) selectTag(next, true);
  else selectTag(t, false);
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
