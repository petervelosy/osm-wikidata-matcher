//! Reading a local .osm.pbf extract. Every pass decodes the whole file in
//! parallel; a town takes three passes (relations, nodes, ways).

use crate::geom;
use crate::model::*;
use anyhow::{bail, Context, Result};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

struct Counting<R> {
    inner: R,
    n: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n.fetch_add(k as u64, Ordering::Relaxed);
        Ok(k)
    }
}

/// Decodes every block of the file in parallel, folding elements into `T`.
fn par_scan<T, I, F, M>(path: &Path, progress: ProgressFn, stage: &str, init: I, f: F, merge: M) -> Result<T>
where
    T: Send,
    I: Fn() -> T + Sync + Send,
    F: Fn(&mut T, Element) + Sync + Send,
    M: Fn(T, T) -> T + Sync + Send,
{
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let total = file.metadata()?.len().max(1);
    let read = Arc::new(AtomicU64::new(0));
    let reader = BlobReader::new(BufReader::with_capacity(1 << 20, Counting { inner: file, n: read.clone() }));
    let last_pct = AtomicU32::new(0);
    report(progress, stage, Some(0.0));
    let out = reader
        .par_bridge()
        .map(|blob| -> Result<T> {
            let blob = blob?;
            let mut acc = init();
            if let BlobDecode::OsmData(block) = blob.decode()? {
                block.for_each_element(|e| f(&mut acc, e));
            }
            let pct = (read.load(Ordering::Relaxed) * 100 / total) as u32;
            if pct > last_pct.fetch_max(pct, Ordering::Relaxed) {
                report(progress, stage, Some(pct as f32 / 100.0));
            }
            Ok(acc)
        })
        .try_reduce(&init, |a, b| Ok(merge(a, b)))?;
    report(progress, stage, Some(1.0));
    Ok(out)
}

fn tags_of(e: &Element) -> Tags {
    match e {
        Element::Node(n) => n.tags().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        Element::DenseNode(n) => n.tags().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        Element::Way(w) => w.tags().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        Element::Relation(r) => r.tags().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    }
}

fn find_tag<'a>(mut it: impl Iterator<Item = (&'a str, &'a str)>, key: &str) -> Option<&'a str> {
    it.find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// Names besides `name` a place is searched by, each once.
fn other_names<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (k, v) in tags {
        let base = k.split(':').next().unwrap_or(k);
        let wanted = matches!(base, "alt_name" | "short_name" | "official_name") || k.starts_with("name:") && !k.contains("etymology");
        if !wanted {
            continue;
        }
        for v in v.split(';').map(str::trim) {
            if !v.is_empty() && v != name && !out.iter().any(|o| o == v) {
                out.push(v.to_string());
            }
        }
    }
    out
}

/// Tags that say nothing about what the object is.
fn is_meta_key(k: &str) -> bool {
    matches!(k, "created_by" | "source" | "note" | "fixme" | "FIXME" | "attribution" | "type")
        || k.starts_with("source:")
        || k.starts_with("note:")
}

pub(crate) fn meaningful(tags: &Tags) -> bool {
    tags.keys().any(|k| !is_meta_key(k))
}

// ---------------------------------------------------------------------------
// File index: boundaries to choose from, and every wikidata tag in the file.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileIndex {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub boundaries: Vec<BoundaryInfo>,
    /// Q-id -> elements carrying wikidata=Q-id anywhere in the file.
    pub wikidata: HashMap<String, Vec<OsmRef>>,
    /// Timestamp of the extract (osmosis_replication_timestamp), if present.
    pub timestamp: Option<String>,
    /// Settlements and districts mapped only as a node.
    #[serde(default)]
    pub places: Vec<PlaceInfo>,
}

pub fn file_stamp(path: &Path) -> Result<(u64, u64)> {
    let m = std::fs::metadata(path)?;
    let modified = m
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok((m.len(), modified))
}

/// Replication feed recorded in the header: (base URL, sequence number).
pub fn header_replication(path: &Path) -> Option<(String, u64)> {
    let mut reader = BlobReader::from_path(path).ok()?;
    let blob = reader.next()?.ok()?;
    if let Ok(BlobDecode::OsmHeader(h)) = blob.decode() {
        let url = h.osmosis_replication_base_url()?.to_string();
        let seq = h.osmosis_replication_sequence_number()?;
        return Some((url, seq as u64));
    }
    None
}

/// The extract's bounding box from its header: (south, west, north, east).
pub fn header_bbox(path: &Path) -> Option<(f64, f64, f64, f64)> {
    let mut reader = BlobReader::from_path(path).ok()?;
    let blob = reader.next()?.ok()?;
    if let Ok(BlobDecode::OsmHeader(h)) = blob.decode() {
        let b = h.bbox()?;
        // osmpbf's docs swap top and bottom; order them here.
        return Some((b.bottom.min(b.top), b.left.min(b.right), b.bottom.max(b.top), b.left.max(b.right)));
    }
    None
}

/// The extract's data time in Unix seconds.
pub fn header_secs(path: &Path) -> Option<i64> {
    let mut reader = BlobReader::from_path(path).ok()?;
    let blob = reader.next()?.ok()?;
    if let Ok(BlobDecode::OsmHeader(h)) = blob.decode() {
        return h.osmosis_replication_timestamp();
    }
    None
}

pub fn header_timestamp(path: &Path) -> Option<String> {
    let mut reader = BlobReader::from_path(path).ok()?;
    let blob = reader.next()?.ok()?;
    if let Ok(BlobDecode::OsmHeader(h)) = blob.decode() {
        let ts = h.osmosis_replication_timestamp()?;
        let secs = ts;
        return Some(format_unix(secs));
    }
    None
}

pub fn format_unix(secs: i64) -> String {
    // Civil-from-days (Howard Hinnant), enough for a UTC date-time label.
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, (rem % 3600) / 60)
}

#[derive(Default)]
struct IndexAcc {
    boundaries: Vec<BoundaryInfo>,
    wikidata: Vec<(String, OsmRef)>,
    places: Vec<PlaceInfo>,
}

/// The kinds of place node the area search offers when no boundary stands
/// for them.
const PLACE_KINDS: &[&str] = &["city", "town", "village", "suburb", "quarter", "hamlet"];

fn place_node<'a>(id: i64, coord: Coord, tags: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Option<PlaceInfo> {
    let place = find_tag(tags.clone(), "place").filter(|p| PLACE_KINDS.contains(p))?;
    let name = find_tag(tags.clone(), "name")?;
    Some(PlaceInfo {
        id,
        name: name.to_string(),
        place: place.to_string(),
        wikidata: find_tag(tags.clone(), "wikidata").map(String::from),
        other_names: other_names(tags, name),
        coord,
    })
}

pub fn build_index(path: &Path, progress: ProgressFn) -> Result<FileIndex> {
    let (size, modified) = file_stamp(path)?;
    let acc = par_scan(
        path,
        progress,
        "Indexing boundaries and wikidata tags",
        IndexAcc::default,
        |acc, e| {
            let (r, wd) = match &e {
                Element::Node(n) => (OsmRef::node(n.id()), find_tag(n.tags(), "wikidata")),
                Element::DenseNode(n) => (OsmRef::node(n.id()), find_tag(n.tags(), "wikidata")),
                Element::Way(w) => (OsmRef::way(w.id()), find_tag(w.tags(), "wikidata")),
                Element::Relation(rel) => (OsmRef::relation(rel.id()), find_tag(rel.tags(), "wikidata")),
            };
            let place = match &e {
                Element::Node(n) => place_node(n.id(), [n.lon(), n.lat()], n.tags()),
                Element::DenseNode(n) => place_node(n.id(), [n.lon(), n.lat()], n.tags()),
                _ => None,
            };
            acc.places.extend(place);
            if let Some(v) = wd {
                for q in v.split(';') {
                    let q = q.trim();
                    if q.starts_with('Q') {
                        acc.wikidata.push((q.to_string(), r));
                    }
                }
            }
            if let Element::Relation(rel) = &e {
                let boundary = find_tag(rel.tags(), "boundary");
                let place = find_tag(rel.tags(), "place");
                let ty = find_tag(rel.tags(), "type");
                let is_area = matches!(ty, Some("boundary") | Some("multipolygon"));
                let route = is_tourism_route(ty, find_tag(rel.tags(), "route"));
                if (is_area && (boundary == Some("administrative") || place.is_some())) || route.is_some() {
                    // Many routes carry only a ref ("T-702").
                    let name = find_tag(rel.tags(), "name").or_else(|| route.and(find_tag(rel.tags(), "ref")));
                    if let Some(name) = name {
                        acc.boundaries.push(BoundaryInfo {
                            id: rel.id(),
                            name: name.to_string(),
                            admin_level: find_tag(rel.tags(), "admin_level").map(String::from),
                            boundary: boundary.map(String::from),
                            place: place.map(String::from),
                            wikidata: wd.map(String::from),
                            name_en: find_tag(rel.tags(), "name:en").map(String::from),
                            route: route.map(String::from),
                            other_names: other_names(rel.tags(), name),
                        });
                    }
                }
            }
        },
        |mut a, b| {
            a.boundaries.extend(b.boundaries);
            a.wikidata.extend(b.wikidata);
            a.places.extend(b.places);
            a
        },
    )?;
    let mut wikidata: HashMap<String, Vec<OsmRef>> = HashMap::new();
    for (q, r) in acc.wikidata {
        wikidata.entry(q).or_default().push(r);
    }
    let mut boundaries = acc.boundaries;
    boundaries.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let places = places_without_boundary(acc.places, &boundaries);
    Ok(FileIndex {
        path: path.display().to_string(),
        size,
        modified,
        boundaries,
        wikidata,
        timestamp: header_timestamp(path),
        places,
    })
}

/// Place nodes that no area boundary stands for: none has their item, nor
/// their name. Hungary's villages all have their own boundary; Iceland's
/// towns are mostly nodes inside a municipality (Keflavík in Reykjanesbær).
fn places_without_boundary(mut places: Vec<PlaceInfo>, boundaries: &[BoundaryInfo]) -> Vec<PlaceInfo> {
    let areas = || boundaries.iter().filter(|b| b.route.is_none());
    let items: HashSet<&str> = areas().filter_map(|b| b.wikidata.as_deref()).collect();
    let names: HashSet<String> = areas().map(|b| crate::text::normalize(&b.name)).collect();
    places.retain(|p| {
        !p.wikidata.as_deref().is_some_and(|q| items.contains(q)) && !names.contains(&crate::text::normalize(&p.name))
    });
    places.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    places
}

/// The administrative boundaries in the file around a point, the smallest
/// (highest admin_level) first: where a place mapped only as a node lies.
pub fn boundaries_around(path: &Path, p: Coord, progress: ProgressFn) -> Result<Vec<(i64, u8)>> {
    let rels: HashMap<i64, (u8, Vec<(i64, bool)>)> = par_scan(
        path,
        progress,
        "Reading administrative boundaries",
        HashMap::new,
        |acc: &mut HashMap<i64, (u8, Vec<(i64, bool)>)>, e| {
            let Element::Relation(r) = &e else { return };
            let ty = find_tag(r.tags(), "type");
            if !matches!(ty, Some("boundary" | "multipolygon")) || find_tag(r.tags(), "boundary") != Some("administrative") {
                return;
            }
            let Some(level) = find_tag(r.tags(), "admin_level").and_then(|l| l.parse::<u8>().ok()) else { return };
            let ways = r
                .members()
                .filter(|m| m.member_type == RelMemberType::Way)
                .filter_map(|m| match m.role().unwrap_or("") {
                    "outer" | "" => Some((m.member_id, false)),
                    "inner" => Some((m.member_id, true)),
                    _ => None,
                })
                .collect();
            acc.insert(r.id(), (level, ways));
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )?;
    let way_ids: HashSet<i64> = rels.values().flat_map(|r| r.1.iter().map(|w| w.0)).collect();
    let ways: HashMap<i64, Vec<i64>> = par_scan(
        path,
        progress,
        "Reading boundary ways",
        HashMap::new,
        |acc: &mut HashMap<i64, Vec<i64>>, e| {
            if let Element::Way(w) = &e {
                if way_ids.contains(&w.id()) {
                    acc.insert(w.id(), w.refs().collect());
                }
            }
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )?;
    let node_ids: HashSet<i64> = ways.values().flatten().copied().collect();
    let nodes = read_node_coords(path, progress, "Reading boundary nodes", |id, _| node_ids.contains(&id))?;
    let part = |w: &i64| -> Option<Vec<(i64, Coord)>> {
        ways.get(w).map(|refs| refs.iter().filter_map(|n| nodes.get(n).map(|c| (*n, *c))).collect())
    };
    let mut out: Vec<(i64, u8)> = rels
        .iter()
        .filter(|(_, (_, members))| {
            let (outers, _) = geom::assemble_rings(members.iter().filter(|m| !m.1).filter_map(|m| part(&m.0)).collect());
            let (inners, _) = geom::assemble_rings(members.iter().filter(|m| m.1).filter_map(|m| part(&m.0)).collect());
            !outers.is_empty() && geom::polygon_contains(&outers, &inners, p)
        })
        .map(|(id, (level, _))| (*id, *level))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(out)
}

/// The kind of route a tourism organisation keeps (route=hiking, bicycle …),
/// or "superroute" for one made of stages; None for transport lines and roads.
fn is_tourism_route<'a>(ty: Option<&str>, route: Option<&'a str>) -> Option<&'a str> {
    const KINDS: &[&str] = &[
        "hiking", "foot", "walking", "running", "fitness_trail", "bicycle", "mtb", "horse", "piste", "ski",
        "canoe", "inline_skates", "wheelchair",
    ];
    match ty {
        Some("route") => route.filter(|r| KINDS.contains(r)),
        Some("superroute") => route.filter(|r| KINDS.contains(r)).or(Some("superroute")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Area boundary geometry, or a route's lines.

struct AreaRel {
    tags: Tags,
    ways: Vec<(i64, String)>,
    rels: Vec<i64>,
}

/// A boundary relation, or a route relation and the strip `radius_m` either
/// side of it. A superroute's stages are followed down three levels.
pub fn load_area(path: &Path, relation_id: i64, radius_m: f64, progress: ProgressFn) -> Result<Area> {
    let rels: HashMap<i64, AreaRel> = par_scan(
        path,
        progress,
        "Reading the boundary or route relation",
        HashMap::new,
        |acc: &mut HashMap<i64, AreaRel>, e| {
            if let Element::Relation(r) = &e {
                let ty = find_tag(r.tags(), "type");
                if r.id() == relation_id || matches!(ty, Some("route" | "superroute")) {
                    let mut ways = Vec::new();
                    let mut rels = Vec::new();
                    for m in r.members() {
                        match m.member_type {
                            RelMemberType::Way => ways.push((m.member_id, m.role().unwrap_or("").to_string())),
                            RelMemberType::Relation => rels.push(m.member_id),
                            RelMemberType::Node => {}
                        }
                    }
                    acc.insert(r.id(), AreaRel { tags: tags_of(&e), ways, rels });
                }
            }
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )?;
    let Some(top) = rels.get(&relation_id) else { bail!("relation {relation_id} is not in the file") };
    let tags = top.tags.clone();
    let is_route = matches!(tags.get("type").map(|s| s.as_str()), Some("route" | "superroute"));
    let mut members = top.ways.clone();
    if is_route {
        let mut level = top.rels.clone();
        let mut seen: HashSet<i64> = HashSet::from([relation_id]);
        for _ in 0..3 {
            let mut next = Vec::new();
            for id in level {
                let Some(r) = rels.get(&id).filter(|_| seen.insert(id)) else { continue };
                members.extend(r.ways.iter().cloned());
                next.extend(r.rels.iter().copied());
            }
            level = next;
        }
    }
    drop(rels);
    let way_ids: HashSet<i64> = members.iter().map(|m| m.0).collect();

    let ways: HashMap<i64, Vec<i64>> = par_scan(
        path,
        progress,
        "Reading boundary ways",
        HashMap::new,
        |acc: &mut HashMap<i64, Vec<i64>>, e| {
            if let Element::Way(w) = &e {
                if way_ids.contains(&w.id()) {
                    acc.insert(w.id(), w.refs().collect());
                }
            }
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )?;
    let node_ids: HashSet<i64> = ways.values().flatten().copied().collect();
    let nodes = read_node_coords(path, progress, "Reading boundary nodes", |id, _| node_ids.contains(&id))?;

    let name = tags.get("name").or_else(|| tags.get("ref")).cloned().unwrap_or_default();
    if is_route {
        // Every member way, whatever its role (forward, backward, alternative).
        let parts: Vec<Vec<(i64, Coord)>> = members
            .iter()
            .filter_map(|(w, _)| ways.get(w))
            .map(|refs| refs.iter().filter_map(|n| nodes.get(n).map(|c| (*n, *c))).collect())
            .collect();
        let (rings, open) = geom::assemble_rings(parts);
        let lines: Vec<Vec<Coord>> = rings.into_iter().chain(open).collect();
        if lines.is_empty() {
            bail!("route {relation_id} has no ways in this extract");
        }
        return Ok(Area::along(relation_id, name, tags, lines, radius_m));
    }
    let mut outer_parts = Vec::new();
    let mut inner_parts = Vec::new();
    for (wid, role) in &members {
        let Some(refs) = ways.get(wid) else { continue };
        let part: Vec<(i64, Coord)> = refs.iter().filter_map(|n| nodes.get(n).map(|c| (*n, *c))).collect();
        if role == "inner" {
            inner_parts.push(part);
        } else if role == "outer" || role.is_empty() {
            outer_parts.push(part);
        }
    }
    let (outers, open) = geom::assemble_rings(outer_parts);
    let (inners, _) = geom::assemble_rings(inner_parts);
    if outers.is_empty() {
        bail!(
            "relation {relation_id} has no closed outer ring in this extract ({} open pieces); \
             the extract may cut through the boundary",
            open.len()
        );
    }
    Ok(Area::boundary(relation_id, name, tags, outers, inners))
}

fn read_node_coords(
    path: &Path,
    progress: ProgressFn,
    stage: &str,
    keep: impl Fn(i64, Coord) -> bool + Sync + Send,
) -> Result<HashMap<i64, Coord>> {
    par_scan(
        path,
        progress,
        stage,
        HashMap::new,
        |acc: &mut HashMap<i64, Coord>, e| {
            let (id, c) = match &e {
                Element::Node(n) => (n.id(), [n.lon(), n.lat()]),
                Element::DenseNode(n) => (n.id(), [n.lon(), n.lat()]),
                _ => return,
            };
            if keep(id, c) {
                acc.insert(id, c);
            }
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )
}

// ---------------------------------------------------------------------------
// Features inside the area.

struct RelInfo {
    tags: Tags,
    ways: Vec<(i64, String)>,
    nodes: Vec<i64>,
    rels: Vec<i64>,
}

#[derive(Default)]
struct NodeAcc {
    coords: HashMap<i64, Coord>,
    tagged: Vec<(i64, Coord, Tags)>,
}

#[derive(Default)]
struct WayAcc {
    features: Vec<Feature>,
    members: HashMap<i64, Vec<(i64, Coord)>>,
}

/// Every meaningfully tagged node, way and relation that touches the area.
pub fn extract_features(path: &Path, area: &Area, progress: ProgressFn) -> Result<Vec<Feature>> {
    let bbox = area.bbox.buffered(500.0);

    let rels: Vec<(i64, RelInfo)> = par_scan(
        path,
        progress,
        "Reading relations",
        Vec::new,
        |acc: &mut Vec<(i64, RelInfo)>, e| {
            if let Element::Relation(r) = &e {
                let tags = tags_of(&e);
                if !meaningful(&tags) {
                    return;
                }
                let mut ways = Vec::new();
                let mut nodes = Vec::new();
                let mut rels = Vec::new();
                for m in r.members() {
                    match m.member_type {
                        RelMemberType::Way => ways.push((m.member_id, m.role().unwrap_or("").to_string())),
                        RelMemberType::Node => nodes.push(m.member_id),
                        RelMemberType::Relation => rels.push(m.member_id),
                    }
                }
                acc.push((r.id(), RelInfo { tags, ways, nodes, rels }));
            }
        },
        |mut a, b| {
            a.extend(b);
            a
        },
    )?;
    let member_ways: HashSet<i64> = rels.iter().flat_map(|(_, r)| r.ways.iter().map(|w| w.0)).collect();

    let nodes: NodeAcc = par_scan(
        path,
        progress,
        "Reading nodes",
        NodeAcc::default,
        |acc: &mut NodeAcc, e| {
            let (id, c, has_tags) = match &e {
                Element::Node(n) => (n.id(), [n.lon(), n.lat()], n.tags().next().is_some()),
                Element::DenseNode(n) => (n.id(), [n.lon(), n.lat()], n.tags().next().is_some()),
                _ => return,
            };
            // On a route, only the strip and the same 500 m beyond it.
            if !bbox.contains(c) || (area.is_route() && !area.within(c, 500.0)) {
                return;
            }
            acc.coords.insert(id, c);
            if has_tags {
                let t = tags_of(&e);
                if meaningful(&t) {
                    acc.tagged.push((id, c, t));
                }
            }
        },
        |mut a, b| {
            a.coords.extend(b.coords);
            a.tagged.extend(b.tagged);
            a
        },
    )?;
    let coords = &nodes.coords;

    let ways: WayAcc = par_scan(
        path,
        progress,
        "Reading ways",
        WayAcc::default,
        |acc: &mut WayAcc, e| {
            let Element::Way(w) = &e else { return };
            let refs: Vec<i64> = w.refs().collect();
            if !refs.iter().any(|r| coords.contains_key(r)) {
                return;
            }
            let pts: Vec<(i64, Coord)> = refs.iter().filter_map(|r| coords.get(r).map(|c| (*r, *c))).collect();
            if member_ways.contains(&w.id()) {
                acc.members.insert(w.id(), pts.clone());
            }
            let tags = tags_of(&e);
            if !meaningful(&tags) {
                return;
            }
            if let Some(g) = way_geometry(&tags, &refs, &pts) {
                acc.features.push(make_feature(OsmRef::way(w.id()), tags, g, Some((refs[0], *refs.last().unwrap()))));
            }
        },
        |mut a, b| {
            a.features.extend(b.features);
            a.members.extend(b.members);
            a
        },
    )?;

    report(progress, "Assembling relations", None);
    let mut features: Vec<Feature> = nodes
        .tagged
        .into_iter()
        .map(|(id, c, tags)| make_feature(OsmRef::node(id), tags, Geometry::Point(c), None))
        .collect();
    features.extend(ways.features);

    // Geometry of each relation as lines, for parents made only of relations
    // (route_master over its routes, superroutes, sites).
    let mut rel_lines: HashMap<i64, Vec<Vec<Coord>>> = HashMap::new();
    let mut parents: Vec<(i64, RelInfo)> = Vec::new();
    for (id, r) in rels {
        if r.ways.is_empty() && r.nodes.is_empty() && !r.rels.is_empty() {
            parents.push((id, r));
            continue;
        }
        let parts: Vec<(Vec<(i64, Coord)>, &str)> =
            r.ways.iter().filter_map(|(w, role)| ways.members.get(w).map(|p| (p.clone(), role.as_str()))).collect();
        let pts: Vec<Coord> = r.nodes.iter().filter_map(|n| coords.get(n).copied()).collect();
        let Some(g) = relation_geometry(&r.tags, parts, pts) else { continue };
        rel_lines.insert(id, as_lines(&g));
        let street = r.tags.get("type").map(|s| s.as_str()) == Some("street");
        let waterway = r.tags.get("type").map(|s| s.as_str()) == Some("waterway");
        let mut f = make_feature(OsmRef::relation(id), r.tags, g, None);
        if street {
            // Houses and addresses are members too (roles house, address).
            f.street_ways = r.ways.iter().filter(|w| matches!(w.1.as_str(), "street" | "")).map(|w| w.0).collect();
        } else if waterway {
            f.stream_ways = r.ways.iter().filter(|w| matches!(w.1.as_str(), "main_stream" | "")).map(|w| w.0).collect();
        }
        features.push(f);
    }
    // Two rounds reach a route_master inside a superroute.
    for _ in 0..2 {
        let mut waiting = Vec::new();
        for (id, r) in parents {
            let lines: Vec<Vec<Coord>> = r.rels.iter().filter_map(|c| rel_lines.get(c)).flatten().cloned().collect();
            if lines.is_empty() {
                waiting.push((id, r));
                continue;
            }
            rel_lines.insert(id, lines.clone());
            let master = r.tags.get("type").map(|s| s.as_str()) == Some("route_master");
            let mut f = make_feature(OsmRef::relation(id), r.tags, Geometry::Lines(lines), None);
            if master {
                f.routes = r.rels.clone();
            }
            features.push(f);
        }
        parents = waiting;
    }

    report(progress, "Clipping to the area", None);
    features.retain(|f| touches_area(f, area));
    Ok(features)
}

pub(crate) fn as_lines(g: &Geometry) -> Vec<Vec<Coord>> {
    match g {
        Geometry::Point(c) => vec![vec![*c]],
        Geometry::Line(l) => vec![l.clone()],
        Geometry::Polygon(rs) | Geometry::Lines(rs) => rs.clone(),
    }
}

/// A way's shape: closed ways are areas unless they are lines by nature
/// (highways, barriers, railways without area=yes). `pts` are the nodes
/// found, which may be fewer than `refs` at the edge of the extract.
pub(crate) fn way_geometry(tags: &Tags, refs: &[i64], pts: &[(i64, Coord)]) -> Option<Geometry> {
    if pts.len() < 2 {
        return None;
    }
    let line: Vec<Coord> = pts.iter().map(|p| p.1).collect();
    let closed = refs.len() >= 4 && refs.first() == refs.last() && pts.len() == refs.len();
    let linear = tags.contains_key("highway") || tags.contains_key("barrier") || tags.contains_key("railway");
    let area_yes = tags.get("area").map(|s| s.as_str()) == Some("yes");
    Some(if closed && (!linear || area_yes) { Geometry::Polygon(vec![line]) } else { Geometry::Line(line) })
}

/// A relation's shape from its member ways (with roles) and nodes: rings for
/// a complete multipolygon, else its parts as lines, else its nodes.
pub(crate) fn relation_geometry(tags: &Tags, parts: Vec<(Vec<(i64, Coord)>, &str)>, pts: Vec<Coord>) -> Option<Geometry> {
    if parts.is_empty() && pts.is_empty() {
        return None;
    }
    let lines = || parts.iter().map(|p| p.0.iter().map(|c| c.1).collect()).collect();
    let is_mp = matches!(tags.get("type").map(|s| s.as_str()), Some("multipolygon" | "boundary"));
    Some(if is_mp {
        let outer: Vec<Vec<(i64, Coord)>> = parts.iter().filter(|(_, role)| *role != "inner").map(|p| p.0.clone()).collect();
        let (rings, open) = geom::assemble_rings(outer);
        if !rings.is_empty() && open.is_empty() {
            Geometry::Polygon(rings)
        } else {
            Geometry::Lines(lines())
        }
    } else if !parts.is_empty() {
        Geometry::Lines(lines())
    } else if pts.len() == 1 {
        Geometry::Point(pts[0])
    } else {
        Geometry::Lines(vec![pts])
    })
}

pub(crate) fn make_feature(osm: OsmRef, tags: Tags, geom: Geometry, ends: Option<(i64, i64)>) -> Feature {
    let bbox = match &geom {
        Geometry::Point(c) => geom::bbox_of([c]),
        Geometry::Line(l) => geom::bbox_of(l.iter()),
        Geometry::Polygon(rs) | Geometry::Lines(rs) => geom::bbox_of(rs.iter().flatten()),
    };
    let center = geom::center_of(&geom);
    Feature { osm, tags, center, bbox, geom, ends, street_ways: Vec::new(), stream_ways: Vec::new(), routes: Vec::new() }
}

pub(crate) fn touches_area(f: &Feature, area: &Area) -> bool {
    let inside = |c: Coord| area.contains(c);
    if inside(f.center) {
        return true;
    }
    let check = |cs: &[Coord]| {
        let step = (cs.len() / 50).max(1);
        cs.iter().step_by(step).any(|c| inside(*c))
    };
    match &f.geom {
        Geometry::Point(c) => inside(*c),
        Geometry::Line(l) => check(l),
        Geometry::Polygon(rs) | Geometry::Lines(rs) => rs.iter().any(|r| check(r)),
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{BoundaryInfo, PlaceInfo};

    /// Keflavík is a town node inside Reykjanesbær; Pécs's node has a
    /// boundary of its own by name, Sopron's by item.
    #[test]
    fn places_without_a_boundary_are_offered() {
        let b = |id, name: &str, q: &str| BoundaryInfo {
            id,
            name: name.into(),
            admin_level: Some("8".into()),
            boundary: Some("administrative".into()),
            place: None,
            wikidata: Some(q.into()),
            name_en: None,
            other_names: vec![],
            route: None,
        };
        let p = |id, name: &str, q: &str| PlaceInfo {
            id,
            name: name.into(),
            place: "town".into(),
            wikidata: Some(q.into()),
            other_names: vec![],
            coord: [0.0, 0.0],
        };
        let boundaries = [b(8467955, "Reykjanesbær", "Q652130"), b(575380, "Pécs", "Q101418"), b(1491393, "Sopron (város)", "Q101429")];
        let places = vec![p(2876969801, "Keflavík", "Q170693"), p(1, "Pécs", "Q-"), p(2, "Sopron", "Q101429")];
        let left = super::places_without_boundary(places, &boundaries);
        assert_eq!(left.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Keflavík"]);
    }

    #[test]
    fn districts_are_found_by_their_other_names() {
        // Budapest VIII: the name is the number, the quarter's name is alt_name.
        let tags = [("name", "VIII. kerület"), ("alt_name", "Józsefváros"), ("alt_name:de", "Josefstadt"), ("name:en", "8th district"),
            ("short_name", "8. kerület"), ("name:etymology:wikidata", "Q1"), ("admin_level", "9")];
        assert_eq!(
            super::other_names(tags.into_iter(), "VIII. kerület"),
            ["Józsefváros", "Josefstadt", "8th district", "8. kerület"]
        );
    }

    #[test]
    fn formats_unix_time() {
        assert_eq!(super::format_unix(0), "1970-01-01 00:00 UTC");
        assert_eq!(super::format_unix(1_762_617_600), "2025-11-08 16:00 UTC");
    }
}
