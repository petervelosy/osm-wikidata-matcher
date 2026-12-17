//! House and vehicle types (docs/BUSINESS-LOGIC.md § 4.12). Objects built
//! after one design carry its code (`building:design=Á.K.III.`, the
//! Wekerletelep house types; OSM wiki: Key:building:design) and vehicles on
//! display their model (`model=*`, § 4.5). A type with a Wikidata item gets
//! it as `building:design:wikidata` / `model:wikidata` on every object of
//! that type that lacks it, the secondary-key pattern of Key:wikidata. A type
//! without an item is offered for creation.
//!
//! A house type's item is found by its OSM tag (P1282 "building:design=…"),
//! or by the item the area's other objects of that design carry. A vehicle
//! model is first looked for by models.rs; one it does not find is offered.

use crate::model::*;
use crate::models::{vehicle, Vehicle};
use crate::secondary::{Entity, Source, TagSuggestion};
use crate::wikidata::Sparql;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DESIGN: &str = "building:design";
pub const DESIGN_LINK: &str = "building:design:wikidata";
pub const MODEL: &str = "model";
pub const MODEL_LINK: &str = "model:wikidata";

/// "Type of building", a metaclass: a house type is an instance of it and a
/// subclass of building (Q41176).
pub const TYPE_OF_BUILDING: (&str, &str) = ("Q811102", "type of building");
pub const BUILDING: (&str, &str) = ("Q41176", "building");

/// The class of a vehicle type item, by the vehicle's kind.
fn model_class(v: Vehicle) -> (&'static str, &'static str) {
    match v {
        Vehicle::Aircraft => ("Q15056995", "aircraft model"),
        Vehicle::Rail => ("Q811704", "rolling stock class"),
        Vehicle::Military => ("Q100710213", "combat vehicle model"),
        Vehicle::Road => ("Q3231690", "car model"),
        Vehicle::Ship => ("Q559026", "ship class"),
    }
}

/// A type with no Wikidata item: offered for creation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeItem {
    /// `building:design` or `model`.
    pub key: String,
    /// `building:design:wikidata` or `model:wikidata`.
    pub link_key: String,
    pub value: String,
    /// The objects of the type that lack the link.
    pub objects: Vec<OsmRef>,
    /// Instance of (P31): type of building, or the vehicle's kind of model.
    pub class: (String, String),
    /// Subclass of (P279): building, for a house type.
    pub parent: Option<(String, String)>,
    /// The OSM tag (P1282), for a house type: how it is found again.
    pub tag: Option<String>,
}

/// The link suggestion for a type with an item: every object lacking it.
pub fn suggestion(key: &str, link_key: &str, value: &str, objects: &[OsmRef], qid: &str, label: &str, why: &str) -> TagSuggestion {
    TagSuggestion {
        id: format!("{}|{link_key}|{value}", objects[0]),
        key: link_key.to_string(),
        primary: objects[0],
        members: objects.to_vec(),
        text: value.to_string(),
        source: Source::Design,
        from_tag: key.to_string(),
        candidates: vec![Entity {
            qid: qid.to_string(),
            label: label.to_string(),
            description: None,
            sitelinks: 0,
            born: None,
            died: None,
            human: false,
            score: 1.0,
            reasons: vec![why.to_string()],
        }],
        confident: true,
        linked: false,
    }
}

/// Objects by value of `key`: (with the link, without it).
fn by_value<'a>(features: &'a [Feature], key: &str, link: &str, keep: impl Fn(&Feature) -> bool) -> BTreeMap<String, (Vec<&'a Feature>, Vec<&'a Feature>)> {
    let mut out: BTreeMap<String, (Vec<&Feature>, Vec<&Feature>)> = BTreeMap::new();
    for f in features.iter().filter(|f| keep(f)) {
        let Some(v) = f.tags.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) else { continue };
        let e = out.entry(v.to_string()).or_default();
        if f.tags.contains_key(link) {
            e.0.push(f);
        } else {
            e.1.push(f);
        }
    }
    out
}

/// The item most of the linked objects carry.
fn carried(linked: &[&Feature], link: &str) -> Option<String> {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for f in linked {
        if let Some(q) = f.tags.get(link).filter(|q| q.starts_with('Q') && !q.contains(';')) {
            *n.entry(q).or_default() += 1;
        }
    }
    n.into_iter().max_by_key(|(_, c)| *c).map(|(q, _)| q.to_string())
}

/// Items naming `building:design=<value>` as their OSM tag (P1282).
fn items_by_tag(sparql: &Sparql, values: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for chunk in values.chunks(200) {
        let lits = chunk.iter().map(|v| serde_json::to_string(&format!("{DESIGN}={v}")).unwrap_or_default()).collect::<Vec<_>>().join(" ");
        let Ok(rows) = sparql.query_any(&format!("SELECT ?item ?t WHERE {{ VALUES ?t {{ {lits} }} ?item wdt:P1282 ?t }}")) else { continue };
        for r in rows {
            let (Some(q), Some(t)) = (r.get("item").and_then(crate::wikidata::qid), r.get("t")) else { continue };
            if let Some(v) = t.value.strip_prefix(&format!("{DESIGN}=")) {
                out.insert(v.to_string(), q);
            }
        }
    }
    out
}

/// House types and vehicle models of the area: links to offer and items to create.
/// `models` are models.rs's suggestions: vehicles it found a model for are left to it.
pub fn find(features: &[Feature], sparql: &Sparql, models: &[TagSuggestion], lang: &str) -> (Vec<TagSuggestion>, Vec<TypeItem>) {
    let mut links = Vec::new();
    let mut create = Vec::new();
    // House types.
    let designs = by_value(features, DESIGN, DESIGN_LINK, |f| f.tags.contains_key("building") || f.tags.contains_key("building:part"));
    let unknown: Vec<String> = designs.iter().filter(|(_, (l, _))| carried(l, DESIGN_LINK).is_none()).map(|(v, _)| v.clone()).collect();
    let tagged = if unknown.is_empty() { BTreeMap::new() } else { items_by_tag(sparql, &unknown) };
    let mut found: Vec<(String, String, String)> = Vec::new();
    for (v, (linked, open)) in &designs {
        if open.is_empty() {
            continue;
        }
        let objects: Vec<OsmRef> = open.iter().map(|f| f.osm).collect();
        if let Some(q) = carried(linked, DESIGN_LINK) {
            found.push((v.clone(), q, format!("{} other objects of this design carry it", linked.len())));
        } else if let Some(q) = tagged.get(v) {
            found.push((v.clone(), q.clone(), format!("its item names the tag {DESIGN}={v} (P1282)")));
        } else {
            create.push(TypeItem {
                key: DESIGN.into(),
                link_key: DESIGN_LINK.into(),
                value: v.clone(),
                objects,
                class: (TYPE_OF_BUILDING.0.into(), TYPE_OF_BUILDING.1.into()),
                parent: Some((BUILDING.0.into(), BUILDING.1.into())),
                tag: Some(format!("{DESIGN}={v}")),
            });
        }
    }
    let qids: Vec<String> = found.iter().map(|(_, q, _)| q.clone()).collect::<BTreeSet<_>>().into_iter().collect();
    let names = crate::facts::labels(sparql, &qids, lang);
    for (v, q, why) in found {
        let objects: Vec<OsmRef> = designs[&v].1.iter().map(|f| f.osm).collect();
        let label = names.get(&q).map(|(l, _)| l.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| q.clone());
        links.push(suggestion(DESIGN, DESIGN_LINK, &v, &objects, &q, &label, &why));
    }
    // Vehicle models models.rs found nothing for.
    let covered: BTreeSet<OsmRef> = models.iter().flat_map(|t| t.members.iter().copied()).collect();
    let mut kinds: BTreeMap<String, Vehicle> = BTreeMap::new();
    for f in features {
        if let (Some(v), Some(m)) = (vehicle(f), f.tags.get(MODEL)) {
            kinds.entry(m.trim().to_string()).or_insert(v);
        }
    }
    let vehicles = by_value(features, MODEL, MODEL_LINK, |f| vehicle(f).is_some());
    for (v, (linked, open)) in &vehicles {
        let open: Vec<&&Feature> = open.iter().filter(|f| !covered.contains(&f.osm)).collect();
        if open.is_empty() {
            continue;
        }
        let objects: Vec<OsmRef> = open.iter().map(|f| f.osm).collect();
        if let Some(q) = carried(linked, MODEL_LINK) {
            links.push(suggestion(MODEL, MODEL_LINK, v, &objects, &q, &q, &format!("{} other vehicles of this model carry it", linked.len())));
            continue;
        }
        let (cq, cl) = model_class(kinds[v]);
        create.push(TypeItem {
            key: MODEL.into(),
            link_key: MODEL_LINK.into(),
            value: v.clone(),
            objects,
            class: (cq.into(), cl.into()),
            parent: None,
            tag: None,
        });
    }
    create.sort_by(|a, b| b.objects.len().cmp(&a.objects.len()).then(a.value.cmp(&b.value)));
    (links, create)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: i64, tags: &[(&str, &str)]) -> Feature {
        Feature {
            osm: OsmRef { t: OsmType::Way, id },
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [19.1, 47.4],
            bbox: BBox { min_lon: 19.1, min_lat: 47.4, max_lon: 19.1, max_lat: 47.4 },
            geom: Geometry::Point([19.1, 47.4]),
            ends: None,
            street_ways: vec![],
            stream_ways: vec![],
            routes: vec![],
        }
    }

    #[test]
    fn a_design_others_carry_goes_to_the_rest() {
        let features = vec![
            f(1, &[("building", "apartments"), ("building:design", "S.E.V."), ("building:design:wikidata", "Q142179852")]),
            f(2, &[("building", "apartments"), ("building:design", "S.E.V.")]),
            f(3, &[("building", "apartments"), ("building:design", "S.E.V.")]),
            // Not a building: left alone.
            f(4, &[("building:design", "S.E.V.")]),
        ];
        let designs = by_value(&features, DESIGN, DESIGN_LINK, |f| f.tags.contains_key("building"));
        let (linked, open) = &designs["S.E.V."];
        assert_eq!(carried(linked, DESIGN_LINK).as_deref(), Some("Q142179852"));
        assert_eq!(open.iter().map(|f| f.osm.id).collect::<Vec<_>>(), [2, 3]);
        let s = suggestion(DESIGN, DESIGN_LINK, "S.E.V.", &[open[0].osm, open[1].osm], "Q142179852", "S.E.V. house type", "why");
        assert_eq!(s.key, "building:design:wikidata");
        assert_eq!(s.members.len(), 2);
        assert_eq!(s.id, "w2|building:design:wikidata|S.E.V.");
    }

    #[test]
    fn a_list_or_a_typo_is_never_the_item() {
        let a = f(1, &[("building:design:wikidata", "Q1;Q2")]);
        let b = f(2, &[("building:design:wikidata", "1")]);
        assert_eq!(carried(&[&a, &b], DESIGN_LINK), None);
    }
}
