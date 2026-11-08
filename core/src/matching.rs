//! Pairs Wikidata items with OSM features near them.

use crate::geom;
use crate::model::*;
use crate::pbf::FileIndex;
use crate::text::NameScorer;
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
    pub distance_m: f64,
    pub name_score: f64,
    pub matched_name: Option<String>,
    pub type_score: f64,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedTag {
    pub key: String,
    pub value: String,
    /// Other values the user may pick instead (e.g. Wikipedia in other languages).
    pub alternatives: Vec<String>,
    pub default_on: bool,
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
        let Some(fv) = f.tags.get(k) else { continue };
        let v = match v {
            // Wikidata says hill where OSM maps the top as a peak.
            Some("hill") if k == "natural" && fv == "peak" => Some("peak"),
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
        Chains { by_name }
    }

    /// The connected run of same-named ways that contains feature `i`.
    fn chain(&self, features: &[Feature], i: usize) -> Vec<usize> {
        let f = &features[i];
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
        });
    }
    out
}

pub fn build_session(
    area: Area,
    features: Vec<Feature>,
    wd: &WdData,
    index: &FileIndex,
    settings: &Settings,
) -> Session {
    let grid = Grid::new(&features);
    let chains = Chains::new(&features);
    let by_ref: HashMap<OsmRef, usize> = features.iter().enumerate().map(|(i, f)| (f.osm, i)).collect();
    let mut used: HashSet<usize> = HashSet::new();
    let mut items = Vec::new();
    let scorer = NameScorer::new(
        features
            .iter()
            .filter_map(|f| f.name())
            .chain(wd.items.iter().filter_map(|i| i.label.as_deref())),
    );

    for item in &wd.items {
        let classes: Vec<&WdClass> = item.classes.iter().filter_map(|c| wd.classes.get(c)).collect();
        let class_labels = classes.iter().map(|c| c.label.clone().unwrap_or_else(|| c.qid.clone())).collect();
        let class_tags: Vec<String> = classes.iter().flat_map(|c| c.tags.iter().cloned()).collect();
        let excluded_because = classes.iter().find_map(|c| c.excluded.clone());
        let linked: Vec<OsmRef> = index.wikidata.get(&item.qid).cloned().unwrap_or_default();
        for r in &linked {
            if let Some(&i) = by_ref.get(r) {
                used.insert(i);
            }
        }

        let radius = if is_big(&class_tags) { settings.big_radius_m } else { settings.radius_m };
        let mut search = geom::bbox_of(item.coords.iter());
        search = search.buffered(radius);
        let mut cands: Vec<Candidate> = Vec::new();
        if linked.is_empty() && excluded_because.is_none() {
            for i in grid.near(search) {
                let f = &features[i];
                // Already linked to some other item: not ours to change.
                if f.tags.contains_key("wikidata") {
                    continue;
                }
                let d = item.coords.iter().map(|c| geom::distance_m(&f.geom, *c)).fold(f64::INFINITY, f64::min);
                let pointed = item.osm_ids.contains(&f.osm);
                if d > radius && !pointed {
                    continue;
                }
                let mut best_name = (0.0, None);
                for n in feature_names(f) {
                    for wn in &item.names {
                        let s = scorer.similarity(wn, n);
                        if s > best_name.0 {
                            best_name = (s, Some(n.to_string()));
                        }
                    }
                }
                let (ts, tag_hit) = type_score(&class_tags, f);
                let wiki = wikipedia_matches(f, item);
                if !(pointed || wiki || best_name.0 >= 0.6 || (ts >= 1.0 && d <= 30.0)) {
                    continue;
                }
                let dist_score = if d <= 0.0 { 1.0 } else { (-d / 80.0).exp() };
                let mut score = 0.55 * best_name.0 + 0.25 * ts + 0.20 * dist_score;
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
                reasons.push(if d <= 0.0 { "point is inside".to_string() } else { format!("{d:.0} m away") });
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
        cands.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.distance_m.total_cmp(&b.distance_m)));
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
            if best >= 0.7 && best - second >= 0.12 {
                ItemStatus::Suggested
            } else {
                ItemStatus::Ambiguous
            }
        };
        items.push(MatchItem {
            proposed: proposed_tags(item, &settings.primary_lang),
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
        if used.contains(&i) {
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
