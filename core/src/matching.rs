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
    pub score: f64,
    /// None for items without coordinates.
    pub distance_m: Option<f64>,
    pub name_score: f64,
    pub matched_name: Option<String>,
    pub type_score: f64,
    pub reasons: Vec<String>,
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
    /// Secondary tags found from OSM names and text tags.
    pub tag_suggestions: Vec<crate::secondary::TagSuggestion>,
}

pub struct Settings {
    pub primary_lang: String,
    /// Search radius for ordinary items, metres.
    pub radius_m: f64,
    /// Search radius for big things (rivers, parks, forests), metres.
    pub big_radius_m: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { primary_lang: "en".into(), radius_m: 300.0, big_radius_m: 1500.0 }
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
/// 0.6 only a generic building match, 0.35 nothing known, 0 a known mismatch.
fn type_score(class_tags: &[String], f: &Feature) -> (f64, Option<String>) {
    if class_tags.is_empty() {
        return (0.35, None);
    }
    let mut generic = None;
    for t in class_tags {
        let (k, v) = match t.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (t.as_str(), None),
        };
        // A line on Wikidata (route=bus) is the route_master in OSM.
        let fv = f.tags.get(k).or_else(|| if k == "route" { f.tags.get("route_master") } else { None });
        let Some(fv) = fv else { continue };
        let v = match v {
            // Wikidata says hill where OSM maps the top as a peak.
            Some("hill") if k == "natural" && fv == "peak" => Some("peak"),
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
    match generic {
        Some(t) => (0.6, Some(t)),
        None => (0.0, None),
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

struct Chains {
    by_name: HashMap<(&'static str, String), Vec<usize>>,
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
        Chains { by_name, routes }
    }

    /// The connected run of same-named ways that contains feature `i`.
    fn chain(&self, features: &[Feature], i: usize) -> Vec<usize> {
        let f = &features[i];
        if let Some(key) = route_key(f) {
            if let Some(v) = self.routes.get(&key) {
                return v.clone();
            }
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

pub fn proposed_tags(item: &WdItem, primary_lang: &str) -> Vec<ProposedTag> {
    let mut out = vec![ProposedTag {
        key: "wikidata".into(),
        value: item.qid.clone(),
        alternatives: vec![],
        default_on: true,
        ..Default::default()
    }];
    if !item.sitelinks.is_empty() {
        let all: Vec<String> = item.sitelinks.iter().map(|(l, t)| format!("{l}:{t}")).collect();
        // OSM wiki: link the article in the local language; other languages only when it lacks one.
        let (value, on) = match item.sitelinks.get(primary_lang) {
            Some(t) => (format!("{primary_lang}:{t}"), true),
            None => (all[0].clone(), false),
        };
        out.push(ProposedTag {
            key: "wikipedia".into(),
            alternatives: all.into_iter().filter(|a| *a != value).collect(),
            value,
            default_on: on,
            ..Default::default()
        });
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
        out.push(ProposedTag {
            key: key.to_string(),
            value,
            alternatives: vec![],
            default_on,
            items,
            periods,
            ended,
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
];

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
    // Streets mapped as a street relation are tagged on the relation only.
    let street_of = crate::model::street_relations(&features);
    let mut used: HashSet<usize> = HashSet::new();
    let mut items = Vec::new();
    let scorer = NameScorer::new(
        features
            .iter()
            .filter_map(|f| f.name())
            .chain(wd.items.iter().filter_map(|i| i.label.as_deref())),
    );

    let names = NameIndex::new(&features);
    let addresses = AddressIndex::new(&features);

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
                    _ => true,
                })
                .cloned()
        });
        let linked: Vec<OsmRef> = index.wikidata.get(&item.qid).cloned().unwrap_or_default();
        for r in &linked {
            if let Some(&i) = by_ref.get(r) {
                used.insert(i);
            }
        }

        let radius = if is_big(&class_tags) { settings.big_radius_m } else { settings.radius_m };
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
            v.extend(item.osm_ids.iter().filter_map(|r| by_ref.get(r).copied()));
            v
        };
        let mut pool: Vec<usize> = pool.into_iter().map(|i| street_of.get(&features[i].osm).copied().unwrap_or(i)).collect();
        pool.sort_unstable();
        pool.dedup();
        let mut cands: Vec<Candidate> = Vec::new();
        if linked.is_empty() && excluded_because.is_none() {
            for i in pool {
                let f = &features[i];
                // Already linked to some other item: not ours to change.
                if f.tags.contains_key("wikidata") {
                    continue;
                }
                let d = located
                    .then(|| item.coords.iter().map(|c| geom::distance_m(&f.geom, *c)).fold(f64::INFINITY, f64::min));
                let pointed = item.osm_ids.contains(&f.osm);
                if d.is_some_and(|d| d > radius) && !pointed {
                    continue;
                }
                let addr = item.address.as_deref().is_some_and(|a| address_matches(a, f));
                let mut best_name = (0.0, None);
                for n in feature_names(f) {
                    for wn in &item.names {
                        let s = scorer.similarity(wn, n);
                        if s > best_name.0 {
                            best_name = (s, Some(n.to_string()));
                        }
                    }
                }
                // A street relation has no highway=*; its ways tell what it is.
                let (ts, tag_hit) = if f.is_street_relation() {
                    f.street_ways
                        .iter()
                        .filter_map(|w| by_ref.get(&OsmRef::way(*w)))
                        .map(|&j| type_score(&class_tags, &features[j]))
                        .max_by(|a, b| a.0.total_cmp(&b.0))
                        .unwrap_or((0.0, None))
                } else {
                    type_score(&class_tags, f)
                };
                // "13-as busz" on Wikidata, ref=13 on the route: a ref is only
                // meaningful together with a fitting type.
                let ref_hit = ts >= 1.0 && ref_matches(&item.names, f);
                if ref_hit && best_name.0 < 0.85 {
                    best_name = (0.85, f.tags.get("ref").cloned());
                }
                let wiki = wikipedia_matches(f, item);
                let plausible = match d {
                    Some(d) => best_name.0 >= 0.6 || (ts >= 1.0 && d <= 30.0) || addr,
                    // Known only by its label: the name must be equal and the class must
                    // fit the object specifically, or every "Ady Endre" would match.
                    None if item.found_by_name => best_name.0 >= 0.95 && ts >= 1.0,
                    // No distance to lean on: the name or the address has to carry it.
                    None => best_name.0 >= 0.7 || (addr && ts >= 0.6),
                };
                if !(pointed || wiki || plausible) {
                    continue;
                }
                let mut score = match d {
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
                reasons.push(match d {
                    Some(d) if d <= 0.0 => "point is inside".to_string(),
                    Some(d) => format!("{d:.0} m away"),
                    None if item.found_by_name => "same name; no location on Wikidata".to_string(),
                    None => "no coordinates on Wikidata".to_string(),
                });
                let members: Vec<OsmRef> = chains
                    .chain(&features, i)
                    .into_iter()
                    .filter(|&j| !features[j].tags.contains_key("wikidata"))
                    .map(|j| features[j].osm)
                    .collect();
                cands.push(Candidate {
                    primary: f.osm,
                    members,
                    score,
                    distance_m: d,
                    name_score: best_name.0,
                    matched_name: best_name.1,
                    type_score: ts,
                    reasons,
                });
            }
        }
        cands.sort_by(|a, b| {
            let da = a.distance_m.unwrap_or(f64::INFINITY);
            let db = b.distance_m.unwrap_or(f64::INFINITY);
            b.score.total_cmp(&a.score).then(da.total_cmp(&db))
        });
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
        } else if item.demolished {
            ItemStatus::Demolished
        } else if cands.is_empty() {
            ItemStatus::NoCandidate
        } else {
            let best = cands[0].score;
            let second = cands.get(1).map(|c| c.score).unwrap_or(0.0);
            // A match on the name alone is never more than a lead.
            if best >= 0.7 && best - second >= 0.12 && !item.found_by_name {
                ItemStatus::Suggested
            } else {
                ItemStatus::Ambiguous
            }
        };
        // A same-named item with nothing fitting here is just a homonym.
        if item.found_by_name && cands.is_empty() {
            continue;
        }
        let proposed = proposed_tags(item, &settings.primary_lang);
        let mut target_ix: Vec<usize> = linked
            .iter()
            .filter_map(|r| by_ref.get(r).map(|&i| street_of.get(r).copied().unwrap_or(i)))
            .collect();
        target_ix.sort_unstable();
        target_ix.dedup();
        for &i in &target_ix {
            used.insert(i);
        }
        let targets: Vec<OsmRef> = target_ix.iter().map(|&i| features[i].osm).collect();
        let missing = proposed
            .iter()
            .filter(|p| target_ix.iter().any(|&i| !features[i].tags.contains_key(&p.key)))
            .map(|p| p.key.clone())
            .collect();
        items.push(MatchItem {
            proposed,
            missing,
            targets,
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
        tag_suggestions: Vec::new(),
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

fn ref_matches(names: &[String], f: &Feature) -> bool {
    let Some(r) = f.tags.get("ref") else { return false };
    r.split(';').map(normalize).filter(|r| !r.is_empty()).any(|r| {
        let r = format!(" {r} ");
        names.iter().any(|n| format!(" {} ", normalize(n)).contains(&r))
    })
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

    fn feature(tags: &[(&str, &str)]) -> Feature {
        Feature {
            osm: OsmRef::node(1),
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [0.0, 0.0],
            bbox: BBox::empty(),
            geom: Geometry::Point([0.0, 0.0]),
            ends: None,
            street_ways: Vec::new(),
        }
    }

    #[test]
    fn secondary_tags() {
        let mut it = WdItem { qid: "Q1".into(), ..Default::default() };
        it.claims.insert("P138".into(), vec!["Q9".into()]);
        it.claims.insert("P180".into(), vec!["Q9".into()]);
        it.claims.insert("P547".into(), vec!["Q7".into()]);
        it.claims.insert("P170".into(), vec!["Q2".into(), "Q3".into()]);
        it.claims.insert("P137".into(), vec!["Q4".into()]);
        let tags = proposed_tags(&it, "hu");
        let get = |k: &str| tags.iter().find(|t| t.key == k).map(|t| (t.value.as_str(), t.default_on));
        assert_eq!(get("artist:wikidata"), Some(("Q2;Q3", true)));
        // "commemorates" wins over "depicts".
        assert_eq!(get("subject:wikidata"), Some(("Q7", true)));
        assert_eq!(get("name:etymology:wikidata"), Some(("Q9", true)));
        assert_eq!(get("operator:wikidata"), Some(("Q4", false)));
        it.claims.remove("P547");
        let tags = proposed_tags(&it, "hu");
        let etym = tags.iter().find(|t| t.key == "name:etymology:wikidata").unwrap();
        assert!(!etym.default_on, "same as subject:wikidata");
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
}
