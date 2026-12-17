//! OSM as it is now, for the area being opened and for single objects.
//!
//! The status file follows only wikidata-related tags, worldwide. Objects
//! mapped, renamed or retagged since the extract was cut stayed invisible to
//! the matcher until the next extract (Peter, 10 December: a memorial area
//! mapped the day before, a renamed plaque, two retagged locomotives). So when
//! an area is opened, the OSM API is asked for the changesets in its bounding
//! box since the extract's data time; each is downloaded with full tags, and
//! the changed ways and relations with their shapes.

use crate::export::{ApiElement, OsmApi};
use crate::model::*;
use crate::pbf::{as_lines, make_feature, meaningful, relation_geometry, touches_area, way_geometry};
use crate::status::{iso, parse_osc_from, OscElement};
use anyhow::Result;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The area's edits since the extract.
#[derive(Debug, Default)]
pub struct Edits {
    pub changesets: usize,
    /// Every element edited since the extract, inside the area or not: the
    /// extract's version of these is out of date.
    pub edited: HashSet<OsmRef>,
    /// Their current state, where it is a feature in the area.
    pub features: Vec<Feature>,
}

impl Edits {
    /// Replaces the extract's features with their current state.
    pub fn apply(&self, features: &mut Vec<Feature>) {
        features.retain(|f| !self.edited.contains(&f.osm));
        features.extend(self.features.iter().cloned());
    }

    /// Rewrites the index's wikidata links of the edited elements.
    pub fn apply_to_index(&self, index: &mut crate::pbf::FileIndex) {
        for refs in index.wikidata.values_mut() {
            refs.retain(|r| !self.edited.contains(r));
        }
        index.wikidata.retain(|_, v| !v.is_empty());
        for f in &self.features {
            let Some(q) = f.tags.get("wikidata") else { continue };
            for q in q.split(';').map(str::trim).filter(|q| q.starts_with('Q')) {
                index.wikidata.entry(q.to_string()).or_default().push(f.osm);
            }
        }
    }
}

/// Most changesets read for one area; a city has tens a day.
const MAX_CHANGESETS: usize = 1000;
/// Relations whose place the changeset does not tell, fetched whole to see.
const MAX_UNPLACED_RELATIONS: usize = 30;

#[derive(Deserialize)]
struct ChangesetList {
    changesets: Vec<ChangesetInfo>,
}

#[derive(Deserialize)]
struct ChangesetInfo {
    id: i64,
    created_at: String,
}

/// The area's edits since `since` (Unix seconds, the extract's data time).
/// `known` are the extract's features in the area.
pub fn area_edits(area: &Area, since: i64, known: &[Feature], progress: ProgressFn) -> Result<Edits> {
    let api = OsmApi::new()?;
    let since = iso(since);
    let b = area.bbox.buffered(500.0);

    // Changesets closed after the extract that touch the bounding box, newest
    // first, 100 at a time.
    report(progress, "Asking OSM for edits since the extract", None);
    let mut ids: Vec<i64> = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let time = match &before {
            Some(t) => format!("{since},{t}"),
            None => since.clone(),
        };
        let url = format!(
            "{}/changesets.json?bbox={:.6},{:.6},{:.6},{:.6}&time={time}&limit=100",
            api.base(),
            b.min_lon,
            b.min_lat,
            b.max_lon,
            b.max_lat
        );
        let Some(bytes) = api.bytes(&url)? else { break };
        let list: ChangesetList = serde_json::from_slice(&bytes)?;
        let n = list.changesets.len();
        let oldest = list.changesets.iter().map(|c| c.created_at.clone()).min();
        ids.extend(list.changesets.iter().map(|c| c.id).filter(|id| !ids.contains(id)).collect::<Vec<_>>());
        if n < 100 || ids.len() >= MAX_CHANGESETS || oldest.is_none() || oldest == before {
            break;
        }
        before = oldest;
    }

    // Each element's newest state among them, if made after the extract (a
    // changeset open across the extract's time also holds older edits).
    let mut latest: BTreeMap<OsmRef, OscElement> = BTreeMap::new();
    for (i, id) in ids.iter().enumerate() {
        report(progress, &format!("Reading OSM edits since the extract, {} of {}", i + 1, ids.len()), Some(i as f32 / ids.len() as f32));
        let Some(bytes) = api.bytes(&format!("{}/changeset/{id}/download", api.base()))? else { continue };
        for el in parse_osc_from(&bytes[..])? {
            if el.at.as_deref().is_some_and(|t| t <= since.as_str()) {
                continue;
            }
            if latest.get(&el.r).is_none_or(|e| e.version < el.version) {
                latest.insert(el.r, el);
            }
        }
    }
    let mut edits = Edits { changesets: ids.len(), edited: latest.keys().copied().collect(), features: Vec::new() };

    let known_refs: HashSet<OsmRef> = known.iter().map(|f| f.osm).collect();
    let pos: HashMap<i64, Coord> =
        latest.values().filter_map(|e| Some((e.r, e.pos?))).filter(|(r, _)| r.t == OsmType::Node).map(|(r, (lat, lon))| (r.id, [lon, lat])).collect();
    let near = |c: Coord| b.contains(c);

    // Ways: placed by a node the changesets carry, else by asking for one.
    let mut ways: Vec<&OscElement> = Vec::new();
    let mut unplaced: Vec<(&OscElement, i64)> = Vec::new();
    for e in latest.values() {
        let Some(tags) = &e.tags else { continue };
        match e.r.t {
            OsmType::Node => {
                if let Some((lat, lon)) = e.pos.filter(|_| meaningful(tags)) {
                    let f = make_feature(e.r, tags.clone(), Geometry::Point([lon, lat]), None);
                    if touches_area(&f, area) {
                        edits.features.push(f);
                    }
                }
            }
            OsmType::Way if meaningful(tags) || known_refs.contains(&e.r) => {
                if known_refs.contains(&e.r) || e.nds.iter().any(|n| pos.get(n).is_some_and(|c| near(*c))) {
                    ways.push(e);
                } else if let Some(n) = e.nds.first() {
                    unplaced.push((e, *n));
                }
            }
            _ => {}
        }
    }
    if !unplaced.is_empty() {
        let ask: Vec<i64> = unplaced.iter().map(|u| u.1).collect::<HashSet<_>>().into_iter().collect();
        let found: HashMap<i64, Coord> = api
            .fetch(OsmType::Node, &ask, progress)?
            .into_iter()
            .filter_map(|n| Some((n.id, [n.lon?, n.lat?])))
            .collect();
        ways.extend(unplaced.iter().filter(|u| found.get(&u.1).is_some_and(|c| near(*c))).map(|u| u.0));
    }
    let way_ids: HashSet<i64> = ways.iter().map(|w| w.r.id).collect();
    for (i, w) in ways.iter().enumerate() {
        report(progress, "Reading the shapes of edited ways", Some(i as f32 / ways.len() as f32));
        if let Some(f) = full(&api, w.r, known)?.filter(|f| meaningful(&f.tags) && touches_area(f, area)) {
            edits.features.push(f);
        }
    }

    // Relations: placed by a member in the area or among the edits.
    let in_area = |m: &OsmRef| {
        known_refs.contains(m)
            || (m.t == OsmType::Way && way_ids.contains(&m.id))
            || (m.t == OsmType::Node && pos.get(&m.id).is_some_and(|c| near(*c)))
    };
    let rels: Vec<&OscElement> = latest
        .values()
        .filter(|e| e.r.t == OsmType::Relation && e.tags.as_ref().is_some_and(meaningful))
        .collect();
    let (placed, other): (Vec<&OscElement>, Vec<&OscElement>) =
        rels.into_iter().partition(|e| known_refs.contains(&e.r) || e.members.iter().any(|m| in_area(&m.0)));
    let todo: Vec<&OscElement> = placed.into_iter().chain(other.into_iter().take(MAX_UNPLACED_RELATIONS)).collect();
    // Children first, so a route_master edited with its routes gets their lines.
    let mut todo = todo;
    todo.sort_by_key(|e| e.members.iter().any(|m| m.0.t == OsmType::Relation));
    for (i, r) in todo.iter().enumerate() {
        report(progress, "Reading the shapes of edited relations", Some(i as f32 / todo.len() as f32));
        let mut all: Vec<Feature> = known.to_vec();
        all.extend(edits.features.iter().cloned());
        if let Some(f) = full(&api, r.r, &all)?.filter(|f| touches_area(f, area)) {
            edits.features.push(f);
        }
    }
    Ok(edits)
}

/// The current state of one object as a feature, wherever it is. None when it
/// does not exist, is deleted, or has no shape (a relation of relations none
/// of which is in `known`).
pub fn object(r: OsmRef, known: &[Feature]) -> Result<Option<Feature>> {
    let api = OsmApi::new()?;
    if let Some(f) = full(&api, r, known)? {
        return Ok(Some(f));
    }
    // A route_master: its lines are its routes'.
    if r.t != OsmType::Relation {
        return Ok(None);
    }
    let Some(els) = api.get(&format!("{}/relation/{}.json", api.base(), r.id))? else { return Ok(None) };
    let Some(me) = els.iter().find(|e| e.osm() == Some(r)) else { return Ok(None) };
    let mut children: Vec<Feature> = Vec::new();
    for m in me.members.iter().filter(|m| m.t == "relation").take(20) {
        if let Some(f) = full(&api, OsmRef::relation(m.r), known)? {
            children.push(f);
        }
    }
    full(&api, r, &children)
}

/// An element with its nodes and member ways, from the API's /full call.
fn full(api: &OsmApi, r: OsmRef, known: &[Feature]) -> Result<Option<Feature>> {
    let url = match r.t {
        OsmType::Node => format!("{}/node/{}.json", api.base(), r.id),
        t => format!("{}/{}/{}/full.json", api.base(), t.name(), r.id),
    };
    let Some(els) = api.get(&url)? else { return Ok(None) };
    Ok(feature_from(r, &els, known))
}

/// Builds the feature `r` from an API answer holding it and its parts.
/// Member relations take their lines from `known`.
pub(crate) fn feature_from(r: OsmRef, els: &[ApiElement], known: &[Feature]) -> Option<Feature> {
    let me = els.iter().find(|e| e.osm() == Some(r) && e.visible)?;
    let coords: HashMap<i64, Coord> =
        els.iter().filter(|e| e.t == "node").filter_map(|e| Some((e.id, [e.lon?, e.lat?]))).collect();
    let way_pts = |nodes: &[i64]| -> Vec<(i64, Coord)> { nodes.iter().filter_map(|n| coords.get(n).map(|c| (*n, *c))).collect() };
    let tags = me.tags.clone();
    match r.t {
        OsmType::Node => Some(make_feature(r, tags, Geometry::Point(coords.get(&r.id).copied()?), None)),
        OsmType::Way => {
            let g = way_geometry(&tags, &me.nodes, &way_pts(&me.nodes))?;
            let ends = Some((*me.nodes.first()?, *me.nodes.last()?));
            Some(make_feature(r, tags, g, ends))
        }
        OsmType::Relation => {
            let ways: HashMap<i64, &ApiElement> = els.iter().filter(|e| e.t == "way").map(|e| (e.id, e)).collect();
            let parts: Vec<(Vec<(i64, Coord)>, &str)> = me
                .members
                .iter()
                .filter(|m| m.t == "way")
                .filter_map(|m| Some((way_pts(&ways.get(&m.r)?.nodes), m.role.as_str())))
                .filter(|p| p.0.len() >= 2)
                .collect();
            let pts: Vec<Coord> = me.members.iter().filter(|m| m.t == "node").filter_map(|m| coords.get(&m.r).copied()).collect();
            let children: Vec<i64> = me.members.iter().filter(|m| m.t == "relation").map(|m| m.r).collect();
            let g = if parts.is_empty() && pts.is_empty() && !children.is_empty() {
                let lines: Vec<Vec<Coord>> = known
                    .iter()
                    .filter(|f| f.osm.t == OsmType::Relation && children.contains(&f.osm.id))
                    .flat_map(|f| as_lines(&f.geom))
                    .collect();
                if lines.is_empty() {
                    return None;
                }
                Geometry::Lines(lines)
            } else {
                relation_geometry(&tags, parts, pts)?
            };
            let kind = tags.get("type").cloned().unwrap_or_default();
            let mut f = make_feature(r, tags, g, None);
            if kind == "route_master" {
                f.routes = children;
            } else if kind == "street" {
                f.street_ways =
                    me.members.iter().filter(|m| m.t == "way" && matches!(m.role.as_str(), "street" | "")).map(|m| m.r).collect();
            } else if kind == "waterway" {
                f.stream_ways =
                    me.members.iter().filter(|m| m.t == "way" && matches!(m.role.as_str(), "main_stream" | "")).map(|m| m.r).collect();
            }
            Some(f)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn els(json: &str) -> Vec<ApiElement> {
        #[derive(Deserialize)]
        struct R {
            elements: Vec<ApiElement>,
        }
        serde_json::from_str::<R>(json).unwrap().elements
    }

    #[test]
    fn builds_a_memorial_area_from_the_api() {
        // r22921105, Országzászló Emlékhely in Salgótarján, mapped on 9 December.
        let e = els(
            r#"{"elements":[
            {"type":"node","id":1,"lat":48.1,"lon":19.8,"version":1},
            {"type":"node","id":2,"lat":48.1,"lon":19.801,"version":1},
            {"type":"node","id":3,"lat":48.101,"lon":19.801,"version":1},
            {"type":"way","id":10,"nodes":[1,2,3,1],"version":1},
            {"type":"relation","id":22921105,"version":1,"members":[{"type":"way","ref":10,"role":"outer"}],
             "tags":{"type":"multipolygon","historic":"memorial","name":"Országzászló Emlékhely"}}]}"#,
        );
        let f = feature_from(OsmRef::relation(22921105), &e, &[]).unwrap();
        assert!(matches!(f.geom, Geometry::Polygon(_)));
        assert_eq!(f.name(), Some("Országzászló Emlékhely"));
    }

    #[test]
    fn edits_replace_the_extract() {
        let point = |id, name: &str| make_feature(OsmRef::node(id), [("name".to_string(), name.to_string())].into(), Geometry::Point([19.8, 48.1]), None);
        let mut features = vec![point(1, "Millenniumi emlékpark"), point(2, "other")];
        let edits = Edits { changesets: 1, edited: [OsmRef::node(1), OsmRef::node(9)].into(), features: vec![point(1, "Millenniumi tabló")] };
        edits.apply(&mut features);
        let names: Vec<_> = features.iter().filter_map(|f| f.name()).collect();
        assert_eq!(names, ["other", "Millenniumi tabló"]);
    }
}
