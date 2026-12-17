//! Pairs Wikidata items with OSM features near them.

use crate::geom;
use crate::model::*;
use crate::pbf::FileIndex;
use crate::text::{normalize, NameScorer};
use crate::wikidata::{WdClass, WdData, WdItem};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    /// Some OSM element in the extract already has wikidata=<this item>.
    Linked,
    /// One candidate clearly stands out.
    Suggested,
    /// Candidates exist but none stands out.
    Ambiguous,
    NoCandidate,
    /// The item is a person, event, painting, ... (see EXCLUDED_ROOTS).
    Excluded,
    /// Wikidata records a demolition/dissolution date.
    Demolished,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    /// The closest/best element; `members` also holds the rest of a street or river.
    pub primary: OsmRef,
    pub members: Vec<OsmRef>,
    /// Members the user may leave out: the other directions of a stop.
    #[serde(default)]
    pub optional: Vec<OsmRef>,
    pub score: f64,
    /// None for items without coordinates.
    pub distance_m: Option<f64>,
    pub name_score: f64,
    pub matched_name: Option<String>,
    pub type_score: f64,
    pub reasons: Vec<String>,
    /// The item on the object now, which names what the building houses (an
    /// office): saving moves it to operator:wikidata. Never suggested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProposedTag {
    pub key: String,
    pub value: String,
    /// Other values the user may pick instead (e.g. Wikipedia in other languages).
    pub alternatives: Vec<String>,
    pub default_on: bool,
    /// For a list of Wikidata items (operators, artists...): every item,
    /// to be ticked one by one; `value` holds the ones ticked at first.
    #[serde(default)]
    pub items: Vec<String>,
    /// Item -> "2015–2018", from the statement's start and end times.
    #[serde(default)]
    pub periods: BTreeMap<String, String>,
    /// Items whose role has ended (an end time in the past).
    #[serde(default)]
    pub ended: Vec<String>,
    /// The Wikipedia key that goes with it (operator:wikipedia), filled from
    /// the ticked items' articles in `Session::entity_wikipedia`.
    #[serde(default)]
    pub wiki_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchItem {
    pub item: WdItem,
    pub class_labels: Vec<String>,
    pub status: ItemStatus,
    pub excluded_because: Option<String>,
    pub linked: Vec<OsmRef>,
    pub candidates: Vec<Candidate>,
    pub proposed: Vec<ProposedTag>,
    /// For linked items: proposed keys that a linked element in the area
    /// lacks, i.e. what "add tags" would bring.
    pub missing: Vec<String>,
    /// For linked items: the elements "add tags" goes to. The linked ones,
    /// except that a way of a street relation gives way to the relation.
    #[serde(default)]
    pub targets: Vec<OsmRef>,
    /// Targets the user may leave out: a linked stop's other directions that
    /// lack the item.
    #[serde(default)]
    pub optional_targets: Vec<OsmRef>,
    #[serde(default)]
    pub kind: ItemKind,
    /// Same-named objects nearby that already carry another item: most
    /// likely the same thing twice on Wikidata (Várhely, Sopron: the hill
    /// Q26230587 on the OSM peak, and Q25468488 with the Hungarian article).
    #[serde(default)]
    pub twins: Vec<Twin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Twin {
    pub osm: OsmRef,
    pub qid: String,
    /// The Commons category both items name, when that and not the name
    /// gave them away.
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub area: Area,
    pub primary_lang: String,
    pub items: Vec<MatchItem>,
    /// The features referenced by candidates or links, for display.
    pub features: BTreeMap<OsmRef, Feature>,
    pub feature_count: usize,
    pub extract_timestamp: Option<String>,
    /// Labels of the Q-ids in secondary tag values.
    pub entity_labels: HashMap<String, String>,
    #[serde(default)]
    pub entity_wikipedia: HashMap<String, String>,
    /// Secondary tags found from OSM names and text tags.
    pub tag_suggestions: Vec<crate::secondary::TagSuggestion>,
    /// Commons categories that could be Wikidata items.
    #[serde(default)]
    pub new_items: Vec<crate::commons::NewItem>,
    /// The area's named OSM objects, for things found in its articles
    /// (finds, § 4.11); kept by the app, not sent to the page.
    #[serde(skip)]
    pub named: Vec<Feature>,
    /// House and vehicle types without an item (§ 4.12).
    #[serde(default)]
    pub type_items: Vec<crate::designs::TypeItem>,
}

pub struct Settings {
    pub primary_lang: String,
    /// Search radius for ordinary items, metres.
    pub radius_m: f64,
    /// Search radius for big things (rivers, parks, forests), metres.
    pub big_radius_m: f64,
    /// Buildings whose wikidata names what they house (an office, a company),
    /// not the building: open to the building's own item.
    pub housed: HashSet<OsmRef>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { primary_lang: "en".into(), radius_m: 300.0, big_radius_m: 1500.0, housed: HashSet::new() }
    }
}

const CELL: f64 = 0.004;

struct Grid {
    cells: HashMap<(i32, i32), Vec<usize>>,
    big: Vec<usize>,
}

impl Grid {
    fn new(features: &[Feature]) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut big = Vec::new();
        for (i, f) in features.iter().enumerate() {
            let (x0, y0) = cell(f.bbox.min_lon, f.bbox.min_lat);
            let (x1, y1) = cell(f.bbox.max_lon, f.bbox.max_lat);
            if ((x1 - x0 + 1) as i64) * ((y1 - y0 + 1) as i64) > 64 {
                big.push(i);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        Grid { cells, big }
    }

    fn near(&self, b: BBox) -> Vec<usize> {
        let (x0, y0) = cell(b.min_lon, b.min_lat);
        let (x1, y1) = cell(b.max_lon, b.max_lat);
        let mut out: HashSet<usize> = self.big.iter().copied().collect();
        for x in x0..=x1 {
            for y in y0..=y1 {
                if let Some(v) = self.cells.get(&(x, y)) {
                    out.extend(v);
                }
            }
        }
        let mut v: Vec<usize> = out.into_iter().collect();
        v.sort_unstable();
        v
    }
}

fn cell(lon: f64, lat: f64) -> (i32, i32) {
    ((lon / CELL).floor() as i32, (lat / CELL).floor() as i32)
}

fn feature_names(f: &Feature) -> impl Iterator<Item = &str> {
    f.tags.iter().filter_map(|(k, v)| {
        let base = k.split(':').next().unwrap_or("");
        let is_name = matches!(
            base,
            "name" | "alt_name" | "old_name" | "official_name" | "short_name" | "loc_name" | "int_name" | "reg_name"
        );
        is_name.then_some(v.as_str())
    })
}

/// How well the item's class tags (P1282) fit the feature: 1 specific match,
/// 0.8 a building built as one, 0.6 only a generic building match, 0.35
/// nothing known, 0 a known mismatch.
pub(crate) fn type_score(class_tags: &[String], f: &Feature) -> (f64, Option<String>) {
    if class_tags.is_empty() {
        return (0.35, None);
    }
    let mut generic = None;
    let mut built = None;
    for t in class_tags {
        let (k, v) = match t.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (t.as_str(), None),
        };
        // A line on Wikidata (route=bus) is the route_master in OSM. A
        // closed hotel is still the hotel: disused:tourism=hotel, and
        // abandoned: and was: likewise (wiki: Lifecycle prefix).
        let fv = f.tags.get(k).or_else(|| if k == "route" { f.tags.get("route_master") } else { None }).or_else(|| {
            ["disused", "abandoned", "was"].iter().find_map(|p| f.tags.get(&format!("{p}:{k}")))
        });
        // Built as one: building=hotel for tourism=hotel. Less than the
        // hotel itself, which may be mapped beside its building
        // (IntercityHotel Budapest: tourism=hotel on the multipolygon).
        if fv.is_none() && k != "building" {
            if let Some(v) = v.filter(|v| *v != "*" && *v != "yes") {
                if f.tags.get("building").is_some_and(|b| b == v) {
                    built = Some(format!("building={v}"));
                }
            }
        }
        let Some(fv) = fv else { continue };
        let v = match v {
            // Wikidata says hill where OSM maps the top as a peak.
            Some("hill") if k == "natural" && fv == "peak" => Some("peak"),
            // Wikidata calls most memorials monuments; OSM keeps historic=monument
            // for large ones ("Monument of Stephen I of Hungary" in Salgótarján is
            // historic=memorial, n5286475234; 10 December).
            Some("monument") if k == "historic" && fv == "memorial" => Some("memorial"),
            // quarter / suburb / neighbourhood follow local convention, not Wikidata's class.
            Some(_) if k == "place" => Some(fv.as_str()),
            v => v,
        };
        let hit = match v {
            Some("*") | None => true,
            Some(v) => fv.split(';').any(|x| x.trim() == v),
        };
        if hit {
            if k == "building" && (v.is_none() || v == Some("yes")) {
                generic = Some(t.clone());
            } else {
                return (1.0, Some(t.clone()));
            }
        }
    }
    match (built, generic) {
        (Some(t), _) => (0.8, Some(t)),
        (None, Some(t)) => (0.6, Some(t)),
        (None, None) => (0.0, None),
    }
}

/// A ruin or an excavation fits a building item: Hungary maps a ruined
/// church as historic=ruins + ruins=church (lifecycle prefixes such as
/// ruins:amenity are rare). 1 when ruins=* names the item's kind, else 0.6.
fn ruins_score(class_tags: &[String], f: &Feature) -> (f64, Option<String>) {
    let t = |k: &str| f.tags.get(k).map(|s| s.as_str());
    let ruins = t("ruins").filter(|v| *v != "no");
    if !matches!(t("historic"), Some("ruins" | "archaeological_site")) && ruins.is_none() {
        return (0.0, None);
    }
    let kinds: Vec<&str> = class_tags.iter().filter_map(|c| c.split_once('=').map(|(_, v)| v)).collect();
    match ruins.and_then(|r| r.split(';').map(str::trim).find(|v| kinds.contains(v))) {
        Some(v) => (1.0, Some(format!("ruins={v}"))),
        None => (0.6, Some(t("historic").map(|h| format!("historic={h}")).unwrap_or_else(|| "ruins".into()))),
    }
}

fn is_big(class_tags: &[String]) -> bool {
    class_tags.iter().any(|t| {
        let k = t.split('=').next().unwrap_or("");
        matches!(k, "natural" | "waterway" | "landuse" | "place" | "boundary" | "highway" | "railway" | "water")
            || t == "leisure=park"
            || t == "leisure=nature_reserve"
    })
}

/// A Commons category as compared: underscores as spaces, the first letter
/// in any case.
fn same_category(c: &str) -> String {
    let c = c.trim().trim_start_matches("Category:").replace('_', " ");
    let mut cs = c.chars();
    cs.next().map(|f| f.to_uppercase().chain(cs).collect()).unwrap_or_default()
}

fn wikipedia_matches(f: &Feature, item: &WdItem) -> bool {
    let Some(w) = f.tags.get("wikipedia") else { return false };
    let Some((lang, title)) = w.split_once(':') else { return false };
    item.sitelinks
        .get(lang.trim())
        .is_some_and(|t| t.replace('_', " ").eq_ignore_ascii_case(title.trim().replace('_', " ").as_str()))
}

/// Keys whose features come in many pieces sharing one name.
const CHAIN_KEYS: &[&str] = &["highway", "waterway", "railway"];

fn chain_key(f: &Feature) -> Option<&'static str> {
    if f.osm.t != crate::model::OsmType::Way {
        return None;
    }
    CHAIN_KEYS.iter().copied().find(|k| f.tags.contains_key(*k))
}

/// How far apart one stop's directions and modes may be: Budapest's stop
/// items on several stop positions span up to 90 m (90th percentile), Vienna's
/// up to 195 m.
const STOP_SPREAD_M: f64 = 200.0;

/// More same-named stops than this are a terminus's bays, not directions
/// (Népliget: 25 platforms); Vienna's stop items span up to 7 stop positions.
const STOP_GROUP_MAX: usize = 8;

/// A stop that comes once per direction, and its modes: the item goes on each
/// direction (Budapest and Vienna tag every stop position, hardly ever the
/// stop_area), but not on another mode's stop of the same name: Vienna's tram
/// stop items leave the bus and U-Bahn stops beside them alone (308 of 313).
fn stop_kind(f: &Feature) -> Option<(&'static str, String)> {
    let t = |k: &str| f.tags.get(k).map(|s| s.as_str());
    let kind = match t("public_transport") {
        Some("stop_position") => "stop_position",
        Some("platform") => "platform",
        _ if t("railway") == Some("tram_stop") => "stop_position",
        _ if t("highway") == Some("bus_stop") => "platform",
        _ => return None,
    };
    let mut modes: Vec<&str> = ["tram", "bus", "trolleybus", "subway", "light_rail", "train", "ferry", "monorail"]
        .into_iter()
        .filter(|m| t(m) == Some("yes"))
        .collect();
    if modes.is_empty() {
        if t("railway") == Some("tram_stop") {
            modes.push("tram");
        } else if t("highway") == Some("bus_stop") {
            modes.push("bus");
        }
    }
    Some((kind, modes.join(";")))
}

struct Chains {
    by_name: HashMap<(&'static str, String), Vec<usize>>,
    /// (stop kind, modes, name) -> the stops of that name.
    stops: HashMap<(&'static str, String, String), Vec<usize>>,
    /// (route, ref) -> the direction routes of one line.
    routes: HashMap<(String, String), Vec<usize>>,
}

fn route_key(f: &Feature) -> Option<(String, String)> {
    if f.tags.get("type").map(|s| s.as_str()) != Some("route") {
        return None;
    }
    Some((f.tags.get("route")?.clone(), f.tags.get("ref")?.clone()))
}

impl Chains {
    fn new(features: &[Feature]) -> Self {
        let mut by_name: HashMap<(&'static str, String), Vec<usize>> = HashMap::new();
        for (i, f) in features.iter().enumerate() {
            if let (Some(k), Some(n)) = (chain_key(f), f.name()) {
                if f.ends.is_some() {
                    by_name.entry((k, n.to_string())).or_default().push(i);
                }
            }
        }
        let mut routes: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for (i, f) in features.iter().enumerate() {
            if let Some(k) = route_key(f) {
                routes.entry(k).or_default().push(i);
            }
        }
        let mut stops: HashMap<(&'static str, String, String), Vec<usize>> = HashMap::new();
        for (i, f) in features.iter().enumerate() {
            if let (Some((k, m)), Some(n)) = (stop_kind(f), f.name()) {
                stops.entry((k, m, n.to_string())).or_default().push(i);
            }
        }
        Chains { by_name, routes, stops }
    }

    /// The connected run of same-named ways that contains feature `i`.
    fn chain(&self, features: &[Feature], i: usize) -> Vec<usize> {
        let f = &features[i];
        if let Some(key) = route_key(f) {
            if let Some(v) = self.routes.get(&key) {
                return v.clone();
            }
        }
        if let (Some((k, m)), Some(n)) = (stop_kind(f), f.name()) {
            let near = |&j: &usize| crate::geom::haversine_m(features[j].center, f.center) <= STOP_SPREAD_M;
            let mut v: Vec<usize> = self.stops[&(k, m, n.to_string())].iter().copied().filter(near).collect();
            if v.len() > STOP_GROUP_MAX {
                return vec![i];
            }
            v.sort_unstable();
            return v;
        }
        let (Some(k), Some(n)) = (chain_key(f), f.name()) else { return vec![i] };
        let Some(group) = self.by_name.get(&(k, n.to_string())) else { return vec![i] };
        let mut seen: HashSet<usize> = HashSet::from([i]);
        let mut q = VecDeque::from([i]);
        while let Some(j) = q.pop_front() {
            let (a, b) = features[j].ends.unwrap();
            for &g in group {
                if seen.contains(&g) {
                    continue;
                }
                let (c, d) = features[g].ends.unwrap();
                if a == c || a == d || b == c || b == d {
                    seen.insert(g);
                    q.push_back(g);
                }
            }
        }
        let mut v: Vec<usize> = seen.into_iter().collect();
        v.sort_unstable();
        v
    }
}

use crate::wikidata::GEONAMES_SLACK_M;

/// How far whole-arc-minute coordinates can be from the real place (half a
/// minute each way), or 0 when any of the item's points is finer. A precise
/// point lands on the minute grid in both axes once in millions.
pub fn coarse_slack_m(coords: &[Coord]) -> f64 {
    let on_grid = |x: f64| ((x * 60.0) - (x * 60.0).round()).abs() < 1e-4;
    if coords.is_empty() || !coords.iter().all(|c| on_grid(c[0]) && on_grid(c[1])) {
        return 0.0;
    }
    let lat = coords[0][1].to_radians();
    let half_minute: f64 = 1852.0 / 2.0;
    (half_minute.powi(2) + (half_minute * lat.cos()).powi(2)).sqrt()
}

/// What an item is to the OSM object it is matched to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// The object itself: a building, a statue, a street...
    #[default]
    Thing,
    /// An institution (a school, a museum): wikidata=* on its amenity is
    /// right, but its founding date is not the building's.
    Organisation,
    /// A company or an agency: it works from the building, it is not the
    /// building. OSM puts it in operator:wikidata (Key:wikidata: the tag is
    /// about the feature), and the Heritage app reads a company's item in
    /// wikidata=* as the building's (its anomaly #15, Bundesrechenzentrum).
    Company,
}

impl ItemKind {
    /// The key that links an OSM object to the item.
    pub fn link_key(self) -> &'static str {
        if self == ItemKind::Company { "operator:wikidata" } else { "wikidata" }
    }
}

/// Classes under business or government agency whose OSM tags are at most
/// office=*: hotels, restaurants and shops are businesses too, but have tags
/// of their own and are the thing on the map. A designated monument is
/// always the thing.
pub fn item_kind(item: &WdItem, classes: &[&WdClass], class_tags: &[String]) -> ItemKind {
    let under = |root: &str| classes.iter().any(|c| c.excluded.iter().any(|e| e == root));
    if !item.heritage
        && (under("business") || under("government agency"))
        && class_tags.iter().all(|t| t.starts_with("office"))
    {
        ItemKind::Company
    } else if under("organization") {
        ItemKind::Organisation
    } else {
        ItemKind::Thing
    }
}

/// Public transport lines (route=bus, route_master=tram...) take network:wikidata.
pub fn is_line(class_tags: &[String]) -> bool {
    class_tags.iter().any(|t| t.starts_with("route=") || t.starts_with("route_master="))
}

/// Wikipedias by readership, roughly (Wikimedia page view statistics): without
/// a local article these are offered first, the rest alphabetically after
/// them. By article count Cebuano would lead, with bot-written stubs few read.
const READ_WIKIPEDIAS: &[&str] = &["en", "de", "fr", "es", "it", "ru", "ja", "zh", "pt", "pl", "nl"];

/// The item's articles as "lang:title": the area's language, then the most
/// read Wikipedias, then the rest.
fn wikipedia_values(item: &WdItem, primary_lang: &str) -> Vec<String> {
    let rank = |l: &str| {
        if l == primary_lang {
            0
        } else {
            READ_WIKIPEDIAS.iter().position(|r| *r == l).map_or(READ_WIKIPEDIAS.len() + 1, |i| i + 1)
        }
    };
    let mut all: Vec<(&String, &String)> = item.sitelinks.iter().collect();
    all.sort_by_key(|(l, _)| rank(l)); // stable: alphabetical within a rank
    all.into_iter().map(|(l, t)| format!("{l}:{t}")).collect()
}

pub fn proposed_tags(item: &WdItem, primary_lang: &str, kind: ItemKind, line: bool) -> Vec<ProposedTag> {
    let company = kind == ItemKind::Company;
    let mut out = vec![ProposedTag {
        key: kind.link_key().into(),
        value: item.qid.clone(),
        alternatives: vec![],
        default_on: true,
        ..Default::default()
    }];
    if !item.sitelinks.is_empty() {
        let all = wikipedia_values(item, primary_lang);
        // OSM wiki: link the article in the local language. Without one, English
        // is ticked too (most readers); other languages are offered unticked.
        let on = item.sitelinks.contains_key(primary_lang) || item.sitelinks.contains_key("en");
        let value = all[0].clone();
        out.push(ProposedTag {
            key: if company { "operator:wikipedia" } else { "wikipedia" }.into(),
            alternatives: all.into_iter().filter(|a| *a != value).collect(),
            value,
            default_on: on,
            ..Default::default()
        });
    }
    // The company's pictures, founders and parents say nothing about the building.
    if company {
        return out;
    }
    // OSM wiki: prefer the object's own Commons category over a single file.
    let mut commons: Vec<String> = Vec::new();
    if let Some(c) = &item.commons_category {
        commons.push(format!("Category:{c}"));
    }
    if let Some(f) = &item.image {
        commons.push(format!("File:{f}"));
    }
    if let Some(first) = commons.first().cloned() {
        out.push(ProposedTag {
            key: "wikimedia_commons".into(),
            value: first,
            alternatives: commons.into_iter().skip(1).collect(),
            default_on: true,
            ..Default::default()
        });
    }
    for (key, props, on) in SECONDARY {
        if *key == "network:wikidata" && !line {
            continue;
        }
        // The first property with values wins: "commemorates" says more
        // about a memorial than "depicts".
        let Some((prop, vals)) =
            props.iter().find_map(|p| item.claims.get(*p).filter(|v| !v.is_empty()).map(|v| (*p, v)))
        else {
            continue;
        };
        let year = now_year();
        let mut periods = BTreeMap::new();
        let mut ended = Vec::new();
        for v in vals {
            if let Some((start, end)) = item.claim_periods.get(&format!("{prop} {v}")) {
                let text = match (start, end) {
                    (Some(s), Some(e)) if s == e => format!("{s}"),
                    (Some(s), Some(e)) => format!("{s}–{e}"),
                    (Some(s), None) => format!("since {s}"),
                    (None, Some(e)) => format!("until {e}"),
                    (None, None) => continue,
                };
                periods.insert(v.clone(), text);
                if end.is_some_and(|e| e < year) {
                    ended.push(v.clone());
                }
            }
        }
        // Current ones first.
        let mut items: Vec<String> = vals.iter().filter(|v| !ended.contains(v)).cloned().collect();
        let current = items.len();
        items.extend(ended.iter().cloned());
        let (value, default_on) = if ended.is_empty() {
            // A long list is more likely a catalogue than the object's subject.
            (vals.join(";"), *on && vals.len() <= 3)
        } else {
            // The dates tell the current operator from the earlier ones.
            match current {
                0 => (items.join(";"), false),
                n => (items[..n].join(";"), n <= 3),
            }
        };
        let wiki_key = match *key {
            "operator:wikidata" => Some("operator:wikipedia"),
            "owner:wikidata" => Some("owner:wikipedia"),
            "network:wikidata" => Some("network:wikipedia"),
            _ => None,
        };
        out.push(ProposedTag {
            key: key.to_string(),
            value,
            alternatives: vec![],
            default_on,
            items,
            periods,
            ended,
            wiki_key: wiki_key.map(String::from),
        });
    }
    // A statue of Hunyadi named "Hunyadi János": subject:wikidata already says
    // it, name:etymology would only repeat it.
    let subject = out.iter().find(|t| t.key == "subject:wikidata").map(|t| t.value.clone());
    if let Some(e) = out.iter_mut().find(|t| t.key == "name:etymology:wikidata") {
        if subject.as_deref() == Some(e.value.as_str()) {
            e.default_on = false;
        }
    }
    out
}

fn now_year() -> i32 {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0);
    1970 + (days as f64 / 365.2425) as i32
}

/// Secondary OSM key, the Wikidata properties it comes from (in order of
/// preference), and whether it is ticked by default. Owners and operators
/// often keep historical values on Wikidata, so they start unticked unless
/// end times tell the current ones from the earlier ones.
const SECONDARY: &[(&str, &[&str], bool)] = &[
    ("name:etymology:wikidata", &["P138"], true),
    ("artist:wikidata", &["P170"], true),
    ("architect:wikidata", &["P84"], true),
    ("subject:wikidata", &["P547", "P180", "P921"], true),
    ("buried:wikidata", &["P119<"], true),
    ("operator:wikidata", &["P137"], false),
    ("owner:wikidata", &["P127"], false),
    // Lines only: "transport network", else "part of"; only values that are
    // transport networks are kept when fetching.
    ("network:wikidata", &["P16", "P361"], true),
];

/// Where an item without coordinates may be, from the place that puts it in
/// the area: inside that place's OSM outline, or near it when it is a street
/// or a building.
#[derive(Debug)]
enum Region {
    Inside(Vec<Vec<Coord>>),
    Near(Vec<Geometry>, f64),
}

impl Region {
    /// Any point of the object counts: a bus route or a stream that runs
    /// through the village is the village's too, wherever its middle lies.
    fn contains(&self, f: &Feature) -> bool {
        let mut points = std::iter::once(f.center).chain(vertices(&f.geom));
        match self {
            Region::Inside(rings) => points.any(|p| geom::polygon_contains(rings, &[], p)),
            Region::Near(gs, r) => points.any(|p| gs.iter().any(|g| geom::distance_m(g, p) <= *r)),
        }
    }
}

fn vertices(g: &Geometry) -> Box<dyn Iterator<Item = Coord> + '_> {
    match g {
        Geometry::Point(p) => Box::new(std::iter::once(*p)),
        Geometry::Line(l) => Box::new(l.iter().copied()),
        Geometry::Polygon(rs) | Geometry::Lines(rs) => Box::new(rs.iter().flatten().copied()),
    }
}

/// The region of container `q`; None for the analysed area itself or a place
/// nothing locates (then the whole area). A place without geometry hands over
/// to what contains it (P131).
fn container_region(
    q: &str,
    area_q: Option<&str>,
    wd: &WdData,
    features: &[Feature],
    by_wikidata: &HashMap<&str, Vec<usize>>,
    settings: &Settings,
    depth: usize,
) -> Option<Region> {
    if Some(q) == area_q || depth > 5 {
        return None;
    }
    if let Some(fs) = by_wikidata.get(q) {
        let rings: Vec<Vec<Coord>> = fs
            .iter()
            .filter_map(|&i| match &features[i].geom {
                Geometry::Polygon(r) => Some(r.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        if !rings.is_empty() {
            return Some(Region::Inside(rings));
        }
        // No outline: a street or a building holds what is at it. A point says
        // nothing of how far a place reaches (villages and neighbourhoods can be
        // large), nor do a mountain range's line or the pieces of a boundary the
        // extract cuts: what contains the place decides.
        if fs.iter().all(|&i| ["highway", "building"].iter().any(|k| features[i].tags.contains_key(*k))) {
            return Some(Region::Near(fs.iter().map(|&i| features[i].geom.clone()).collect(), settings.radius_m));
        }
    }
    // Not in OSM with an outline (a parish, a museum, a town outside the
    // extract): the place that contains it (P131), or the whole area.
    let c = wd.containers.get(q)?;
    c.parents.iter().find_map(|p| container_region(p, area_q, wd, features, by_wikidata, settings, depth + 1))
}

pub fn build_session(
    area: Area,
    features: Vec<Feature>,
    wd: &WdData,
    index: &FileIndex,
    settings: &Settings,
    keep: &HashSet<OsmRef>,
) -> Session {
    let grid = Grid::new(&features);
    let chains = Chains::new(&features);
    let by_ref: HashMap<OsmRef, usize> = features.iter().enumerate().map(|(i, f)| (f.osm, i)).collect();
    // Route -> its route_master; under two, the one with the route's ref
    // (Salgótarján's 63S routes are also in a master "63-63S").
    let mut master_of: HashMap<OsmRef, usize> = HashMap::new();
    for (i, f) in features.iter().enumerate() {
        for r in &f.routes {
            let route = OsmRef::relation(*r);
            let ref_of = |j: usize| features[j].tags.get("ref").cloned();
            let route_ref = by_ref.get(&route).and_then(|&j| ref_of(j));
            match master_of.get(&route) {
                Some(&m) if route_ref.is_some() && ref_of(m) == route_ref => {}
                _ => {
                    master_of.insert(route, i);
                }
            }
        }
    }
    // Streets mapped as a street relation, and waterways as a waterway
    // relation, are tagged on the relation only.
    let street_of = crate::model::whole_relations(&features);
    // Item -> objects naming it as their operator.
    let mut operators: HashMap<&str, Vec<OsmRef>> = HashMap::new();
    for f in &features {
        if let Some(v) = f.tags.get("operator:wikidata") {
            for q in v.split(';').map(str::trim) {
                operators.entry(q).or_default().push(f.osm);
            }
        }
    }
    let mut used: HashSet<usize> = HashSet::new();
    let mut items = Vec::new();
    let scorer = NameScorer::new(
        features
            .iter()
            .filter_map(|f| f.name())
            .chain(wd.items.iter().filter_map(|i| i.label.as_deref())),
    );

    let names = NameIndex::new(&features);
    // Item -> its Commons category, for duplicates that share one.
    let category_of: HashMap<&str, String> = wd
        .items
        .iter()
        .filter_map(|i| i.commons_category.as_deref().map(|c| (i.qid.as_str(), same_category(c))))
        .collect();
    let addresses = AddressIndex::new(&features);
    // subject:wikidata -> features, for memorials found by what they commemorate.
    let mut by_subject: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in features.iter().enumerate() {
        for q in f.tags.get("subject:wikidata").into_iter().flat_map(|v| v.split(';')).map(str::trim) {
            by_subject.entry(q).or_default().push(i);
        }
    }
    let mut by_wikidata: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in features.iter().enumerate() {
        for q in f.tags.get("wikidata").into_iter().flat_map(|v| v.split(';')) {
            by_wikidata.entry(q.trim()).or_default().push(i);
        }
    }
    let area_q = area.tags.get("wikidata").map(String::as_str);

    for item in &wd.items {
        let classes: Vec<&WdClass> = item.classes.iter().filter_map(|c| wd.classes.get(c)).collect();
        let class_labels = classes.iter().map(|c| c.label.clone().unwrap_or_else(|| c.qid.clone())).collect();
        let class_tags: Vec<String> = classes.iter().flat_map(|c| c.tags.iter().cloned()).collect();
        // Wikidata files services under "occurrence" ("bus route" is one);
        // there a class with OSM tags (P1282) wins. Paintings, people etc. stay out.
        let excluded_because = classes.iter().find_map(|c| {
            c.excluded
                .iter()
                .find(|e| match e.as_str() {
                    "occurrence" => c.tags.is_empty(),
                    "organization" => item.found_by_name,
                    "business" | "government agency" => false,
                    "settlement" | "structure" | "archaeological site" | "ruins" | "destroyed building" => false,
                    "geographical feature" | "protected area" | "embassy" | "consulate" | "transport network" => false,
                    "rolling stock" => false,
                    _ => true,
                })
                .cloned()
        });
        let kind = item_kind(item, &classes, &class_tags);
        // A line whose state of use says it ended runs no more: no route in OSM.
        let demolished = item.demolished || (item.ended && is_line(&class_tags));
        let under = |root: &str| classes.iter().any(|c| c.excluded.iter().any(|e| e == root));
        // Buildings and places: their remains count as the thing.
        let physical = kind != ItemKind::Company
            && ["structure", "settlement", "archaeological site", "ruins"].iter().any(|r| under(r));
        // P576 on a village is when it joined the town, on a monastery when
        // the order left: the place lives on as a suburb or a ruin. A
        // destroyed building does not, unless what is left is a ruin.
        let remains = kind != ItemKind::Company && ["structure", "archaeological site", "ruins"].iter().any(|r| under(r));
        let lives_on = demolished && physical && !(under("destroyed building") && !under("ruins"));
        let link_key = kind.link_key();
        let mut linked: Vec<OsmRef> = index.wikidata.get(&item.qid).cloned().unwrap_or_default();
        if kind == ItemKind::Company {
            // Linked the right way: operator:wikidata on the building.
            for r in operators.get(item.qid.as_str()).into_iter().flatten() {
                if !linked.contains(r) {
                    linked.push(*r);
                }
            }
        }
        for r in &linked {
            if let Some(&i) = by_ref.get(r) {
                used.insert(i);
            }
        }

        let mut radius = if is_big(&class_tags) { settings.big_radius_m } else { settings.radius_m };
        // GeoNames' points (the Lsjbot hills) are whole arc minutes, up to
        // ~1.1 km off, or simply misplaced (Homlajt-hegy, Nőtincs: 1.36 km).
        // Distance counts only beyond that error.
        let rounded = coarse_slack_m(&item.coords);
        let slack = if item.geonames_coords { rounded.max(GEONAMES_SLACK_M) } else { rounded };
        if slack > 0.0 {
            radius = radius.max(slack + 400.0);
        }
        let located = !item.coords.is_empty();
        // With coordinates: everything nearby. Without: anything in the area
        // sharing a rare name word or the street address.
        let pool: Vec<usize> = if located {
            grid.near(geom::bbox_of(item.coords.iter()).buffered(radius))
        } else {
            let mut v = names.lookup(&item.names, &scorer);
            if let Some(a) = &item.address {
                v.extend(addresses.lookup(a));
            }
            for q in item.claims.get("P547").into_iter().flatten() {
                v.extend(by_subject.get(q.as_str()).into_iter().flatten().copied());
            }
            if item.claims.contains_key("P138") {
                v.extend((0..features.len()).filter(|&i| namesake_hit(item, &features[i], &wd.entity_labels).is_some()));
            }
            // Placed through a village, a suburb or a street: only what lies
            // there (Catholic church of village A, not of village B).
            if let Some(region) = item
                .located_via
                .as_deref()
                .and_then(|q| container_region(q, area_q, wd, &features, &by_wikidata, settings, 0))
            {
                v.retain(|&i| region.contains(&features[i]));
            }
            v.extend(item.osm_ids.iter().filter_map(|r| by_ref.get(r).copied()));
            v
        };
        let mut pool: Vec<usize> = pool.into_iter().map(|i| street_of.get(&features[i].osm).copied().unwrap_or(i)).collect();
        pool.sort_unstable();
        pool.dedup();
        let mut cands: Vec<Candidate> = Vec::new();
        let mut twins: Vec<Twin> = Vec::new();
        if linked.is_empty() && excluded_because.is_none() {
            for i in pool {
                let f = &features[i];
                let d = located
                    .then(|| item.coords.iter().map(|c| geom::distance_m(&f.geom, *c)).fold(f64::INFINITY, f64::min));
                // Already linked to some other item: not ours to change. A
                // building with its own item can still get its operator. A
                // building whose item is the office it houses is open to the
                // building's own item: the office moves to operator:wikidata
                // (Zemlinszky Rezső út 9, w547714047, Peter, 10 December).
                let moves = f
                    .tags
                    .get("wikidata")
                    .filter(|q| {
                        link_key == "wikidata"
                            && remains
                            && **q != item.qid
                            && settings.housed.contains(&f.osm)
                            && f.tags.get("operator:wikidata").is_none_or(|o| o == *q)
                    })
                    .cloned();
                if f.tags.contains_key(link_key) && moves.is_none() {
                    let other = f.tags.get("wikidata").filter(|q| **q != item.qid);
                    // Label against name, nothing else: Sopron's node has
                    // name:la=Scarbantia and is no duplicate of the Roman town.
                    let same_name = item
                        .label
                        .as_deref()
                        .zip(f.name())
                        .is_some_and(|(l, n)| scorer.similarity(l, n) >= 0.9);
                    // Or both items name one Commons category: the ruins of
                    // Pásztó's abbey carry Q867639 and are named "Középkori
                    // kolostor romjai"; Q20439881 has the same category
                    // (Peter, 14 December).
                    let category = other
                        .and_then(|q| category_of.get(q.as_str()))
                        .filter(|c| item.commons_category.as_deref().is_some_and(|m| same_category(m) == **c))
                        .and(item.commons_category.clone());
                    if let Some(q) = other.filter(|_| (same_name || category.is_some()) && d.is_none_or(|d| d <= radius)) {
                        twins.push(Twin { osm: f.osm, qid: q.clone(), category: category.filter(|_| !same_name) });
                        used.insert(i);
                    }
                    continue;
                }
                let pointed = item.osm_ids.contains(&f.osm);
                if d.is_some_and(|d| d > radius) && !pointed {
                    continue;
                }
                let addr = item.address.as_deref().is_some_and(|a| address_matches(a, f));
                let mut best_name = (0.0, None);
                for n in feature_names(f) {
                    // "Az egykori Karancs Szálló" is the Karancs Szálló; the
                    // name as written counts too ("Volt egyszer egy…" is a pub).
                    let bare = crate::names::without_former(n);
                    for wn in &item.names {
                        let s = bare.as_deref().map_or(0.0, |b| scorer.similarity(wn, b)).max(scorer.similarity(wn, n));
                        if s > best_name.0 {
                            best_name = (s, Some(n.to_string()));
                        }
                    }
                }
                // A street relation has no highway=*, nor has every waterway
                // relation waterway=*; its ways tell what it is.
                let (ts, tag_hit) = if f.is_street_relation() || !f.stream_ways.is_empty() && !f.tags.contains_key("waterway") {
                    f.whole_ways()
                        .iter()
                        .filter_map(|w| by_ref.get(&OsmRef::way(*w)))
                        .map(|&j| type_score(&class_tags, &features[j]))
                        .max_by(|a, b| a.0.total_cmp(&b.0))
                        .unwrap_or((0.0, None))
                } else {
                    type_score(&class_tags, f)
                };
                // A living quarter is no ruin; a deserted village may be one.
                let (ts, tag_hit) = if (remains || (physical && demolished)) && ts < 1.0 {
                    let r = ruins_score(&class_tags, f);
                    if r.0 > ts { r } else { (ts, tag_hit) }
                } else {
                    (ts, tag_hit)
                };
                // "13-as busz" on Wikidata, ref=13 on the route: a ref is only
                // meaningful together with a fitting type.
                let ref_hit = ts >= 1.0 && ref_matches(&item.names, f);
                if ref_hit && best_name.0 < 0.85 {
                    best_name = (0.85, f.tags.get("ref").cloned());
                }
                // The item commemorates (P547) what the object's subject:wikidata
                // names: as good as a near name, if the type fits at all
                // (December 8. emlékmű, Salgótarján: no coordinates, a name
                // unlike "1956.December 8-i sortűz emlékhelye").
                let subject_hit = ts >= 0.6 && same_subject(item, f);
                if subject_hit && best_name.0 < 0.85 {
                    best_name = (0.85, f.name().map(String::from));
                }
                // Named after (P138) the one the object's name names, when the
                // type fits: "Preĝejo apostolo Sankta Andreo" (only an
                // Esperanto label, no coordinates) is the "Szent András apostol
                // templom" (Zagyvaróna, 10 December). Only without coordinates.
                let namesake = if d.is_none() && ts >= 1.0 { namesake_hit(item, f, &wd.entity_labels) } else { None };
                if namesake.is_some() && best_name.0 < 0.8 {
                    best_name = (0.8, f.name().map(String::from));
                }
                // From over the boundary: only the same name on a fitting object
                // (Szanda's item found Szanda's postal-code boundary from Bercel).
                if item.outside && !(best_name.0 >= 0.9 && ts >= 1.0) {
                    continue;
                }
                let wiki = wikipedia_matches(f, item);
                let d_eff = d.map(|d| (d - slack).max(0.0));
                let plausible = match d_eff {
                    Some(d) => best_name.0 >= 0.6 || (ts >= 1.0 && d <= 30.0) || addr,
                    // Known only by its label: the name must be equal and the class must
                    // fit the object specifically, or every "Ady Endre" would match.
                    None if item.found_by_name => best_name.0 >= 0.95 && ts >= 1.0,
                    // No distance to lean on: the name or the address has to carry it.
                    None => best_name.0 >= 0.7 || (addr && ts >= 0.6),
                };
                if !(pointed || wiki || plausible || subject_hit || namesake.is_some()) {
                    continue;
                }
                let mut score = match d_eff {
                    Some(d) => {
                        let dist_score = if d <= 0.0 { 1.0 } else { (-d / 80.0).exp() };
                        0.55 * best_name.0 + 0.25 * ts + 0.20 * dist_score
                    }
                    None => 0.6 * best_name.0 + 0.25 * ts + if addr { 0.15 } else { 0.0 },
                };
                let mut reasons = Vec::new();
                if pointed {
                    score = 1.0;
                    reasons.push("Wikidata links this OSM element".to_string());
                }
                if wiki {
                    score = (score + 0.4).min(1.0);
                    reasons.push("same Wikipedia article".to_string());
                }
                if let Some(t) = tag_hit {
                    reasons.push(format!("type fits ({t})"));
                } else if !class_tags.is_empty() {
                    reasons.push("type does not fit".to_string());
                }
                if best_name.0 > 0.0 {
                    reasons.push(format!("name {:.0}%", best_name.0 * 100.0));
                }
                if addr {
                    reasons.push("same street address".to_string());
                }
                if ref_hit {
                    reasons.push(format!("ref {} in the name", f.tags.get("ref").map(|s| s.as_str()).unwrap_or("")));
                }
                if let Some(n) = &namesake {
                    reasons.push(format!("named after the same ({n})"));
                }
                if subject_hit {
                    reasons.push(format!("commemorates the same ({})", f.tags.get("subject:wikidata").map(|s| s.as_str()).unwrap_or("")));
                }
                reasons.push(match d {
                    Some(d) if d <= 0.0 && item.article_point.is_some() => {
                        "the point of its Wikipedia article is inside; Wikidata has no coordinates".to_string()
                    }
                    Some(d) if d <= 0.0 => "point is inside".to_string(),
                    Some(d) if item.article_point.is_some() => {
                        format!("{d:.0} m from the point of its Wikipedia article; Wikidata has no coordinates")
                    }
                    Some(d) if item.geonames_coords => format!("{d:.0} m away; Wikidata's point is from GeoNames, often a kilometre off"),
                    Some(d) if slack > 0.0 => format!("{d:.0} m away; Wikidata's point is rounded to whole arc minutes"),
                    Some(d) => format!("{d:.0} m away"),
                    None if item.found_by_name => "same name; no location on Wikidata".to_string(),
                    None => "no coordinates on Wikidata".to_string(),
                });
                let members: Vec<OsmRef> = chains
                    .chain(&features, i)
                    .into_iter()
                    .filter(|&j| !features[j].tags.contains_key(link_key) || (j == i && moves.is_some()))
                    .map(|j| features[j].osm)
                    .collect();
                if let Some(q) = &moves {
                    reasons.push(format!("its wikidata, {q}, is what it houses: it moves to operator:wikidata"));
                }
                let optional = if stop_kind(f).is_some() { members.iter().copied().filter(|m| *m != f.osm).collect() } else { vec![] };
                cands.push(Candidate {
                    primary: f.osm,
                    members,
                    optional,
                    score,
                    distance_m: d,
                    name_score: best_name.0,
                    matched_name: best_name.1,
                    type_score: ts,
                    reasons,
                    moves,
                });
            }
        }
        cands.sort_by(|a, b| {
            let da = a.distance_m.unwrap_or(f64::INFINITY);
            let db = b.distance_m.unwrap_or(f64::INFINITY);
            b.score.total_cmp(&a.score).then(da.total_cmp(&db))
        });
        lift_to_masters(&mut cands, &features, &master_of, link_key);
        drop_routes_under_masters(&mut cands, &features, &by_ref);
        // Pieces of one street show up once, under their best piece.
        let mut seen_members: HashSet<OsmRef> = HashSet::new();
        cands.retain(|c| {
            if c.members.iter().any(|m| seen_members.contains(m)) {
                return false;
            }
            seen_members.extend(c.members.iter().copied());
            true
        });
        cands.truncate(8);
        for c in &cands {
            for m in &c.members {
                used.insert(by_ref[m]);
            }
        }

        let status = if !linked.is_empty() {
            ItemStatus::Linked
        } else if excluded_because.is_some() {
            ItemStatus::Excluded
        } else if demolished && (!lives_on || cands.is_empty()) {
            ItemStatus::Demolished
        } else if cands.is_empty() {
            ItemStatus::NoCandidate
        } else {
            let best = cands[0].score;
            // A stop item goes on the stop positions (Budapest, Vienna); the
            // same stop's platforms and stop_area are no rival to them.
            let top = &features[by_ref[&cands[0].primary]];
            let same_stop = |c: &Candidate| {
                let f = &features[by_ref[&c.primary]];
                stop_kind(top).is_some_and(|(k, _)| k == "stop_position")
                    && (stop_kind(f).is_some() || f.tags.get("public_transport").is_some_and(|p| p == "stop_area"))
                    && f.name() == top.name()
                    && crate::geom::haversine_m(f.center, top.center) <= STOP_SPREAD_M
            };
            // A part inside the top candidate's outline, named less fully, is
            // a piece of the whole: the flagpole "Országzászló" inside the
            // memorial site "Országzászló Emlékhely" (Salgótarján).
            let part_of_top = |c: &Candidate| {
                let f = &features[by_ref[&c.primary]];
                let Geometry::Polygon(rings) = &top.geom else { return false };
                c.name_score < cands[0].name_score
                    && c.type_score <= cands[0].type_score
                    && f.osm != top.osm
                    && crate::geom::polygon_contains(rings, &[], f.center)
            };
            let second = cands.iter().skip(1).find(|c| !same_stop(c) && !part_of_top(c)).map(|c| c.score).unwrap_or(0.0);
            // A match on the name alone is never more than a lead. Nor is one
            // whose namesake nearby already carries another item.
            // Nor is a dissolved village or monastery: whether the suburb or
            // the ruin is the same thing is for a person to say.
            // Nor is an item placed only by its article whose class does not say
            // it is a place at all.
            if best >= 0.7
                && best - second >= 0.12
                && !item.found_by_name
                && twins.is_empty()
                && !demolished
                && !item.place_unsure
                && cands[0].moves.is_none()
            {
                ItemStatus::Suggested
            } else {
                ItemStatus::Ambiguous
            }
        };
        // A same-named item with nothing fitting here is just a homonym.
        if item.found_by_name && cands.is_empty() {
            continue;
        }
        // A GeoNames point over the boundary with nothing here belongs to the
        // neighbour.
        if item.outside && cands.is_empty() && !linked.iter().any(|r| by_ref.contains_key(r)) {
            continue;
        }
        let proposed = proposed_tags(item, &settings.primary_lang, kind, is_line(&class_tags));
        let mut target_ix: Vec<usize> = linked
            .iter()
            .filter_map(|r| by_ref.get(r).map(|&i| street_of.get(r).copied().unwrap_or(i)))
            .collect();
        // A stop linked in one direction only: the others are offered too.
        let mut optional_ix: Vec<usize> = Vec::new();
        for &i in &target_ix {
            if stop_kind(&features[i]).is_some() {
                for j in chains.chain(&features, i) {
                    if !features[j].tags.contains_key(link_key) && !target_ix.contains(&j) && !used.contains(&j) {
                        optional_ix.push(j);
                    }
                }
            }
        }
        optional_ix.sort_unstable();
        optional_ix.dedup();
        target_ix.extend(&optional_ix);
        target_ix.sort_unstable();
        target_ix.dedup();
        for &i in &target_ix {
            used.insert(i);
        }
        let targets: Vec<OsmRef> = target_ix.iter().map(|&i| features[i].osm).collect();
        let optional_targets: Vec<OsmRef> = optional_ix.iter().map(|&i| features[i].osm).collect();
        let lacks = |k: &str| target_ix.iter().any(|&i| !features[i].tags.contains_key(k));
        let mut missing: Vec<String> = proposed.iter().filter(|p| lacks(&p.key)).map(|p| p.key.clone()).collect();
        // operator:wikipedia and the like, when every operator has an article.
        for p in &proposed {
            if let Some(k) = &p.wiki_key {
                let all = !p.value.is_empty() && p.value.split(';').all(|q| wd.entity_wikipedia.contains_key(q));
                if all && lacks(k) {
                    missing.push(k.clone());
                }
            }
        }
        items.push(MatchItem {
            proposed,
            missing,
            targets,
            optional_targets,
            kind,
            twins,
            item: item.clone(),
            class_labels,
            status,
            excluded_because,
            linked,
            candidates: cands,
        });
    }

    demote_shared_suggestions(&mut items);

    let feature_count = features.len();
    let mut out = BTreeMap::new();
    for (i, f) in features.into_iter().enumerate() {
        if used.contains(&i) || keep.contains(&f.osm) {
            out.insert(f.osm, f);
        }
    }
    Session {
        area,
        primary_lang: settings.primary_lang.clone(),
        items,
        features: out,
        feature_count,
        extract_timestamp: index.timestamp.clone(),
        entity_labels: wd.entity_labels.clone(),
        entity_wikipedia: wd.entity_wikipedia.clone(),
        tag_suggestions: Vec::new(),
        new_items: Vec::new(),
        named: Vec::new(),
        type_items: Vec::new(),
    }
}

/// When one element is the clear pick for several items (two statues of the
/// same saint), only the far better one stays suggested.
fn demote_shared_suggestions(items: &mut [MatchItem]) {
    let mut by_primary: HashMap<OsmRef, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.status == ItemStatus::Suggested {
            by_primary.entry(it.candidates[0].primary).or_default().push(i);
        }
    }
    for (_, mut idx) in by_primary {
        if idx.len() < 2 {
            continue;
        }
        idx.sort_by(|a, b| items[*b].candidates[0].score.total_cmp(&items[*a].candidates[0].score));
        let lead = items[idx[0]].candidates[0].score - items[idx[1]].candidates[0].score;
        let keep = if lead >= 0.12 { 1 } else { 0 };
        for &i in &idx[keep..] {
            items[i].status = ItemStatus::Ambiguous;
        }
    }
}

/// The item commemorates (P547) one of the object's subject:wikidata.
/// The item's namesake (P138) named by the object: its name:etymology:wikidata,
/// or its name holding the namesake's whole label in the area's language. A
/// label of one word ("Mária", "Petőfi") names too many: two words at least.
/// Returns the namesake's label.
fn namesake_hit(item: &WdItem, f: &Feature, labels: &HashMap<String, String>) -> Option<String> {
    let qs = item.claims.get("P138")?;
    let etym: Vec<&str> = f.tags.get("name:etymology:wikidata").map(|v| v.split(';').map(str::trim).collect()).unwrap_or_default();
    let name = format!(" {} ", crate::text::normalize(f.name()?));
    qs.iter().find_map(|q| {
        let label = labels.get(q)?;
        let l = crate::text::normalize(label);
        let hit = etym.contains(&q.as_str()) || (l.split(' ').count() >= 2 && name.contains(&format!(" {l} ")));
        hit.then(|| label.clone())
    })
}

fn same_subject(item: &WdItem, f: &Feature) -> bool {
    let Some(subjects) = f.tags.get("subject:wikidata") else { return false };
    let qs: Vec<&str> = subjects.split(';').map(str::trim).collect();
    item.claims.get("P547").is_some_and(|v| v.iter().any(|q| qs.contains(&q.as_str())))
}

fn ref_matches(names: &[String], f: &Feature) -> bool {
    let Some(r) = f.tags.get("ref") else { return false };
    r.split(';').map(normalize).filter(|r| !r.is_empty()).any(|r| {
        let r = format!(" {r} ");
        names.iter().any(|n| format!(" {} ", normalize(n)).contains(&r))
    })
}

/// A line goes on its route master, never on one direction or on the
/// directions together: Salgótarján's masters carry name=4 and no ref, so the
/// item "4-es busz" found only the routes (10 December). A master that
/// already carries another item is left alone.
fn lift_to_masters(cands: &mut [Candidate], features: &[Feature], master_of: &HashMap<OsmRef, usize>, link_key: &str) {
    for c in cands.iter_mut() {
        // Only a direction route: Salgótarján's "63-63S" holds the masters of 63 and 63S.
        let is_route = features.iter().find(|f| f.osm == c.primary).is_some_and(|f| f.tags.get("type").is_some_and(|t| t == "route"));
        if !is_route {
            continue;
        }
        let Some(&m) = master_of.get(&c.primary) else { continue };
        let master = &features[m];
        if master.tags.contains_key(link_key) {
            continue;
        }
        // The same line only: Budapest's 87A routes sit in the master of 87.
        // A master without a ref names the line (Salgótarján: name=4).
        let route_ref = features.iter().find(|f| f.osm == c.primary).and_then(|f| f.tags.get("ref")).map(|r| normalize(r));
        let master_ref = master.tags.get("ref").or_else(|| master.tags.get("name")).map(|r| normalize(r));
        if route_ref.is_some() && master_ref.is_some() && route_ref != master_ref {
            continue;
        }
        c.primary = master.osm;
        c.members = vec![master.osm];
        c.optional = Vec::new();
        c.reasons.push("on its route master".to_string());
    }
}

/// A line's direction routes are members of its route_master; when the
/// master is a candidate, the routes are only noise.
fn drop_routes_under_masters(cands: &mut Vec<Candidate>, features: &[Feature], by_ref: &HashMap<OsmRef, usize>) {
    let tag = |c: &Candidate, k: &str| features[by_ref[&c.primary]].tags.get(k).cloned();
    let masters: Vec<(Option<String>, Option<String>)> = cands
        .iter()
        .filter(|c| tag(c, "type").as_deref() == Some("route_master"))
        .map(|c| (tag(c, "route_master"), tag(c, "ref")))
        .collect();
    if masters.is_empty() {
        return;
    }
    cands.retain(|c| {
        tag(c, "type").as_deref() != Some("route") || !masters.contains(&(tag(c, "route"), tag(c, "ref")))
    });
}

/// Word -> features whose names contain it, for items without coordinates.
struct NameIndex {
    words: HashMap<String, Vec<usize>>,
}

impl NameIndex {
    fn new(features: &[Feature]) -> Self {
        let mut words: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in features.iter().enumerate() {
            for n in feature_names(f).chain(f.tags.get("ref").map(|s| s.as_str())) {
                for w in normalize(n).split(' ').filter(|w| !w.is_empty()) {
                    let v = words.entry(w.to_string()).or_default();
                    if v.last() != Some(&i) {
                        v.push(i);
                    }
                }
            }
        }
        NameIndex { words }
    }

    /// Features sharing a rare word with any of the names. Common words
    /// ("utca", "templom") would pull in half the town, so each name
    /// contributes only its rarest words.
    fn lookup(&self, names: &[String], scorer: &NameScorer) -> Vec<usize> {
        let common = (scorer.docs() / 100).max(25);
        let mut out = Vec::new();
        for n in names {
            let mut ws: Vec<String> = normalize(n).split(' ').filter(|w| w.len() > 1 || w.chars().all(|c| c.is_ascii_digit())).map(String::from).collect();
            ws.sort_by_key(|w| scorer.df(w));
            ws.dedup();
            for (k, w) in ws.iter().enumerate() {
                // Every uncommon word, and at least the rarest one.
                if k > 0 && scorer.df(w) > common {
                    continue;
                }
                if let Some(v) = self.words.get(w) {
                    out.extend(v.iter().copied().take(500));
                }
            }
        }
        out
    }
}

/// Normalised addr:street -> features with that street and a house number.
struct AddressIndex {
    streets: HashMap<String, Vec<usize>>,
}

impl AddressIndex {
    fn new(features: &[Feature]) -> Self {
        let mut streets: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in features.iter().enumerate() {
            if let (Some(st), true) = (f.tags.get("addr:street"), f.tags.contains_key("addr:housenumber")) {
                streets.entry(normalize(st)).or_default().push(i);
            }
        }
        AddressIndex { streets }
    }

    fn lookup(&self, address: &str) -> Vec<usize> {
        let a = format!(" {} ", normalize(address));
        self.streets
            .iter()
            .filter(|(st, _)| a.contains(&format!(" {st} ")))
            .flat_map(|(_, v)| v.iter().copied())
            .collect()
    }
}

/// "9400 Sopron, Fő tér 8." matches addr:street=Fő tér + addr:housenumber=8.
fn address_matches(address: &str, f: &Feature) -> bool {
    let (Some(st), Some(hn)) = (f.tags.get("addr:street"), f.tags.get("addr:housenumber")) else { return false };
    let a = format!(" {} ", normalize(address));
    let (st, hn) = (normalize(st), normalize(hn));
    if st.is_empty() || hn.is_empty() {
        return false;
    }
    match a.find(&format!(" {st} ")) {
        Some(pos) => a[pos + st.len() + 1..].starts_with(&format!(" {hn} ")),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wikidata::Container;

    fn feature(tags: &[(&str, &str)]) -> Feature {
        Feature {
            osm: OsmRef::node(1),
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [0.0, 0.0],
            bbox: BBox::empty(),
            geom: Geometry::Point([0.0, 0.0]),
            ends: None,
            street_ways: Vec::new(),
            stream_ways: Vec::new(),
            routes: Vec::new(),
        }
    }

    /// Zagyvaróna, 10 December: Q85983082 is named after Andrew the Apostle.
    #[test]
    fn namesake_in_the_name() {
        let mut it = WdItem { qid: "Q85983082".into(), ..Default::default() };
        it.claims.insert("P138".into(), vec!["Q43399".into()]);
        let labels: HashMap<String, String> =
            [("Q43399".to_string(), "András apostol".to_string()), ("Q1".to_string(), "Mária".to_string())].into();
        let church = feature(&[("name", "Szent András apostol templom")]);
        assert_eq!(namesake_hit(&it, &church, &labels).as_deref(), Some("András apostol"));
        assert!(namesake_hit(&it, &feature(&[("name", "Andrássy út")]), &labels).is_none());
        assert!(namesake_hit(&it, &feature(&[("name", "Templom"), ("name:etymology:wikidata", "Q43399")]), &labels).is_some());
        // One word names too many things.
        it.claims.insert("P138".into(), vec!["Q1".into()]);
        assert!(namesake_hit(&it, &feature(&[("name", "Mária templom")]), &labels).is_none());
    }

    #[test]
    fn same_subject_memorial() {
        // December 8. emlékmű (Q142434719) and the node of the 1956 volley's memorial.
        let mut it = WdItem { qid: "Q142434719".into(), ..Default::default() };
        let f = feature(&[("historic", "memorial"), ("subject:wikidata", "Q1;Q27502491")]);
        assert!(!same_subject(&it, &f), "without P547");
        it.claims.insert("P547".into(), vec!["Q27502491".into()]);
        assert!(same_subject(&it, &f));
        assert!(!same_subject(&it, &feature(&[("historic", "memorial"), ("subject:wikidata", "Q5")])));
    }

    #[test]
    fn secondary_tags() {
        let mut it = WdItem { qid: "Q1".into(), ..Default::default() };
        it.claims.insert("P138".into(), vec!["Q9".into()]);
        it.claims.insert("P180".into(), vec!["Q9".into()]);
        it.claims.insert("P547".into(), vec!["Q7".into()]);
        it.claims.insert("P170".into(), vec!["Q2".into(), "Q3".into()]);
        it.claims.insert("P137".into(), vec!["Q4".into()]);
        let tags = proposed_tags(&it, "hu", ItemKind::Thing, false);
        let get = |k: &str| tags.iter().find(|t| t.key == k).map(|t| (t.value.as_str(), t.default_on));
        assert_eq!(get("artist:wikidata"), Some(("Q2;Q3", true)));
        // "commemorates" wins over "depicts".
        assert_eq!(get("subject:wikidata"), Some(("Q7", true)));
        assert_eq!(get("name:etymology:wikidata"), Some(("Q9", true)));
        assert_eq!(get("operator:wikidata"), Some(("Q4", false)));
        it.claims.remove("P547");
        let tags = proposed_tags(&it, "hu", ItemKind::Thing, false);
        let etym = tags.iter().find(|t| t.key == "name:etymology:wikidata").unwrap();
        assert!(!etym.default_on, "same as subject:wikidata");
    }

    #[test]
    fn placed_through_a_village() {
        // Two villages side by side, each with its Catholic church.
        let square = |x: f64| vec![[x, 0.0], [x + 0.01, 0.0], [x + 0.01, 0.01], [x, 0.01], [x, 0.0]];
        let village = |q: &str, x: f64| Feature {
            geom: Geometry::Polygon(vec![square(x)]),
            center: [x + 0.005, 0.005],
            ..feature(&[("boundary", "administrative"), ("wikidata", q)])
        };
        let church = |x: f64| Feature { center: [x + 0.005, 0.005], geom: Geometry::Point([x + 0.005, 0.005]), ..feature(&[]) };
        let county = Feature { center: [0.0, 0.0], ..feature(&[("place", "county"), ("wikidata", "QK")]) };
        let features = vec![village("QA", 0.0), village("QB", 0.02), church(0.0), church(0.02), county];
        let mut by_wikidata: HashMap<&str, Vec<usize>> = HashMap::new();
        by_wikidata.insert("QA", vec![0]);
        by_wikidata.insert("QB", vec![1]);
        by_wikidata.insert("QK", vec![4]);
        let mut wd = WdData {
            items: vec![],
            containers: HashMap::new(),
            classes: HashMap::new(),
            entity_labels: HashMap::new(),
            entity_wikipedia: HashMap::new(),
            endpoint: crate::wikidata::Endpoint::QLever,
        };
        let s = Settings::default();
        let region = |q: &str, wd: &WdData| container_region(q, Some("QD"), wd, &features, &by_wikidata, &s, 0);
        let a = region("QA", &wd).unwrap();
        assert!(a.contains(&features[2]), "village A's church");
        assert!(!a.contains(&features[3]), "not village B's");
        // A bus route from village B ending in village A: its middle is outside A, it still runs through.
        let route = Feature {
            center: [0.025, 0.005],
            geom: Geometry::Line(vec![[0.035, 0.005], [0.005, 0.005]]),
            ..feature(&[("type", "route")])
        };
        assert!(a.contains(&route), "a line through the village");
        // The analysed area itself places anywhere, and so does a county known
        // only by its point (Baranya placing Patacsi-vízfolyás in the Pécs district).
        assert!(region("QD", &wd).is_none());
        assert!(region("QK", &wd).is_none());
        // A parish with no geometry hands over to its village (P131).
        wd.containers.insert("QP".into(), Container { parents: vec!["QB".into()] });
        let p = region("QP", &wd).unwrap();
        assert!(p.contains(&features[3]) && !p.contains(&features[2]));
        // A neighbourhood known only by its point: its village's outline, however
        // far from the point (and a gallery placed in it: the same).
        let mut features = features;
        features.push(Feature { center: [0.001, 0.001], ..feature(&[("place", "neighbourhood"), ("wikidata", "QN")]) });
        by_wikidata.insert("QN", vec![5]);
        wd.containers.insert("QN".into(), Container { parents: vec!["QA".into()] });
        wd.containers.insert("QG".into(), Container { parents: vec!["QN".into()] });
        let region = |q: &str, wd: &WdData| container_region(q, Some("QD"), wd, &features, &by_wikidata, &s, 0);
        for q in ["QN", "QG"] {
            let r = region(q, &wd).unwrap();
            assert!(r.contains(&features[2]) && !r.contains(&features[3]), "{q}");
        }
        // A point with nothing around it known: the whole area.
        wd.containers.insert("QC".into(), Container { parents: vec![] });
        assert!(region("QC", &wd).is_none());
    }

    #[test]
    fn a_line_goes_on_its_route_master() {
        // Salgótarján's bus 4: master r8357152 (name=4, no ref) over r5384334 and r8357133.
        let rel = |id: i64, tags: &[(&str, &str)]| Feature { osm: OsmRef::relation(id), ..feature(tags) };
        let mut master = rel(8357152, &[("type", "route_master"), ("route_master", "bus"), ("name", "4")]);
        // 87A's route inside the master of 87 (Budapest) stays a route; see below.
        master.routes = vec![5384334, 8357133];
        let features = vec![
            master,
            rel(5384334, &[("type", "route"), ("route", "bus"), ("ref", "4")]),
            rel(8357133, &[("type", "route"), ("route", "bus"), ("ref", "4")]),
        ];
        let master_of: HashMap<OsmRef, usize> =
            features.iter().enumerate().flat_map(|(i, f)| f.routes.iter().map(move |r| (OsmRef::relation(*r), i))).collect();
        let cand = |primary: OsmRef, members: Vec<OsmRef>| Candidate {
            primary,
            members,
            optional: vec![],
            score: 0.76,
            distance_m: None,
            name_score: 0.85,
            matched_name: Some("4".into()),
            type_score: 1.0,
            reasons: vec![],
            moves: None,
        };
        let mut cands = vec![cand(OsmRef::relation(8357133), vec![OsmRef::relation(8357133), OsmRef::relation(5384334)])];
        lift_to_masters(&mut cands, &features, &master_of, "wikidata");
        assert_eq!(cands[0].primary, OsmRef::relation(8357152));
        assert_eq!(cands[0].members, vec![OsmRef::relation(8357152)]);
        // A master stays itself, even inside another master (63-63S holds 63 and 63S).
        let mut outer = rel(8357160, &[("type", "route_master"), ("route_master", "bus"), ("ref", "63-63S")]);
        outer.routes = vec![8357152];
        let mut with_outer = features.clone();
        with_outer.push(outer);
        let master_of2: HashMap<OsmRef, usize> =
            with_outer.iter().enumerate().flat_map(|(i, f)| f.routes.iter().map(move |r| (OsmRef::relation(*r), i))).collect();
        let mut cands2 = vec![cand(OsmRef::relation(8357152), vec![OsmRef::relation(8357152)])];
        lift_to_masters(&mut cands2, &with_outer, &master_of2, "wikidata");
        assert_eq!(cands2[0].primary, OsmRef::relation(8357152));
        // Another line's master: 87A's route in the master of 87.
        let mut m87 = rel(412252, &[("type", "route_master"), ("route_master", "bus"), ("ref", "87")]);
        m87.routes = vec![412234];
        let fs87 = vec![m87, rel(412234, &[("type", "route"), ("route", "bus"), ("ref", "87A")])];
        let mo87: HashMap<OsmRef, usize> = [(OsmRef::relation(412234), 0)].into();
        let mut c87 = vec![cand(OsmRef::relation(412234), vec![OsmRef::relation(412234)])];
        lift_to_masters(&mut c87, &fs87, &mo87, "wikidata");
        assert_eq!(c87[0].primary, OsmRef::relation(412234));
        // A master with another item keeps its hands off: the routes stay.
        let mut features = features;
        features[0].tags.insert("wikidata".into(), "Q1".into());
        let mut cands = vec![cand(OsmRef::relation(8357133), vec![OsmRef::relation(8357133)])];
        lift_to_masters(&mut cands, &features, &master_of, "wikidata");
        assert_eq!(cands[0].primary, OsmRef::relation(8357133));
    }

    #[test]
    fn coarse_coordinates() {
        // Isten-hegy (Q26232450): 47°53′N 19°25′E from GeoNames.
        let s = coarse_slack_m(&[[19.416666666667, 47.883333333333]]);
        assert!((1000.0..1200.0).contains(&s), "{s}");
        assert_eq!(coarse_slack_m(&[[19.404881, 47.8807938]]), 0.0);
        assert_eq!(coarse_slack_m(&[[19.416666666667, 47.883333333333], [19.404881, 47.8807938]]), 0.0);
    }

    #[test]
    fn wikipedia_without_local_article() {
        let mut it = WdItem { qid: "Q26233656".into(), ..Default::default() };
        for (l, t) in [("ceb", "Asszonytó"), ("eo", "Asszony-tó"), ("de", "Asszony-tó"), ("en", "Asszony Lake")] {
            it.sitelinks.insert(l.into(), t.into());
        }
        let wp = |it: &WdItem, lang: &str| {
            proposed_tags(it, lang, ItemKind::Thing, false).into_iter().find(|t| t.key == "wikipedia").unwrap()
        };
        let t = wp(&it, "hu");
        assert_eq!(t.value, "en:Asszony Lake");
        assert!(t.default_on, "English without a local article");
        assert_eq!(t.alternatives, vec!["de:Asszony-tó", "ceb:Asszonytó", "eo:Asszony-tó"]);
        let t = wp(&it, "eo");
        assert_eq!(t.value, "eo:Asszony-tó");
        assert!(t.default_on);
        it.sitelinks.remove("en");
        let t = wp(&it, "hu");
        assert_eq!(t.value, "de:Asszony-tó");
        assert!(!t.default_on, "neither local nor English");
    }

    #[test]
    fn companies_are_operators() {
        let class = |q: &str, root: &str, tags: &[&str]| WdClass {
            qid: q.into(),
            excluded: vec![root.into(), "organization".into()],
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        };
        let mut it = WdItem { qid: "Q306566".into(), ..Default::default() };
        it.sitelinks.insert("de".into(), "Bundesrechenzentrum".into());
        it.commons_category = Some("Bundesrechenzentrum".into());
        let business = class("Q4830453", "business", &[]);
        assert_eq!(item_kind(&it, &[&business], &[]), ItemKind::Company);
        let tags = proposed_tags(&it, "de", ItemKind::Company, false);
        let keys: Vec<&str> = tags.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, vec!["operator:wikidata", "operator:wikipedia"]);
        assert!(tags[1].default_on, "a local article");
        // A hotel is a business with tags of its own: it is the thing.
        let hotel = class("Q27686", "business", &["tourism=hotel"]);
        assert_eq!(item_kind(&it, &[&hotel], &["tourism=hotel".into()]), ItemKind::Organisation);
        // A listed building of a company is the building.
        it.heritage = true;
        assert_ne!(item_kind(&it, &[&business], &[]), ItemKind::Company);
        let school = class("Q3914", "organization", &["amenity=school"]);
        assert_eq!(item_kind(&it, &[&school], &["amenity=school".into()]), ItemKind::Organisation);
    }

    #[test]
    fn ruins_fit_buildings() {
        let church = ["amenity=place_of_worship".to_string(), "building=church".to_string()];
        // How Hungary maps a ruined church.
        let f = feature(&[("historic", "ruins"), ("ruins", "church")]);
        assert_eq!(ruins_score(&church, &f), (1.0, Some("ruins=church".into())));
        let f = feature(&[("historic", "archaeological_site")]);
        assert_eq!(ruins_score(&church, &f).0, 0.6);
        let f = feature(&[("historic", "castle"), ("ruins", "no")]);
        assert_eq!(ruins_score(&church, &f).0, 0.0);
        assert_eq!(type_score(&church, &feature(&[("historic", "ruins"), ("ruins", "church")])).0, 0.0);
        // A closed hotel is the hotel; so is the building built as one (Karancs Szálló, 10 December).
        let hotel = vec!["tourism=hotel".to_string()];
        assert_eq!(type_score(&hotel, &feature(&[("disused:tourism", "hotel")])).0, 1.0);
        assert_eq!(type_score(&hotel, &feature(&[("building", "hotel")])), (0.8, Some("building=hotel".into())));
        assert_eq!(type_score(&hotel, &feature(&[("building", "yes")])).0, 0.0);
        assert_eq!(type_score(&hotel, &feature(&[("demolished:tourism", "hotel")])).0, 0.0);
        let monument = vec!["historic=monument".to_string()];
        assert_eq!(type_score(&monument, &feature(&[("historic", "memorial"), ("memorial", "statue")])).0, 1.0);
    }

    #[test]
    fn addresses() {
        let f = feature(&[("addr:street", "Fő tér"), ("addr:housenumber", "8")]);
        assert!(address_matches("9400 Sopron, Fő tér 8.", &f));
        assert!(address_matches("Fő tér 8", &f));
        assert!(!address_matches("Fő tér 18", &f));
        assert!(!address_matches("Új Fő tér 9", &f));
        let g = feature(&[("addr:street", "Fő tér"), ("addr:housenumber", "8/A")]);
        assert!(address_matches("Fő tér 8/a", &g));
    }

    #[test]
    fn stop_directions_are_one_candidate() {
        // Zsil utca (Q117359086): one stop position per direction, 40 m apart;
        // a bus stop of the same name and another Zsil utca 2 km away.
        let stop = |id: i64, lon: f64, tags: &[(&str, &str)]| {
            let mut f = feature(tags);
            f.osm = OsmRef::node(id);
            f.center = [lon, 47.48];
            f
        };
        let tram = [("public_transport", "stop_position"), ("tram", "yes"), ("name", "Zsil utca")];
        let bus = [("public_transport", "stop_position"), ("bus", "yes"), ("name", "Zsil utca")];
        let fs = vec![stop(1, 19.0600, &tram), stop(2, 19.0605, &tram), stop(3, 19.0602, &bus), stop(4, 19.09, &tram)];
        let chains = Chains::new(&fs);
        assert_eq!(chains.chain(&fs, 0), vec![0, 1]);
        assert_eq!(chains.chain(&fs, 2), vec![2]);
        assert_eq!(chains.chain(&fs, 3), vec![3]);
    }
}
