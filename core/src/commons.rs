//! The Commons categories of an item's image (P18), for items without a
//! category (P373). Often the image sits in a category made for the item
//! that nobody linked on Wikidata ("Saint Bartholomew church in Hegyeshalom"
//! for Q12354000). Nothing on Commons says whose a category is, and checks
//! (connected items, other items' P373, collections) still left one offer in
//! four wrong in Sopron, so the mapper picks. Asked only when an item is
//! opened: one cached request, nothing during the analysis.

use crate::geom::haversine_m;
use crate::model::*;
use crate::names::words;
use crate::secondary::{Entity, Source, TagSuggestion};
use crate::text::{normalize, NameScorer};
use crate::wikidata::Sparql;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

const API: &str = "https://commons.wikimedia.org/w/api.php";

/// The file's visible (non-hidden) categories, without "Category:".
pub fn image_categories(sparql: &Sparql, file: &str) -> Result<Vec<String>> {
    let title = format!("File:{file}");
    let r = sparql.mediawiki(
        API,
        &[("action", "query"), ("titles", title.as_str()), ("prop", "categories"), ("clshow", "!hidden"), ("cllimit", "max")],
    )?;
    Ok(r["query"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["categories"].as_array().into_iter().flatten())
        .filter_map(|c| c["title"].as_str())
        .map(|t| t.trim_start_matches("Category:").to_string())
        .collect())
}

// ---------------------------------------------------------------------------
// Categories without a Wikidata item

/// Files of an object's category lie around it; a topic's ("2013 in Sopron",
/// "Towers in Sopron") spread over the town. 80 % of the points within this.
const OBJECT_SPREAD_M: f64 = 150.0;
/// How far the files' middle may be from the object, on top of their spread.
const CATEGORY_RADIUS_M: f64 = 150.0;
/// Below this an English category against a Hungarian name is a guess:
/// "Várhely observation tower" on the peak Várhely (0.51).
const MIN_SCORE: f64 = 0.55;
/// Categories asked for their files, at most: one request each.
const MAX_CATEGORIES: usize = 1500;

/// What a category's title says it is.
#[derive(Debug, PartialEq)]
enum CategoryKind {
    /// A house: "Ógabona tér 28 (Sopron)". Its street and number.
    Address(String, String),
    /// A street: "Fácán utca, Sopron", "Rue Victor Hugo".
    Street,
    /// Anything else: a bust, a school, a villa.
    Other,
}

/// The title without the place: "(Sopron)", ", Sopron" and the area's own words.
fn title_core(title: &str, area_words: &[String]) -> String {
    let mut t = title.to_string();
    while let (Some(a), Some(b)) = (t.find('('), t.rfind(')')) {
        if a >= b {
            break;
        }
        t.replace_range(a..=b, " ");
    }
    normalize(&t)
        .split(' ')
        .filter(|w| !w.is_empty() && !area_words.iter().any(|a| a == w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every language's street words, written as `normalize` writes titles.
fn street_words() -> &'static std::collections::HashSet<String> {
    static S: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let w = words();
        w.street_after.iter().chain(&w.street_before).map(|x| normalize(x)).collect()
    })
}

fn category_kind(core: &str) -> CategoryKind {
    let toks: Vec<&str> = core.split(' ').collect();
    let street = |t: &&str| street_words().contains(*t);
    let digit = |t: &&str| t.starts_with(|c: char| c.is_ascii_digit());
    let Some(sw) = toks.iter().rposition(street) else {
        // A name and a number with no street word, glued or none at all:
        // "Minoritenplatz 9", "Graben 31".
        if let Some(i) = toks.iter().position(digit).filter(|&i| i > 0 && toks[i..].iter().all(|t| digit(t) || t.len() == 1)) {
            return CategoryKind::Address(toks[..i].join(" "), toks[i..].join(" "));
        }
        return CategoryKind::Other;
    };
    // The number after the street: "Ógabona tér 28", "Csatkai Endre utca 6-8",
    // "Fegyvertár utca 2A".
    if let Some(i) = toks.iter().skip(sw + 1).position(digit).map(|i| i + sw + 1) {
        return CategoryKind::Address(toks[..i].join(" "), toks[i..].join(" "));
    }
    CategoryKind::Street
}

/// How long a category's photo coordinates are kept: a house's photos rarely
/// move, and a first analysis is held to Wikimedia's 200 requests a minute
/// (383 categories, 2 minutes, in Szombathely).
const KEEP: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// A file's coordinate, and whether it is where the photo was taken from.
/// Commons keeps the camera location ({{Location}}) as a file's primary
/// coordinate and the object location ({{Object location}}) as a secondary.
#[derive(Clone, Copy)]
struct FilePoint {
    at: Coord,
    camera: bool,
}

/// The coordinates of a category's files (the first 50), None if Commons
/// did not answer.
fn file_points(sparql: &Sparql, title: &str) -> Option<Vec<FilePoint>> {
    let r = sparql
        .mediawiki_kept(
            KEEP,
            API,
            &[
                ("action", "query"),
                ("generator", "categorymembers"),
                ("gcmtitle", &format!("Category:{title}")),
                ("gcmtype", "file"),
                ("gcmlimit", "50"),
                ("prop", "coordinates"),
                ("coprimary", "all"),
                ("colimit", "500"),
            ],
        )
        .ok()?;
    Some(
        r["query"]["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|p| p["coordinates"].as_array().into_iter().flatten())
            .filter_map(|c| {
                Some(FilePoint { at: [c["lon"].as_f64()?, c["lat"].as_f64()?], camera: c["primary"].as_bool().unwrap_or(false) })
            })
            .collect(),
    )
}

/// A set, not a thing: Commons names sets "<plural> in <place>" in every
/// country: "Fountains in Szombathely", "Aerial photographs of Szombathely",
/// whose few located photos can lie close together.
fn is_set(title: &str, root: &str) -> bool {
    // Commons' subcategories of a thing, named the same way everywhere:
    // "Interior of …", "Pulpit of the Lutheran church in Sopron".
    let head = title.split_whitespace().next().unwrap_or("").to_lowercase();
    if PART_HEADS.contains(&head.as_str()) {
        return true;
    }
    let root = root.split(" (").next().unwrap_or(root);
    // "1974 in Sopron"
    if title.strip_suffix(root.trim()).is_some_and(|h| {
        let h = h.trim_end().trim_end_matches(" in").trim_end_matches(" of");
        h.len() == 4 && h.chars().all(|c| c.is_ascii_digit())
    }) {
        return true;
    }
    [" in ", " of "].iter().any(|sep| {
        title
            .strip_suffix(&format!("{sep}{}", root.trim()))
            .and_then(|head| head.split_whitespace().last())
            .is_some_and(|w| w.ends_with('s') && w.chars().count() > 3)
    })
}

/// First words of Commons' subcategories about a part or a view of a thing.
const PART_HEADS: &[&str] = &[
    "interior", "interiors", "exterior", "details", "views", "view", "pulpit", "pulpits", "altar", "altars", "pews",
    "organ", "organs", "ceiling", "ceilings", "windows", "stained-glass", "frescos", "frescoes", "paintings", "trains",
    "people", "photos", "maps", "plans", "drawings", "night", "aerial",
];

/// An event at a place, not the place: a year in the brackets,
/// "Michaelerplatz (Sommeruni Wien/Salzburg 2016)".
fn is_event(title: &str) -> bool {
    let Some(a) = title.find('(') else { return false };
    title[a..].split(|c: char| !c.is_ascii_digit()).any(|n| n.len() == 4)
}

/// A street or square: a way or a street relation, not a bus stop named after it.
fn is_road(f: &Feature) -> bool {
    (f.osm.t != OsmType::Node
        && f.tags.get("highway").is_some_and(|h| !matches!(h.as_str(), "bus_stop" | "platform" | "elevator")))
        || f.tags.get("type").is_some_and(|t| t == "street")
        || f.tags.get("place").is_some_and(|p| p == "square")
}

/// Categories of things in the area that no Wikidata item knows, offered as
/// `wikimedia_commons=Category:…` for the OSM object they show. Found under
/// the area's own category (its item's P373) with PetScan, placed by their
/// files' coordinates, and matched by name or address nearby. Nothing on
/// Commons says what a category is about; its files' spread and its words
/// do, in any language.
pub fn category_links(
    features: &[Feature],
    area: &Area,
    items: &[crate::wikidata::WdItem],
    lang: &str,
    created: &[String],
    sparql: &Sparql,
    progress: ProgressFn,
) -> Result<CommonsFinds> {
    let Some(area_q) = area.tags.get("wikidata").filter(|q| q.starts_with('Q')) else { return Ok(CommonsFinds::default()) };
    let rows = sparql.query_any(&format!("SELECT ?c WHERE {{ wd:{area_q} wdt:P373 ?c }}"))?;
    let Some(root) = rows.iter().filter_map(|r| r.get("c")).map(|v| v.value.clone()).next() else { return Ok(CommonsFinds::default()) };
    report(progress, "Finding Commons categories without a Wikidata item", None);
    let v = sparql.mediawiki(
        "https://petscan.toolforge.org/",
        &[
            ("language", "commons"),
            ("project", "wikimedia"),
            ("categories", root.as_str()),
            ("depth", "5"),
            ("ns[14]", "1"),
            ("ns[0]", "0"),
            ("wikidata_item", "without"),
            ("doit", "1"),
        ],
    )?;
    let titles: Vec<String> = v["*"][0]["a"]["*"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["title"].as_str())
        .map(|t| t.replace('_', " "))
        .filter(|t| !is_event(t))
        .collect();
    // The mapper's own: PetScan leaves them out once the item is linked
    // (Üvegfúvók, created 9 December, was then on no list at all).
    let mut titles = titles;
    for c in created {
        if !titles.contains(c) {
            titles.push(c.clone());
        }
    }

    // Words of the area's names and addresses, to ask only about categories
    // sharing a rarer one with something here.
    let addr = |f: &Feature| {
        let t = |k: &str| f.tags.get(k).map(|s| s.as_str()).unwrap_or("");
        format!("{} {}", t("addr:street"), t("addr:housenumber")).trim().to_string()
    };
    let texts: Vec<String> =
        features.iter().flat_map(|f| [f.name().unwrap_or("").to_string(), addr(f)]).filter(|s| !s.is_empty()).collect();
    let scorer = NameScorer::new(texts.iter().map(|s| s.as_str()));
    let max_df = (scorer.docs() / 100).max(60);
    let mut area_words: Vec<String> = normalize(&area.name).split(' ').map(String::from).collect();
    area_words.extend(normalize(&root).split(' ').map(String::from));
    // The area's category name, as a phrase: "… in Szombathely", "(Szombathely)".
    let place = format!(" {} ", title_core(&root, &[]));
    let wanted: Vec<(String, String)> = titles
        .into_iter()
        .filter_map(|t| {
            let core = title_core(&t, &area_words);
            let rare = core.split(' ').any(|w| w.chars().count() >= 4 && !w.chars().all(|c| c.is_ascii_digit()) && {
                let df = scorer.df(w);
                df >= 1 && df <= max_df
            });
            // Things not on the map share no word with it, but name the place:
            // "Old prison building in Szombathely".
            // The brackets count: "A21 052 (Salgótarján)" (title_core drops them).
            let named = place.trim().chars().count() >= 4 && format!(" {} ", normalize(&t)).contains(&place);
            (created.contains(&t) || (!is_set(&t, &root) && (rare || named))).then_some((t, core))
        })
        .take(MAX_CATEGORIES)
        .collect();

    // Objects that could carry a category: none yet, and no Wikidata item,
    // whose own category comes from the item. A category without an item
    // next to an object with one is a part of it: "Kunsthistorisches Museum
    // Wien (Grand staircase)", "Café Central Interior" (Vienna, 23 November).
    let open: Vec<&Feature> = features
        .iter()
        .filter(|f| !f.tags.contains_key("wikimedia_commons") && !f.tags.contains_key("wikidata"))
        .collect();
    // Rows whose name differs from the category's: never sure.
    let mut loose: HashSet<(OsmRef, String)> = HashSet::new();
    let mut by_object: BTreeMap<OsmRef, Vec<Entity>> = BTreeMap::new();
    let mut members: HashMap<OsmRef, Vec<OsmRef>> = HashMap::new();
    // Objects with an item: a category without one beside them is a part.
    let known: Vec<&Feature> = features.iter().filter(|f| f.tags.contains_key("wikidata")).collect();
    let mut new_items: Vec<NewItem> = Vec::new();
    for (i, (title, core)) in wanted.iter().enumerate() {
        report(progress, &format!("Placing {} Commons categories by their photos", wanted.len()), Some(i as f32 / wanted.len() as f32));
        let Some(files) = file_points(sparql, title) else { continue };
        // Both kinds place the category and find its object: a camera stands
        // a few dozen metres off. Only object locations say where it is.
        let pts: Vec<Coord> = files.iter().map(|p| p.at).collect();
        let objects: Vec<Coord> = files.iter().filter(|p| !p.camera).map(|p| p.at).collect();
        let mut cameras: Vec<Coord> = files.iter().filter(|p| p.camera).map(|p| p.at).collect();
        cameras.dedup();
        let Some((mid, spread)) = middle(&pts) else { continue };
        if spread > OBJECT_SPREAD_M {
            continue;
        }
        let kind = category_kind(core);
        if !area.contains(mid) {
            continue;
        }
        let part_of = known.iter().any(|f| {
            haversine_m(mid, f.center) <= CATEGORY_RADIUS_M + spread
                && !is_road(f)
                && f.name().is_some_and(|n| scorer.similarity(core, n) >= 0.3)
        });
        let address = match &kind {
            CategoryKind::Address(..) => Some(address_of(title, &area_words)),
            _ => None,
        };
        let mut new_item = (!part_of).then(|| NewItem {
            category: title.clone(),
            label: address.clone().unwrap_or_else(|| label_of(title, &area_words)),
            coord: mid,
            // Only object locations that agree, near the photos: one photo's
            // object 6 km off made "Plaques in Sopronkőhida" a place.
            object_coord: middle(&objects)
                .filter(|(m, sp)| *sp <= OBJECT_SPREAD_M && haversine_m(*m, mid) <= CATEGORY_RADIUS_M + spread)
                .map(|(m, _)| m),
            object_points: objects.len() as u32,
            cameras: cameras.clone(),
            photos: pts.len() as u32,
            address,
            kind: match &kind {
                CategoryKind::Address(..) => "house",
                CategoryKind::Street => "street",
                CategoryKind::Other => "other",
            }
            .into(),
            objects: vec![],
            existing: vec![],
            // What the title says it is: a house is a building.
            classes: match &kind {
                CategoryKind::Address(..) => vec![("Q41176".into(), "building".into())],
                CategoryKind::Street => vec![("Q79007".into(), "street".into())],
                CategoryKind::Other => vec![],
            },
        });
        let mut found: Vec<(f64, f64, &Feature, String)> = Vec::new();
        for f in &open {
            let d = haversine_m(mid, f.center);
            if d > CATEGORY_RADIUS_M + spread {
                continue;
            }
            let (sim, why) = match &kind {
                // A house: the building with that address.
                CategoryKind::Address(street, number) => {
                    let same = f.tags.contains_key("building")
                        && f.tags.get("addr:street").is_some_and(|s| normalize(s) == *street)
                        && f.tags.get("addr:housenumber").is_some_and(|h| normalize(h) == *number);
                    (if same { 1.0 } else { 0.0 }, "same address".to_string())
                }
                CategoryKind::Street if is_road(f) => (scorer.similarity(core, f.name().unwrap_or("")), "street of that name".to_string()),
                CategoryKind::Other if !is_road(f) => (scorer.similarity(core, f.name().unwrap_or("")), "name".to_string()),
                _ => (0.0, String::new()),
            };
            if sim < 0.3 {
                continue;
            }
            if sim < 0.9 {
                loose.insert((f.osm, title.clone()));
            }
            found.push((0.7 * sim + 0.3 * (-d / 80.0).exp(), d, f, why));
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(best) = found.first().map(|x| x.0) else {
            new_items.extend(new_item);
            continue;
        };
        // The category goes to its best object, or to each of a close tie;
        // a street once, not once per way.
        let mut taken: Vec<OsmRef> = Vec::new();
        for (score, d, f, why) in found.iter().filter(|x| x.0 >= MIN_SCORE && best - x.0 < 0.1) {
            if taken.contains(&f.osm) {
                continue;
            }
            let group = street_members(f, &open);
            taken.extend(group.iter().copied());
            let mut reasons = vec![format!("{why} {:.0}%", if why == "same address" { 100.0 } else { (score - 0.3 * (-d / 80.0).exp()) / 0.7 * 100.0 })];
            reasons.push(format!("{} photo{} with coordinates, {d:.0} m from the object", pts.len(), if pts.len() == 1 { "" } else { "s" }));
            by_object.entry(f.osm).or_default().push(Entity {
                qid: format!("Category:{title}"),
                label: title.clone(),
                description: Some("Commons category without a Wikidata item".into()),
                sitelinks: pts.len() as u32,
                born: None,
                died: None,
                human: false,
                score: score.min(1.0),
                reasons,
            });
            if let Some(n) = new_item.as_mut() {
                n.objects.extend(group.iter().copied());
            }
            members.entry(f.osm).or_insert(group);
        }
        new_items.extend(new_item);
    }
    report(progress, "Finding classes for new items", None);
    classes_from_parents(sparql, &mut new_items);
    report(progress, "Looking for Wikidata items of Commons categories", None);
    // PetScan's answer is a day old at most; items made since have the link.
    let titles: Vec<String> = new_items.iter().map(|n| n.category.clone()).collect();
    if let Ok(have) = category_items(sparql, &titles) {
        new_items.retain(|n| created.contains(&n.category) || !have.contains_key(&n.category));
    }
    existing_items(sparql, items, lang, &scorer, &area_words, &mut new_items);
    let links = by_object
        .into_iter()
        .map(|(osm, mut cands)| {
            cands.sort_by(|a, b| b.score.total_cmp(&a.score));
            let lead = cands[0].score - cands.get(1).map(|c| c.score).unwrap_or(0.0);
            let confident = cands[0].score >= 0.75 && (cands.len() == 1 || lead >= 0.15) && !loose.contains(&(osm, cands[0].label.clone()));
            let text = cands[0].label.clone();
            TagSuggestion {
                id: format!("{osm}|wikimedia_commons|{text}"),
                key: "wikimedia_commons".into(),
                primary: osm,
                members: members.remove(&osm).unwrap_or_else(|| vec![osm]),
                text,
                source: Source::Commons,
                from_tag: "Commons".into(),
                candidates: cands,
                confident,
                linked: false,
            }
        })
        .collect();
    Ok(CommonsFinds { links, new_items })
}

/// What the Commons step finds.
#[derive(Debug, Default)]
pub struct CommonsFinds {
    /// `wikimedia_commons` for OSM objects.
    pub links: Vec<TagSuggestion>,
    /// Categories that could be Wikidata items.
    pub new_items: Vec<NewItem>,
}

/// A Commons category of a thing in the area that no Wikidata item knows:
/// a Wikidata item to create. Everything here comes from Commons, never from
/// OSM, which may not be copied into Wikidata (ODbL).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewItem {
    /// The title, without "Category:".
    pub category: String,
    /// The title without the place, to start the label from.
    pub label: String,
    /// The middle of its photos' coordinates, both kinds: to place it.
    pub coord: Coord,
    /// The middle of its object locations: where the thing is, the only
    /// coordinate that goes to Wikidata. None when its photos give only where
    /// they were taken from.
    pub object_coord: Option<Coord>,
    pub object_points: u32,
    /// Where its photos were taken from (camera locations).
    pub cameras: Vec<Coord>,
    pub photos: u32,
    /// "house", "street" or "other", from the title.
    pub kind: String,
    /// The street address the title gives: "Szily János utca 18".
    pub address: Option<String>,
    /// The OSM objects it was matched to, which get the item once created.
    pub objects: Vec<OsmRef>,
    /// Classes for "instance of" (P31): the parent categories' P4224.
    pub classes: Vec<(String, String)>,
    /// Wikidata items that may be this already, best first: the category is
    /// then connected to one instead of making another.
    pub existing: Vec<crate::secondary::Entity>,
}

/// Items that may already be a category's thing: those whose Commons category
/// (P373) is the title, which Commons does not count as a link; and items here
/// with the same street address or a like name near the photos. Items with
/// another Commons category have their own: this one is a part or a view.
fn existing_items(
    sparql: &Sparql,
    items: &[crate::wikidata::WdItem],
    lang: &str,
    scorer: &NameScorer,
    area_words: &[String],
    new_items: &mut [NewItem],
) {
    // Names without the place, which every name here may carry: "Szombathely
    // Bus Station" is no "szombathelyi gettó".
    let core = |s: &str| title_core(s, area_words);
    let mut by_p373: HashMap<String, Vec<(String, String, Option<String>)>> = HashMap::new();
    for chunk in new_items.chunks(200) {
        let values = chunk
            .iter()
            .map(|n| format!("\"{}\"", n.category.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(" ");
        let q = format!(
            "SELECT ?c ?item ?label ?desc WHERE {{ VALUES ?c {{ {values} }} ?item wdt:P373 ?c . \
             OPTIONAL {{ ?item rdfs:label ?label FILTER(LANG(?label) = \"{lang}\") }} \
             OPTIONAL {{ ?item schema:description ?desc FILTER(LANG(?desc) = \"{lang}\") }} }}"
        );
        let Ok(rows) = sparql.query_any(&q) else { continue };
        for r in &rows {
            let (Some(c), Some(item)) = (r.get("c"), r.get("item")) else { continue };
            let qid = item.value.rsplit('/').next().unwrap_or("").to_string();
            let label = r.get("label").map(|l| l.value.clone()).unwrap_or_else(|| qid.clone());
            by_p373.entry(c.value.clone()).or_default().push((qid, label, r.get("desc").map(|d| d.value.clone())));
        }
    }
    for n in new_items.iter_mut() {
        let mut found: Vec<crate::secondary::Entity> = Vec::new();
        let entity = |qid: &str, label: &str, description: Option<String>, score: f64, reasons: Vec<String>| crate::secondary::Entity {
            qid: qid.to_string(),
            label: label.to_string(),
            description,
            sitelinks: 0,
            born: None,
            died: None,
            human: false,
            score,
            reasons,
        };
        for (qid, label, desc) in by_p373.get(&n.category).into_iter().flatten() {
            found.push(entity(qid, label, desc.clone(), 1.0, vec!["its Commons category (P373) is this one".into()]));
        }
        for it in items {
            if found.iter().any(|e| e.qid == it.qid) || it.commons_category.as_ref().is_some_and(|c| *c != n.category) {
                continue;
            }
            let Some(d) = it.coords.iter().map(|c| haversine_m(*c, n.coord)).min_by(f64::total_cmp) else { continue };
            if d > 250.0 {
                continue;
            }
            let same_address = n.address.as_ref().zip(it.address.as_ref()).is_some_and(|(a, b)| normalize(a) == normalize(b));
            // A house is its address, not its street's name.
            let sim = if n.kind == "house" {
                0.0
            } else {
                it.names.iter().map(|m| scorer.similarity(&core(&n.label), &core(m))).fold(0.0, f64::max)
            };
            let (sim, why) = if same_address { (1.0, "same street address".to_string()) } else { (sim, format!("name {:.0}%", sim * 100.0)) };
            if sim < 0.75 {
                continue;
            }
            let label = it.label.clone().or_else(|| it.names.first().cloned()).unwrap_or_else(|| it.qid.clone());
            found.push(entity(
                &it.qid,
                &label,
                it.description.clone(),
                (0.7 * sim + 0.3 * (-d / 80.0).exp()).min(0.99),
                vec![why, format!("{d:.0} m from its photos")],
            ));
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        found.truncate(8);
        n.existing = found;
    }
}

/// The title without "(Place)" and ", Place": "Szily János utca 2, Szombathely
/// (Eölbey-ház)" is "Szily János utca 2 (Eölbey-ház)".
fn label_of(title: &str, area_words: &[String]) -> String {
    let is_place = |s: &str| {
        let n = normalize(s);
        !n.is_empty() && n.split(' ').all(|w| area_words.iter().any(|a| a == w))
    };
    let mut out = String::new();
    let mut rest = title;
    while let Some(a) = rest.find('(') {
        let Some(b) = rest[a..].find(')').map(|b| a + b) else { break };
        out.push_str(&rest[..a]);
        if !is_place(&rest[a + 1..b]) {
            out.push_str(&rest[a..=b]);
        }
        rest = &rest[b + 1..];
    }
    out.push_str(rest);
    // ", Szombathely", also before a bracket: ", Szombathely (Bőle-ház)";
    // commas inside brackets stay.
    let mut parts: Vec<String> = vec![String::new()];
    let mut depth = 0;
    for c in out.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().unwrap().push(c);
    }
    let mut label = parts[0].clone();
    for p in &parts[1..] {
        let (head, tail) = p.split_once('(').map(|(h, t)| (h, format!("({t}"))).unwrap_or((p.as_str(), String::new()));
        if is_place(head) {
            label.push(' ');
            label.push_str(&tail);
        } else {
            label.push(',');
            label.push_str(p);
        }
    }
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The address in a house's title: the label without its brackets.
fn address_of(title: &str, area_words: &[String]) -> String {
    let l = label_of(title, area_words);
    let l = l.split('(').next().unwrap_or(&l);
    l.replace(", ", " ").trim().to_string()
}

/// The parent categories' "category contains" (P4224): "Houses in
/// Szombathely" holds houses. One Commons request per 50 categories, one query.
fn classes_from_parents(sparql: &Sparql, items: &mut [NewItem]) {
    let mut parents: HashMap<String, Vec<String>> = HashMap::new();
    for chunk in items.chunks(50) {
        let titles = chunk.iter().map(|n| format!("Category:{}", n.category)).collect::<Vec<_>>().join("|");
        let mut cont: Option<String> = None;
        loop {
            let mut params = vec![
                ("action", "query"),
                ("prop", "categories"),
                ("titles", titles.as_str()),
                ("clshow", "!hidden"),
                ("cllimit", "max"),
            ];
            if let Some(c) = &cont {
                params.push(("clcontinue", c.as_str()));
            }
            let Ok(r) = sparql.mediawiki_kept(KEEP, API, &params) else { break };
            for p in r["query"]["pages"].as_array().into_iter().flatten() {
                let title = p["title"].as_str().unwrap_or("").trim_start_matches("Category:").to_string();
                for c in p["categories"].as_array().into_iter().flatten() {
                    if let Some(c) = c["title"].as_str() {
                        parents.entry(title.clone()).or_default().push(c.trim_start_matches("Category:").to_string());
                    }
                }
            }
            cont = r["continue"]["clcontinue"].as_str().map(String::from);
            if cont.is_none() {
                break;
            }
        }
    }
    let all: HashSet<&String> = parents.values().flatten().collect();
    if all.is_empty() {
        return;
    }
    let values = all.iter().map(|c| format!("\"{}\"", c.replace('\\', "\\\\").replace('"', "\\\""))).collect::<Vec<_>>().join(" ");
    let q = format!(
        "SELECT ?c ?class ?label WHERE {{ VALUES ?c {{ {values} }} ?cat wdt:P373 ?c ; wdt:P4224 ?class . \
         OPTIONAL {{ ?class rdfs:label ?label FILTER(LANG(?label) = \"en\") }} }}"
    );
    let Ok(rows) = sparql.query_any(&q) else { return };
    let mut contains: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for r in &rows {
        let (Some(c), Some(class)) = (r.get("c"), r.get("class")) else { continue };
        let q = class.value.rsplit('/').next().unwrap_or("").to_string();
        // A thing with photos is no human ("Statues of people in …").
        if q == "Q5" {
            continue;
        }
        let label = r.get("label").map(|l| l.value.clone()).unwrap_or_else(|| q.clone());
        let v = contains.entry(c.value.clone()).or_default();
        if !v.iter().any(|(x, _)| *x == q) {
            v.push((q, label));
        }
    }
    for n in items.iter_mut() {
        for p in parents.get(&n.category).into_iter().flatten() {
            for c in contains.get(p).into_iter().flatten() {
                if !n.classes.contains(c) {
                    n.classes.push(c.clone());
                }
            }
        }
    }
}

/// The Wikidata items that link these categories (titles without
/// "Category:"), asked fresh after the mapper created items. Asked of Wikidata
/// by sitelink: Commons records the link later, and still called the first
/// item made with the app unconnected after it was created (23 November).
pub fn category_items(sparql: &Sparql, categories: &[String]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for chunk in categories.chunks(50) {
        let titles = chunk.iter().map(|c| format!("Category:{c}")).collect::<Vec<_>>().join("|");
        let r = sparql.mediawiki_kept(
            std::time::Duration::ZERO,
            "https://www.wikidata.org/w/api.php",
            &[("action", "wbgetentities"), ("sites", "commonswiki"), ("titles", titles.as_str()), ("props", "sitelinks")],
        )?;
        for (q, e) in r["entities"].as_object().into_iter().flatten() {
            if let Some(t) = e["sitelinks"]["commonswiki"]["title"].as_str().filter(|_| q.starts_with('Q')) {
                out.insert(t.trim_start_matches("Category:").to_string(), q.clone());
            }
        }
    }
    Ok(out)
}

/// Wikidata items for a search text, for "instance of": (Q-id, label,
/// description). Searched in the area's language, which also finds English
/// words ("szobor" and "sculpture" both work); shown in English, the app's
/// language, as the classes from the parent categories are.
pub fn search_items(sparql: &Sparql, text: &str, lang: &str) -> Result<Vec<(String, String, String)>> {
    let r = sparql.mediawiki(
        "https://www.wikidata.org/w/api.php",
        &[("action", "wbsearchentities"), ("type", "item"), ("limit", "8"), ("search", text), ("language", lang), ("uselang", "en")],
    )?;
    Ok(r["search"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some((
                e["id"].as_str()?.to_string(),
                e["label"].as_str().unwrap_or("").to_string(),
                e["description"].as_str().unwrap_or("").to_string(),
            ))
        })
        .collect())
}

/// The ways of the same street around a street's way, or the object alone.
fn street_members(f: &Feature, open: &[&Feature]) -> Vec<OsmRef> {
    if !f.tags.contains_key("highway") || f.osm.t == OsmType::Relation {
        return vec![f.osm];
    }
    let name = f.name();
    let mut out: Vec<OsmRef> = open
        .iter()
        .filter(|g| g.tags.contains_key("highway") && g.osm.t == OsmType::Way && g.name() == name && haversine_m(g.center, f.center) < 1000.0)
        .map(|g| g.osm)
        .collect();
    out.sort_by_key(|r| (*r != f.osm, *r));
    out
}

/// The middle of a category's photos and the distance holding 80 % of them.
fn middle(pts: &[Coord]) -> Option<(Coord, f64)> {
    if pts.is_empty() {
        return None;
    }
    let med = |i: usize| {
        let mut v: Vec<f64> = pts.iter().map(|p| p[i]).collect();
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mid = [med(0), med(1)];
    let mut d: Vec<f64> = pts.iter().map(|p| haversine_m(mid, *p)).collect();
    d.sort_by(f64::total_cmp);
    Some((mid, d[(d.len() - 1) * 8 / 10]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sopron, 22 November: the three kinds, and the area's name taken off.
    #[test]
    fn category_kinds() {
        let area = vec!["sopron".to_string()];
        let k = |t: &str| category_kind(&title_core(t, &area));
        assert_eq!(k("Ógabona tér 28 (Sopron)"), CategoryKind::Address("ogabona ter".into(), "28".into()));
        assert_eq!(k("Csatkai Endre utca 6-8 (Sopron)"), CategoryKind::Address("csatkai endre utca".into(), "6 8".into()));
        assert_eq!(k("Fácán utca, Sopron"), CategoryKind::Street);
        assert_eq!(k("Rue Victor Hugo"), CategoryKind::Street);
        assert_eq!(k("Bust of Ottmár Muhr (Sopron)"), CategoryKind::Other);
        assert_eq!(k("2013 in Sopron"), CategoryKind::Other);
        let wien = vec!["vienna".to_string(), "wien".to_string()];
        let k = |t: &str| category_kind(&title_core(t, &wien));
        assert_eq!(k("Minoritenplatz 9, Vienna"), CategoryKind::Address("minoritenplatz".into(), "9".into()));
        assert_eq!(k("Graben 31, Vienna"), CategoryKind::Address("graben".into(), "31".into()));
        assert_eq!(k("Café Neko"), CategoryKind::Other);
        assert!(is_event("Michaelerplatz (Sommeruni Wien/Salzburg 2016)"));
        assert!(!is_event("Café Raimund (Vienna)"));
        assert_eq!(title_core("Bust of Ottmár Muhr (Sopron)", &area), "bust of ottmar muhr");
    }

    /// Szombathely, 23 November: the place comes off a new item's label.
    #[test]
    fn labels_of_new_items() {
        let area = vec!["szombathely".to_string()];
        assert_eq!(label_of("Szily János utca 18 (Szombathely)", &area), "Szily János utca 18");
        assert_eq!(label_of("Szily János utca 30, Szombathely (Bőle-ház)", &area), "Szily János utca 30 (Bőle-ház)");
        assert_eq!(label_of("Kossuth Lajos utca 7, Szombathely", &area), "Kossuth Lajos utca 7");
        assert_eq!(label_of("Old prison building in Szombathely", &area), "Old prison building in Szombathely");
        assert_eq!(label_of("Guzsalyos nő (Tar István)", &area), "Guzsalyos nő (Tar István)");
        assert_eq!(address_of("Szily János utca 30, Szombathely (Bőle-ház)", &area), "Szily János utca 30");
        assert_eq!(address_of("Szily János utca, 23 (Szombathely)", &area), "Szily János utca 23");
        assert!(is_set("Fountains in Szombathely", "Szombathely"));
        assert!(is_set("Aerial photographs of Szombathely", "Szombathely"));
        assert!(is_set("Religious buildings in Szombathely", "Szombathely"));
        assert!(!is_set("Statue of James Joyce in Szombathely", "Szombathely"));
        assert!(!is_set("Town Hall in Szombathely", "Szombathely"));
        assert!(!is_set("Saint Quirinus of Sescia church", "Szombathely"));
        assert!(is_set("1974 in Sopron", "Sopron"));
        assert!(is_set("Pulpit of the Lutheran church in Sopron", "Sopron"));
        assert!(is_set("Interior of Saint Jude Thaddeus church in Sopron", "Sopron"));
        assert!(!is_set("Pan-European Picnic kopjafa memorial", "Sopron"));
    }

    #[test]
    fn spread_of_photos() {
        let (_, s) = middle(&[[16.59, 47.68], [16.5901, 47.6801], [16.5899, 47.68]]).unwrap();
        assert!(s < 20.0, "{s}");
        let (_, s) = middle(&[[16.59, 47.68], [16.60, 47.69], [16.58, 47.67], [16.61, 47.66], [16.57, 47.70]]).unwrap();
        assert!(s > OBJECT_SPREAD_M, "{s}");
    }
}
