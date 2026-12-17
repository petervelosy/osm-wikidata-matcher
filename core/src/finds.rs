//! Mappable things from Wikipedia (docs/BUSINESS-LOGIC.md § 4.11): an area's
//! articles (the town's own, its quarters', lists about it) are read by an
//! OpenAI model, which names the things standing there that have a name of
//! their own: buildings, monuments, parks, natural features. Each is checked
//! like a fact (§ 4.10: its sentence word for word in the text), compared
//! with the Wikidata items and the Commons categories already known here,
//! and offered as a new item. Nothing is created unless the mapper creates it.
//!
//! OSM data never goes into Wikidata: the OSM objects named like a find only
//! say where it may be mapped, for linking once its item exists.

use crate::facts::{self, Cand, Dropped, Fact, Raw, Source};
use crate::model::Feature;
use crate::text::{normalize, word_similarity};
use crate::wikidata::Sparql;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Characters of one area article given to the model: town articles are long.
const MAX_AREA_ARTICLE: usize = 150_000;
/// Name similarity for an item, a Commons category or an OSM object to be the same thing.
const SAME_NAME: f64 = 0.8;

/// An article to read for an area.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArticleRef {
    pub lang: String,
    pub title: String,
    /// Why it is offered: the area's own article, a part of it, a list.
    pub why: String,
}

/// Places that are parts of a town on OSM.
const PART_PLACES: &[&str] = &["suburb", "quarter", "neighbourhood", "borough", "village", "hamlet", "isolated_dwelling", "locality"];

fn wikipedia_api(lang: &str) -> String {
    format!("https://{lang}.wikipedia.org/w/api.php")
}

/// SPARQL on QLever, then on the official service when QLever fails or finds nothing.
fn query_both(sparql: &Sparql, q: &str) -> Vec<crate::wikidata::Row> {
    use crate::wikidata::Endpoint;
    match sparql.query(Endpoint::QLever, q) {
        Ok(rows) if !rows.is_empty() => rows,
        _ => sparql.query(Endpoint::Wdqs, q).unwrap_or_default(),
    }
}

/// Articles of items in this language, by Q-id.
fn sitelinks(sparql: &Sparql, qids: &[String], lang: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let site = format!("{lang}wiki");
    for chunk in qids.chunks(50) {
        let ids = chunk.join("|");
        let Ok(r) = sparql.mediawiki(
            "https://www.wikidata.org/w/api.php",
            &[("action", "wbgetentities"), ("ids", ids.as_str()), ("props", "sitelinks"), ("sitefilter", site.as_str())],
        ) else {
            continue;
        };
        for q in chunk {
            if let Some(t) = r["entities"][q.as_str()]["sitelinks"][site.as_str()]["title"].as_str() {
                out.insert(q.clone(), t.to_string());
            }
        }
    }
    out
}

/// The area's parts from OSM: place objects inside it with their article
/// (`wikipedia=hu:…`) or item (`wikidata`), whose article is looked up.
fn parts_from_osm(sparql: &Sparql, places: &[Feature], lang: &str) -> Vec<String> {
    let mut titles = Vec::new();
    let mut by_item = Vec::new();
    for f in places {
        if !f.tags.get("place").is_some_and(|p| PART_PLACES.contains(&p.as_str())) {
            continue;
        }
        match f.tags.get("wikipedia").and_then(|w| w.split_once(':')).filter(|(l, _)| *l == lang) {
            Some((_, t)) => titles.push(t.trim().to_string()),
            None => {
                if let Some(q) = f.tags.get("wikidata").filter(|q| q.starts_with('Q') && !q.contains(';')) {
                    by_item.push(q.clone());
                }
            }
        }
    }
    titles.extend(sitelinks(sparql, &by_item, lang).into_values());
    titles.sort();
    titles.dedup();
    titles
}

/// Items not to read for things: single objects (they have coordinates, and
/// their own item), people, organisations, roads and transport lines, events
/// and sports seasons.
fn not_topics(sparql: &Sparql, qids: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for chunk in qids.chunks(300) {
        let v = crate::wikidata::values(chunk);
        for q in [
            format!("SELECT DISTINCT ?x WHERE {{ VALUES ?x {{ {v} }} ?x wdt:P625 ?c }}"),
            format!(
                "SELECT DISTINCT ?x WHERE {{ VALUES ?x {{ {v} }} VALUES ?r {{ wd:Q5 wd:Q43229 wd:Q83620 wd:Q1656682 wd:Q27020041 }} ?x wdt:P31/wdt:P279* ?r }}"
            ),
        ] {
            for r in sparql.query_any(&q).unwrap_or_default() {
                if let Some(x) = r.get("x").and_then(crate::wikidata::qid) {
                    out.insert(x);
                }
            }
        }
    }
    out
}

/// Titles about the area in its Wikipedia: those starting with its name
/// (prefix search: "Salgótarján látnivalói", "Salgótarjáni zsinagóga"), those
/// with its name in them (title search: "Belváros (Salgótarján)"), the town
/// article's links naming it, and the articles of its Wikipedia category and
/// that category's subcategories (P910, the item's main category).
fn about_area(sparql: &Sparql, api: &str, area_title: &str, area_q: &str, lang: &str) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    let stem = {
        let n = normalize(area_title);
        let n = n.split(" (").next().unwrap_or(&n).to_string();
        if n.chars().count() > 6 { n.chars().take(n.chars().count() - 1).collect::<String>() } else { n }
    };
    let names = |t: &str| normalize(t).contains(&stem);
    if let Ok(r) = sparql.mediawiki(api, &[("action", "query"), ("list", "prefixsearch"), ("pssearch", area_title), ("pslimit", "100")]) {
        for x in r["query"]["prefixsearch"].as_array().into_iter().flatten() {
            if let Some(t) = x["title"].as_str() {
                out.push((t.to_string(), "about the area"));
            }
        }
    }
    let intitle = format!("intitle:\"{area_title}\"");
    if let Ok(r) = sparql.mediawiki(api, &[("action", "query"), ("list", "search"), ("srsearch", intitle.as_str()), ("srnamespace", "0"), ("srlimit", "100")]) {
        for x in r["query"]["search"].as_array().into_iter().flatten() {
            if let Some(t) = x["title"].as_str().filter(|t| names(t)) {
                out.push((t.to_string(), "about the area"));
            }
        }
    }
    if let Ok(r) = sparql.mediawiki(api, &[("action", "query"), ("prop", "links"), ("titles", area_title), ("plnamespace", "0"), ("pllimit", "max")]) {
        for x in r["query"]["pages"][0]["links"].as_array().into_iter().flatten() {
            if let Some(t) = x["title"].as_str().filter(|t| names(t)) {
                out.push((t.to_string(), "linked from the area's article"));
            }
        }
    }
    // The area's category: its articles, and those of its subcategories.
    let cat = sparql
        .mediawiki("https://www.wikidata.org/w/api.php", &[("action", "wbgetclaims"), ("entity", area_q), ("property", "P910")])
        .ok()
        .and_then(|r| r["claims"]["P910"][0]["mainsnak"]["datavalue"]["value"]["id"].as_str().map(String::from))
        .and_then(|c| sitelinks(sparql, &[c.clone()], lang).remove(&c));
    if let Some(cat) = cat {
        let members = |title: &str| -> Vec<(String, i64)> {
            sparql
                .mediawiki(api, &[("action", "query"), ("list", "categorymembers"), ("cmtitle", title), ("cmtype", "page|subcat"), ("cmlimit", "max")])
                .ok()
                .map(|r| {
                    r["query"]["categorymembers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|m| Some((m["title"].as_str()?.to_string(), m["ns"].as_i64()?)))
                        .collect()
                })
                .unwrap_or_default()
        };
        for (t, ns) in members(&cat) {
            if ns == 0 {
                out.push((t, "in the area's category"));
            } else if ns == 14 {
                for (t2, ns2) in members(&t) {
                    if ns2 == 0 {
                        out.push((t2, "in the area's category"));
                    }
                }
            }
        }
    }
    out
}

/// The area's own articles, its parts' (from OSM, then Wikidata), lists and
/// topic articles about it (its architecture, sights, churches…), in the
/// area's language; its own article in English too.
pub fn area_articles(sparql: &Sparql, area_q: &str, lang: &str, places: &[Feature]) -> Result<Vec<ArticleRef>> {
    let mut out: Vec<ArticleRef> = Vec::new();
    let push = |out: &mut Vec<ArticleRef>, l: &str, t: String, why: &str| {
        if !out.iter().any(|a| a.lang == l && a.title == t) {
            out.push(ArticleRef { lang: l.to_string(), title: t, why: why.to_string() });
        }
    };
    let own = sitelinks(sparql, &[area_q.to_string()], lang).remove(area_q);
    if let Some(t) = &own {
        push(&mut out, lang, t.clone(), "the area's article");
    }
    if lang != "en" {
        if let Some(t) = sitelinks(sparql, &[area_q.to_string()], "en").remove(area_q) {
            push(&mut out, "en", t, "the area's article");
        }
    }
    // Parts: OSM's place objects, then Wikidata's settlements and parts located in the area.
    for t in parts_from_osm(sparql, places, lang) {
        push(&mut out, lang, t, "a part of the area");
    }
    let parts = format!(
        "SELECT DISTINCT ?t WHERE {{ ?x wdt:P131 wd:{area_q} . ?x wdt:P31/wdt:P279* ?c . \
         VALUES ?c {{ wd:Q486972 wd:Q123705 wd:Q2983893 wd:Q188509 }} \
         ?a schema:about ?x ; schema:isPartOf <https://{lang}.wikipedia.org/> ; schema:name ?t }}"
    );
    let mut ts: Vec<String> = query_both(sparql, &parts).iter().filter_map(|r| r.get("t").map(|v| v.value.clone())).collect();
    ts.sort();
    for t in ts {
        push(&mut out, lang, t, "a part of the area");
    }
    // Lists and topics: about the area, without single objects, people, organisations or lines.
    if let Some(title) = &own {
        let api = wikipedia_api(lang);
        let found = about_area(sparql, &api, title, area_q, lang);
        let titles: Vec<String> = found.iter().map(|(t, _)| t.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        let items = facts::titles_to_items(sparql, lang, &titles);
        let qids: Vec<String> = items.values().cloned().collect::<BTreeSet<_>>().into_iter().collect();
        let skip = not_topics(sparql, &qids);
        let lists: BTreeSet<String> = {
            let v = crate::wikidata::values(&qids);
            if qids.is_empty() {
                BTreeSet::new()
            } else {
                sparql
                    .query_any(&format!("SELECT DISTINCT ?x WHERE {{ VALUES ?x {{ {v} }} ?x wdt:P31 wd:Q13406463 }}"))
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|r| r.get("x").and_then(crate::wikidata::qid))
                    .collect()
            }
        };
        let starts = |t: &str| normalize(t).starts_with(&normalize(title));
        let mut topics: Vec<(String, &str)> = Vec::new();
        for (t, why) in found {
            if &t == title || items.get(&t).is_some_and(|q| skip.contains(q) || q == area_q) {
                continue;
            }
            // An article with no item is a stub or a line's page, unless its title is the area's topic.
            if !items.contains_key(&t) && !starts(&t) {
                continue;
            }
            let why = if items.get(&t).is_some_and(|q| lists.contains(q)) { "a list about the area" } else { why };
            topics.push((t, why));
        }
        // Lists first, then titles starting with the area's name ("Salgótarján látnivalói"), then the rest.
        let rank = |(t, why): &(String, &str)| (*why != "a list about the area", !starts(t));
        topics.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.0.cmp(&b.0)));
        for (t, why) in topics {
            push(&mut out, lang, t, why);
        }
    }
    Ok(out)
}

/// A thing as the model names it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawFind {
    pub name: String,
    pub name_en: Option<String>,
    pub kind: String,
    pub kind_en: String,
    /// One of `SORTS` or `ORGANISATION`.
    #[serde(default)]
    pub sort: String,
    pub address: Option<String>,
    pub quote: String,
    pub facts: Vec<Raw>,
}

fn schema() -> Value {
    let sorts: Vec<&str> = SORTS.iter().map(|s| s.key).chain([ORGANISATION]).collect();
    json!({
        "type": "object", "additionalProperties": false, "required": ["things"],
        "$defs": { "when": facts::when_schema() },
        "properties": { "things": { "type": "array", "items": {
            "type": "object", "additionalProperties": false,
            "required": ["name", "name_en", "kind", "kind_en", "sort", "address", "quote", "facts"],
            "properties": {
                "name": { "type": "string" },
                "name_en": { "type": ["string", "null"] },
                "kind": { "type": "string" },
                "kind_en": { "type": "string" },
                "sort": { "type": "string", "enum": sorts },
                "address": { "type": ["string", "null"] },
                "quote": { "type": "string" },
                "facts": { "type": "array", "items": facts::fact_schema() }
            }
        } } }
    })
}

fn instructions() -> String {
    let sorts: String = SORTS.iter().map(|s| format!("  {}: {}\n", s.key, s.about)).collect();
    format!(
        "You read a Wikipedia article about a place (a town, a district, a region) or a list about it, and name the \
         mappable things it says stand, or stood, in that place: buildings, churches, chapels, monuments, statues, \
         memorials, plaques, fountains, parks, gardens, cemeteries, bridges, towers, castles, ruins, museums, schools, \
         stations, mines, and natural features such as caves, springs, streams, rocks, notable trees and hills. A person \
         checks each one before it becomes a Wikidata item.\n\nRules for things:\n\
         - Only things with a name of their own, or a name the text clearly uses for them (Szent József-templom, \
         Petőfi-szobor). Not events, people, streets, the settlement itself or its quarters.\n\
         - Not companies, mining companies, trusts, societies or other organisations (names with Rt., Zrt., Kft., \
         Ltd., GmbH, Tröszt): only the mines, works and buildings they had, by those things' own names.\n\
         - name: the thing's own name, in its base form, in the language of the place; when the text is in another \
         language and gives the local name, use the local name. No explanations in brackets. name_en: its English \
         name if you know it, else null.\n\
         - kind: what it is, in the text's language; kind_en: the same in English, short and general (church, statue, \
         memorial plaque, school building, park).\n\
         - sort: the one that fits best:\n{sorts}  {ORGANISATION}: a company, society or institution with no building of \
         its own named here (it will be left out)\n\
         - address: its street address or street when the text gives it, else null.\n\
         - quote: the sentence that names it, character for character as it is in the text.\n\
         - facts: what the text states about this thing, as below; source is always 0. Most things have few or none.\n\
         - Give each thing once. None: an empty list.\n\nRules for facts:\n{}\nProperties:\n{}",
        facts::FACT_RULES,
        facts::property_list()
    )
}

/// Asks the model for the things one article names.
pub fn ask(key: &str, model: &str, area_name: &str, src: &Source) -> Result<(Vec<RawFind>, String)> {
    let user = format!("The place: {area_name}\n\n=== Text 0: {} {} ===\n{}\n", src.site, src.title, src.text);
    let (parsed, model) = facts::openai(key, model, &instructions(), &user, "things", schema())?;
    let things = serde_json::from_value(parsed["things"].clone()).context("the model's answer has the wrong shape")?;
    Ok((things, model))
}

/// What is known about the area, from the analysis.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Known {
    /// The area's item.
    pub area_q: Option<String>,
    pub area_name: String,
    pub lang: String,
    /// The area's Wikidata items: Q-id and names.
    pub items: Vec<(String, Vec<String>)>,
    /// Commons categories without an item (task 1): category and label.
    pub categories: Vec<(String, String)>,
}

/// A thing found in the text, checked, as shown to the mapper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Find {
    /// The name, normalized: one find per name in an area.
    pub key: String,
    pub name: String,
    pub name_en: Option<String>,
    /// Other names it was found under (another article, another language).
    #[serde(default)]
    pub names: Vec<String>,
    pub kind: String,
    pub kind_en: String,
    /// What sort of thing it is (`SORTS`).
    #[serde(default)]
    pub sort: String,
    pub address: Option<String>,
    /// The language of the text it is from.
    pub lang: String,
    pub source: usize,
    pub quote: String,
    /// The article the sentence links for it.
    #[serde(default)]
    pub link: Option<String>,
    /// Classes for "instance of": the sort's, then those found by its kind; the first is offered.
    pub classes: Vec<Cand>,
    pub facts: Vec<Fact>,
    /// Its item, when its name, class and place say so.
    #[serde(default)]
    pub item: Option<Cand>,
    /// Items it may be, for the mapper to decide.
    pub items: Vec<Cand>,
    /// A Commons category without an item that may be it (task 1).
    pub category: Option<String>,
    /// OSM objects of its sort named like it (those carrying its item first).
    pub objects: Vec<Feature>,
    /// Where it stands (`status`).
    #[serde(default)]
    pub status: String,
}

impl Find {
    pub fn all_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.name_en.as_deref()).chain(self.names.iter().map(String::as_str))
    }
}

/// The version of the checks; finds checked by an older one are checked again.
pub const VERSION: u32 = 2;

/// What reading an area's articles gave, kept per area.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Finds {
    pub read: Vec<ArticleRef>,
    pub sources: Vec<Source>,
    pub finds: Vec<Find>,
    pub dropped: Vec<Dropped>,
    pub model: String,
    #[serde(default)]
    pub version: u32,
}

/// The name is in the quote: every word of it of 4+ letters is there, by its
/// first four letters, as inflection changes the end ("szobor", "szobrot").
/// A kind word alone ("szobor") does not name "Kossuth-szobor".
pub fn named_in(name: &str, quote: &str) -> bool {
    let q = normalize(quote);
    let words: Vec<&str> = q.split(' ').collect();
    let long: Vec<String> = normalize(name).split(' ').filter(|w| w.chars().count() >= 4).map(String::from).collect();
    !long.is_empty()
        && long.iter().all(|w| {
            let stem: String = w.chars().take(4).collect();
            words.iter().any(|x| x.starts_with(&stem))
        })
}

/// What sort of thing a find is. An item is the thing only when it is of the
/// sort's classes (P31/P279*), an OSM object only when it carries one of the
/// sort's tags: the same name is not enough ("Karancs út" is not the Karancs
/// hotel, the village Zagyvapálfalva is not its station).
pub struct Sort {
    pub key: &'static str,
    /// What belongs here, for the model.
    pub about: &'static str,
    /// Classes an item of this sort is, through P31/P279*.
    pub roots: &'static [&'static str],
    /// The class a new item gets first, when the sort says it clearly.
    pub class: Option<&'static str>,
    /// OSM tags (key, value or "*") an object of this sort carries; none: any.
    pub osm: &'static [(&'static str, &'static str)],
    /// A building: Wikidata or OSM may have it as a plain building.
    pub built: bool,
}

const BUILDING_TAGS: &[(&str, &str)] = &[("building", "*")];

pub const SORTS: &[Sort] = &[
    Sort {
        key: "church",
        about: "church, chapel, cathedral, synagogue, mosque, monastery",
        roots: &["Q16970", "Q1370598", "Q108325", "Q2977", "Q44539", "Q32815", "Q34627", "Q44613"],
        class: Some("Q16970"),
        osm: &[
            ("amenity", "place_of_worship"),
            ("amenity", "monastery"),
            ("building", "church"),
            ("building", "chapel"),
            ("building", "cathedral"),
            ("building", "synagogue"),
            ("building", "mosque"),
            ("building", "temple"),
            ("building", "monastery"),
            ("building", "religious"),
        ],
        built: true,
    },
    Sort {
        key: "castle",
        about: "castle, fortress, castle ruin, manor house, palace",
        roots: &["Q23413", "Q57821", "Q751876", "Q879050", "Q16560", "Q109607"],
        class: Some("Q23413"),
        osm: &[
            ("historic", "castle"),
            ("historic", "fort"),
            ("historic", "manor"),
            ("historic", "palace"),
            ("historic", "ruins"),
            ("historic", "citywalls"),
            ("historic", "archaeological_site"),
            ("castle_type", "*"),
            ("building", "castle"),
            ("building", "palace"),
            ("building", "manor"),
        ],
        built: true,
    },
    Sort {
        key: "museum",
        about: "museum, gallery, exhibition site",
        roots: &["Q33506", "Q207694", "Q1007870"],
        class: Some("Q33506"),
        osm: &[("tourism", "museum"), ("tourism", "gallery"), ("amenity", "arts_centre")],
        built: true,
    },
    Sort {
        key: "station",
        about: "railway station, halt, bus station",
        roots: &["Q55488", "Q55678", "Q719456", "Q494829", "Q928830"],
        class: Some("Q55488"),
        osm: &[
            ("railway", "station"),
            ("railway", "halt"),
            ("public_transport", "station"),
            ("amenity", "bus_station"),
            ("building", "train_station"),
        ],
        built: true,
    },
    Sort {
        key: "railway",
        about: "railway line, narrow-gauge or rack railway, funicular",
        roots: &["Q728937", "Q22667", "Q378445"],
        class: Some("Q728937"),
        osm: &[
            ("route", "railway"),
            ("railway", "rail"),
            ("railway", "narrow_gauge"),
            ("railway", "light_rail"),
            ("railway", "funicular"),
            ("railway", "abandoned"),
            ("railway", "disused"),
            ("railway", "preserved"),
            ("railway", "razed"),
        ],
        built: false,
    },
    Sort {
        key: "watercourse",
        about: "river, stream, brook, canal",
        roots: &["Q355304", "Q4022", "Q47521", "Q12284"],
        class: Some("Q47521"),
        osm: &[("waterway", "*")],
        built: false,
    },
    Sort {
        key: "water",
        about: "lake, pond, reservoir",
        roots: &["Q15324", "Q23397", "Q131681", "Q3253281"],
        class: None,
        osm: &[("natural", "water"), ("water", "*"), ("landuse", "reservoir"), ("landuse", "basin")],
        built: false,
    },
    Sort {
        key: "spring",
        about: "spring, well",
        roots: &["Q124714"],
        class: Some("Q124714"),
        osm: &[("natural", "spring"), ("man_made", "spring_box"), ("man_made", "water_well"), ("amenity", "drinking_water")],
        built: false,
    },
    Sort {
        key: "landform",
        about: "mountain, hill, peak, plateau, valley, rock, basin, mountain range",
        roots: &["Q271669", "Q8502", "Q54050", "Q75520", "Q46831", "Q39816"],
        class: None,
        osm: &[
            ("natural", "peak"),
            ("natural", "hill"),
            ("natural", "ridge"),
            ("natural", "valley"),
            ("natural", "plateau"),
            ("natural", "cliff"),
            ("natural", "rock"),
            ("natural", "stone"),
            ("natural", "bare_rock"),
            ("natural", "saddle"),
            ("natural", "mountain_range"),
            ("natural", "arete"),
            ("natural", "gorge"),
            ("place", "locality"),
            ("place", "region"),
            ("boundary", "region"),
        ],
        built: false,
    },
    Sort { key: "cave", about: "cave", roots: &["Q35509"], class: Some("Q35509"), osm: &[("natural", "cave_entrance")], built: false },
    Sort {
        key: "mine",
        about: "mine, mine shaft, adit, quarry",
        roots: &["Q820477", "Q556186", "Q58917", "Q188040"],
        class: Some("Q820477"),
        osm: &[
            ("man_made", "adit"),
            ("man_made", "mineshaft"),
            ("man_made", "mine"),
            ("landuse", "quarry"),
            ("historic", "mine"),
            ("historic", "mine_shaft"),
            ("historic", "mine_adit"),
            ("industrial", "mine"),
        ],
        built: true,
    },
    Sort {
        key: "monument",
        about: "monument, memorial, statue, bust, sculpture, plaque, wayside cross, calvary",
        roots: &["Q4989906", "Q5003624", "Q179700", "Q860861", "Q721747", "Q575759"],
        class: None,
        osm: &[
            ("historic", "memorial"),
            ("historic", "monument"),
            ("historic", "wayside_cross"),
            ("historic", "wayside_shrine"),
            ("memorial", "*"),
            ("tourism", "artwork"),
            ("man_made", "cross"),
        ],
        built: false,
    },
    Sort {
        key: "park",
        about: "park, garden, cemetery, nature reserve",
        roots: &["Q22698", "Q1107656", "Q39614"],
        class: None,
        osm: &[
            ("leisure", "park"),
            ("leisure", "garden"),
            ("leisure", "nature_reserve"),
            ("landuse", "cemetery"),
            ("landuse", "recreation_ground"),
            ("amenity", "grave_yard"),
            ("boundary", "protected_area"),
        ],
        built: false,
    },
    Sort {
        key: "sports",
        about: "stadium, sports ground, sports hall, swimming pool",
        roots: &["Q483110", "Q1076486"],
        class: None,
        osm: &[
            ("leisure", "stadium"),
            ("leisure", "pitch"),
            ("leisure", "sports_centre"),
            ("leisure", "sports_hall"),
            ("leisure", "track"),
            ("leisure", "swimming_pool"),
            ("leisure", "ice_rink"),
            ("building", "stadium"),
            ("building", "sports_hall"),
        ],
        built: true,
    },
    Sort {
        key: "structure",
        about: "bridge, tower, observation tower, water tower, chimney",
        roots: &["Q12280", "Q12518", "Q1440300"],
        class: None,
        osm: &[("man_made", "bridge"), ("man_made", "tower"), ("man_made", "water_tower"), ("man_made", "chimney"), ("bridge", "*"), ("tower:type", "*"), ("building", "tower")],
        built: true,
    },
    Sort {
        key: "building",
        about: "any other building, or an institution in its own building: house, block of flats, school, library, \
                theatre, cultural centre, hotel, office, shop, factory, hospital",
        roots: &["Q41176", "Q3914", "Q27686", "Q24354", "Q7075", "Q83405", "Q1179791", "Q33506", "Q13226383"],
        class: None,
        osm: &[
            ("building", "*"),
            ("amenity", "*"),
            ("tourism", "hotel"),
            ("tourism", "hostel"),
            ("tourism", "guest_house"),
            ("tourism", "museum"),
            ("shop", "*"),
            ("office", "*"),
            ("craft", "*"),
            ("healthcare", "*"),
            ("historic", "building"),
            ("man_made", "works"),
            ("landuse", "industrial"),
        ],
        built: true,
    },
    Sort {
        key: "settlement",
        about: "housing estate, workers' or mining colony, farmstead, hamlet that is part of the place",
        roots: &["Q486972", "Q123705", "Q188509", "Q2983893", "Q12104567", "Q820254", "Q97161773"],
        class: None,
        osm: &[("place", "*"), ("landuse", "residential")],
        built: false,
    },
    Sort { key: "other", about: "anything else that stands on the ground and can be mapped", roots: &[], class: None, osm: &[], built: false },
];

/// Not mappable: a company, society or trust is not a place; its mines and buildings are, by their own names.
pub const ORGANISATION: &str = "organisation";

/// Classes no find is, whatever its name: people (Jesus), taxa (the roe deer),
/// events, ethnic groups, years, lists and disambiguation pages.
const NEVER: &[&str] = &["Q5", "Q16521", "Q1190554", "Q41710", "Q577", "Q3186692", "Q13406463", "Q4167410"];
/// Classes everything on the ground is: they say nothing about the sort.
const GENERIC: &[&str] = &["Q618123", "Q2221906", "Q811979", "Q41176"];

pub fn sort(key: &str) -> &'static Sort {
    SORTS.iter().find(|s| s.key == key).unwrap_or(SORTS.last().unwrap())
}

/// The sort from the English kind, for finds read before the model gave one.
pub fn sort_of(kind_en: &str) -> &'static str {
    let k = normalize(kind_en);
    let words: BTreeSet<String> = k.split(' ').map(|w| w.strip_suffix('s').filter(|_| w.len() > 4).unwrap_or(w).to_string()).collect();
    let has = |ws: &[&str]| ws.iter().any(|w| words.contains(*w));
    let table: &[(&str, &[&str])] = &[
        (ORGANISATION, &["company", "trust", "enterprise", "organisation", "organization", "association", "society"]),
        ("settlement", &["settlement", "estate", "colony", "farmstead", "hamlet", "puszta", "quarter"]),
        ("church", &["church", "chapel", "cathedral", "synagogue", "mosque", "monastery", "abbey", "basilica"]),
        ("station", &["station", "halt", "stop"]),
        ("railway", &["railway", "railroad", "funicular"]),
        ("castle", &["castle", "fortres", "fortress", "fort", "ruin", "manor", "palace", "chateau"]),
        ("mine", &["mine", "shaft", "adit", "quarry"]),
        ("museum", &["museum", "gallery", "exhibition"]),
        ("spring", &["spring", "well"]),
        ("watercourse", &["stream", "river", "brook", "creek", "canal"]),
        ("water", &["lake", "pond", "reservoir"]),
        ("cave", &["cave"]),
        ("landform", &["mountain", "hill", "peak", "plateau", "valley", "rock", "basin", "ridge", "range"]),
        ("monument", &["monument", "memorial", "statue", "sculpture", "plaque", "cros", "cross", "bust", "calvary"]),
        ("park", &["park", "garden", "cemetery", "reserve"]),
        ("sports", &["stadium", "sport", "pitch", "pool", "arena"]),
        (
            "building",
            &[
                "building", "house", "residential", "flat", "school", "library", "theatre", "theater", "hotel", "office", "centre", "center",
                "factory", "work", "glasswork", "hospital", "shop", "home", "hall", "cinema", "institute", "store", "inn", "restaurant",
            ],
        ),
        ("structure", &["bridge", "tower", "chimney"]),
    ];
    table.iter().find(|(_, ws)| has(ws)).map(|(k, _)| *k).unwrap_or("other")
}

/// A company by its name: "Salgótarjáni Kőszénbánya Rt.", "Nógrádi Szénbányászati Tröszt".
pub fn company_name(name: &str) -> bool {
    const FORMS: &[&str] =
        &["rt", "zrt", "nyrt", "kft", "bt", "reszvenytarsasag", "reszvenytarsulat", "troszt", "vallalat", "gmbh", "ltd", "inc", "plc"];
    normalize(name).split(' ').any(|w| FORMS.contains(&w))
}

/// Words of the find's kind ("vasútállomás", "templom"), which OSM and
/// Wikidata names often leave out or add.
fn kind_words(f: &Find) -> BTreeSet<String> {
    [f.kind.as_str(), f.kind_en.as_str()].iter().flat_map(|k| normalize(k).split(' ').filter(|w| w.len() >= 3).map(String::from).collect::<Vec<_>>()).collect()
}

/// A name without the kind's words: "zagyvapalfalva" for "Zagyvapálfalva vasútállomás".
fn core(name: &str, kind: &BTreeSet<String>) -> String {
    let stem = |w: &str| w.chars().take(5).collect::<String>();
    // The kind word, or it inflected ("vár", "vára"; "templom", "temploma").
    let is_kind = |w: &str| {
        kind.iter().any(|k| (k.len() >= 5 && stem(k) == stem(w)) || (w.starts_with(k.as_str()) && w.len() <= k.len() + 3))
    };
    normalize(name).split(' ').filter(|w| !is_kind(w)).collect::<Vec<_>>().join(" ")
}

/// How well another name names the find, 0..=1: by whole words, or the same
/// once the kind's words are left out ("Jézus Szíve templom" for "Jézus Szíve
/// főplébánia-templom", "Zagyvapálfalva" for its station).
fn name_score(f: &Find, other: &str) -> f64 {
    let kind = kind_words(f);
    let others = [other.to_string(), unbracketed(other)];
    f.all_names()
        .flat_map(|n| [n.to_string(), unbracketed(n)])
        .flat_map(|n| others.iter().map(move |o| (n.clone(), o.clone())))
        .map(|(n, o)| {
            let c = core(&n, &kind);
            let oc = core(&o, &kind);
            let same_core = c == oc && c.chars().count() >= 4;
            let joined = !c.is_empty() && c.replace(' ', "") == oc.replace(' ', "") && c.chars().count() >= 4;
            word_similarity(&n, &o).max(if same_core || joined { 0.95 } else { 0.0 })
        })
        .fold(0.0, f64::max)
}

/// A name without what is in brackets: "József lejtős akna" for "József lejtős akna (múzeum)".
fn unbracketed(name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The object carries one of the sort's tags; never a road, a platform or an administrative boundary.
pub fn fits_osm(s: &Sort, tags: &BTreeMap<String, String>) -> bool {
    let is = |k: &str, v: &str| tags.get(k).is_some_and(|x| x != "no" && (v == "*" || x == v));
    if is("highway", "*") && !is("bridge", "*") || is("public_transport", "platform") || is("public_transport", "stop_position") {
        return false;
    }
    if is("boundary", "administrative") || is("boundary", "statistical") || tags.get("place").is_some_and(|p| p == "subregion") {
        return false;
    }
    s.osm.is_empty() || s.osm.iter().any(|(k, v)| is(k, v)) || (s.built && BUILDING_TAGS.iter().any(|(k, v)| is(k, v)))
}

/// The OSM objects of the find's sort named like it, best first; a matching street counts.
pub fn objects_named(f: &Find, named: &[Feature]) -> Vec<Feature> {
    let s = sort(&f.sort);
    let street = f.address.as_deref().map(normalize).unwrap_or_default();
    let mut scored: Vec<(f64, &Feature)> = named
        .iter()
        .filter(|o| fits_osm(s, &o.tags))
        .filter_map(|o| {
            let mut sc = ["name", "name:en", "alt_name", "old_name", "official_name"]
                .iter()
                .filter_map(|k| o.tags.get(*k))
                .map(|n| name_score(f, n))
                .fold(0.0, f64::max);
            if sc < SAME_NAME {
                return None;
            }
            if o.tags.get("addr:street").is_some_and(|st| !street.is_empty() && street.contains(&normalize(st))) {
                sc += 0.05;
            }
            Some((sc, o))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(5).map(|(_, o)| o.clone()).collect()
}

/// The area's own items named like the thing.
fn known_items(f: &Find, known: &Known) -> Vec<String> {
    known.items.iter().filter(|(_, names)| names.iter().any(|n| name_score(f, n) >= SAME_NAME)).map(|(q, _)| q.clone()).collect()
}

/// The Commons category (task 1) named like the thing.
fn known_category(f: &Find, known: &Known) -> Option<String> {
    known
        .categories
        .iter()
        .map(|(c, l)| (name_score(f, l).max(name_score(f, c)), c))
        .filter(|(s, _)| *s >= 0.85)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c.clone())
}

/// Items whose label or alias in a search is like one of the names.
fn search_named(sparql: &Sparql, f: &Find) -> Vec<String> {
    let mut out = Vec::new();
    let mut ask = |text: &str, lang: &str| {
        let Ok(r) = sparql.mediawiki(
            "https://www.wikidata.org/w/api.php",
            &[("action", "wbsearchentities"), ("search", text), ("language", lang), ("uselang", lang), ("type", "item"), ("limit", "10")],
        ) else {
            return;
        };
        for s in r["search"].as_array().into_iter().flatten() {
            let names = [s["label"].as_str(), s["match"]["text"].as_str()];
            if names.iter().flatten().any(|n| name_score(f, n) >= SAME_NAME) {
                if let Some(q) = s["id"].as_str() {
                    out.push(q.to_string());
                }
            }
        }
    };
    ask(&f.name, &f.lang);
    if let Some(en) = &f.name_en {
        ask(en, "en");
    }
    for n in &f.names {
        ask(n, &f.lang);
    }
    out
}

/// What the app knows of a candidate item.
#[derive(Default)]
struct Entity {
    label: String,
    description: String,
    names: Vec<String>,
    places: Vec<String>,
    coord: Option<[f64; 2]>,
    reach: BTreeSet<String>,
}

fn entities(sparql: &Sparql, qids: &[String], lang: &str) -> BTreeMap<String, Entity> {
    let mut out = BTreeMap::new();
    let langs = format!("{lang}|en|mul");
    for chunk in qids.chunks(50) {
        let ids = chunk.join("|");
        let Ok(r) = sparql.mediawiki(
            "https://www.wikidata.org/w/api.php",
            &[("action", "wbgetentities"), ("ids", ids.as_str()), ("props", "labels|aliases|descriptions|claims"), ("languages", langs.as_str())],
        ) else {
            continue;
        };
        for q in chunk {
            let e = &r["entities"][q.as_str()];
            if e.is_null() || e.get("missing").is_some() {
                continue;
            }
            let pick = |k: &str| [lang, "mul", "en"].iter().find_map(|l| e[k][*l]["value"].as_str()).unwrap_or("").to_string();
            let mut names: Vec<String> = e["labels"].as_object().into_iter().flatten().filter_map(|(_, v)| v["value"].as_str().map(String::from)).collect();
            for (_, a) in e["aliases"].as_object().into_iter().flatten() {
                names.extend(a.as_array().into_iter().flatten().filter_map(|v| v["value"].as_str().map(String::from)));
            }
            let c = &e["claims"];
            let places = ["P131", "P276"]
                .iter()
                .flat_map(|p| c[*p].as_array().into_iter().flatten())
                .filter_map(|s| s["mainsnak"]["datavalue"]["value"]["id"].as_str().map(String::from))
                .collect();
            let coord = c["P625"][0]["mainsnak"]["datavalue"]["value"].as_object().and_then(|v| Some([v.get("longitude")?.as_f64()?, v.get("latitude")?.as_f64()?]));
            out.insert(q.clone(), Entity { label: pick("labels"), description: pick("descriptions"), names, places, coord, reach: BTreeSet::new() });
        }
    }
    // The classes they are, of those that say what they are.
    let roots: BTreeSet<&str> = SORTS.iter().flat_map(|s| s.roots.iter().copied()).chain(NEVER.iter().copied()).chain(GENERIC.iter().copied()).collect();
    let ids: Vec<String> = out.keys().cloned().collect();
    for chunk in ids.chunks(100) {
        let q = format!(
            "SELECT ?x ?r WHERE {{ VALUES ?x {{ {} }} VALUES ?r {{ {} }} ?x wdt:P31/wdt:P279* ?r }}",
            crate::wikidata::values(chunk),
            roots.iter().map(|r| format!("wd:{r}")).collect::<Vec<_>>().join(" ")
        );
        for row in query_both(sparql, &q) {
            if let (Some(x), Some(r)) = (row.get("x").and_then(crate::wikidata::qid), row.get("r").and_then(crate::wikidata::qid)) {
                if let Some(e) = out.get_mut(&x) {
                    e.reach.insert(r);
                }
            }
        }
    }
    out
}

/// The item's classes fit the sort: one of its own; for a building also a
/// plain building; and an item of no sort (only "geographic location") when
/// its name is the find's.
fn fits_class(s: &Sort, reach: &BTreeSet<String>, name: f64) -> bool {
    if reach.iter().any(|r| NEVER.contains(&r.as_str())) {
        return false;
    }
    if s.key == "other" || s.roots.iter().any(|r| reach.contains(*r)) {
        return true;
    }
    let other_sort = SORTS.iter().any(|o| o.key != "building" && o.roots.iter().any(|r| reach.contains(*r)))
        || (!s.built && reach.contains("Q41176"));
    if other_sort {
        return false;
    }
    name >= SURE_NAME
}

/// Name similarity for an item to be the thing without asking.
const SURE_NAME: f64 = 0.9;

/// Where a find stands, from what Wikidata and OSM have.
pub mod status {
    /// Its item is on an OSM object here.
    pub const MAPPED: &str = "mapped";
    /// Its item is on Wikidata; OSM objects named like it have no item yet.
    pub const UNLINKED: &str = "unlinked";
    /// Its item is on Wikidata; nothing on OSM has its name.
    pub const ON_WIKIDATA: &str = "on_wikidata";
    /// An item may be it: the mapper decides.
    pub const CHECK: &str = "check";
    /// No item: one may be made.
    pub const NEW: &str = "new";
}

/// Finds the items and OSM objects of these finds and where each stands:
/// an item is the thing when its name is the find's, its class the find's
/// sort, and it is here (in the area, linked from the sentence, or on an OSM
/// object here named like the find).
pub fn settle(sparql: &Sparql, finds: &mut [Find], known: &Known, named: &[Feature]) {
    // The area, from its named objects, with a margin.
    let bbox = named.iter().fold(None::<[f64; 4]>, |b, o| {
        let [x, y] = o.center;
        Some(match b {
            None => [x, y, x, y],
            Some([a, b2, c, d]) => [a.min(x), b2.min(y), c.max(x), d.max(y)],
        })
    });
    let near = |c: [f64; 2]| bbox.is_some_and(|[a, b, cc, d]| c[0] >= a - 0.03 && c[0] <= cc + 0.03 && c[1] >= b - 0.03 && c[1] <= d + 0.03);
    let mut places: BTreeSet<String> = known.items.iter().map(|(q, _)| q.clone()).collect();
    places.extend(known.area_q.clone());

    // Articles the sentences link for the things: their items.
    let titles: Vec<(String, String)> = finds.iter().filter_map(|f| Some((f.lang.clone(), f.link.clone()?))).collect::<BTreeSet<_>>().into_iter().collect();
    let mut linked: BTreeMap<(String, String), String> = BTreeMap::new();
    for lang in titles.iter().map(|(l, _)| l.clone()).collect::<BTreeSet<_>>() {
        let ts: Vec<String> = titles.iter().filter(|(l, _)| *l == lang).map(|(_, t)| t.clone()).collect();
        for (t, q) in facts::titles_to_items(sparql, &lang, &ts) {
            linked.insert((lang.clone(), t), q);
        }
    }

    // Candidates of each find, and the objects named like it.
    let mut cands: Vec<Vec<String>> = Vec::new();
    for f in finds.iter_mut() {
        f.objects = objects_named(f, named);
        let mut c = known_items(f, known);
        if let Some(q) = f.link.as_ref().and_then(|t| linked.get(&(f.lang.clone(), t.clone()))) {
            c.push(q.clone());
        }
        c.extend(f.objects.iter().filter_map(|o| o.tags.get("wikidata")).filter(|q| q.starts_with('Q') && !q.contains(';')).cloned());
        c.extend(search_named(sparql, f));
        let mut seen = BTreeSet::new();
        c.retain(|q| seen.insert(q.clone()) && Some(q) != known.area_q.as_ref());
        cands.push(c);
    }
    let all: Vec<String> = cands.iter().flatten().cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let ents = entities(sparql, &all, &known.lang);

    for (f, c) in finds.iter_mut().zip(cands) {
        let s = sort(&f.sort);
        let link_q = f.link.as_ref().and_then(|t| linked.get(&(f.lang.clone(), t.clone())));
        let mut kept: Vec<(f64, Cand)> = Vec::new();
        for q in c {
            let Some(e) = ents.get(&q) else { continue };
            // An OSM object of the sort, named like the find, carrying the item: it names the item too.
            let carrier = f
                .objects
                .iter()
                .filter(|o| o.tags.get("wikidata") == Some(&q))
                .map(|o| o.tags.get("name").map(|n| name_score(f, n)).unwrap_or(0.0))
                .fold(None, |a: Option<f64>, x| Some(a.unwrap_or(0.0).max(x)));
            let carried = carrier.is_some();
            let name = e.names.iter().map(|n| name_score(f, n)).fold(carrier.unwrap_or(0.0), f64::max);
            let is_linked = link_q == Some(&q);
            let here = places.contains(&q) || e.places.iter().any(|p| places.contains(p)) || e.coord.is_some_and(near);
            // And it says what it is better than its classes.
            let class = carried || fits_class(s, &e.reach, name);
            // Somewhere: here, or the sentence links it, or an object here carries it; an item with no place is no thing here.
            if name < SAME_NAME || !class || !(here || is_linked || carried) {
                continue;
            }
            let sure = name >= SURE_NAME && (here || is_linked || carried);
            let rank = name + if carried { 0.3 } else { 0.0 } + if is_linked { 0.2 } else { 0.0 } + if sure { 1.0 } else { 0.0 };
            kept.push((rank, Cand { qid: q.clone(), label: e.label.clone(), description: e.description.clone(), linked: is_linked }));
        }
        kept.sort_by(|a, b| b.0.total_cmp(&a.0));
        let sure: Vec<&(f64, Cand)> = kept.iter().filter(|(r, _)| *r >= 1.0 + SURE_NAME).collect();
        // One item clearly first: it is the thing.
        f.item = match sure.as_slice() {
            [one] => Some(one.1.clone()),
            [a, b, ..] if a.0 - b.0 >= 0.2 => Some(a.1.clone()),
            _ => None,
        };
        f.items = kept.into_iter().map(|(_, c)| c).filter(|c| Some(&c.qid) != f.item.as_ref().map(|i| &i.qid)).collect();
        // Every object here carrying the item, named like it or not.
        if let Some(item) = &f.item {
            let carrying: Vec<Feature> =
                named.iter().filter(|o| o.tags.get("wikidata") == Some(&item.qid) && !f.objects.iter().any(|x| x.osm == o.osm)).cloned().collect();
            f.objects.splice(0..0, carrying);
            f.objects.sort_by_key(|o| o.tags.get("wikidata") != Some(&item.qid));
        }
        f.category = if f.item.is_some() { None } else { known_category(f, known) };
        f.status = match &f.item {
            Some(i) if f.objects.iter().any(|o| o.tags.get("wikidata") == Some(&i.qid)) => status::MAPPED,
            Some(_) if f.objects.iter().any(|o| !o.tags.contains_key("wikidata")) => status::UNLINKED,
            Some(_) => status::ON_WIKIDATA,
            None if !f.items.is_empty() || f.category.is_some() => status::CHECK,
            None => status::NEW,
        }
        .to_string();
    }
    // Classes for a new item: the sort's own first, then those searched that are classes.
    let searched: Vec<String> = finds.iter().flat_map(|f| f.classes.iter().map(|c| c.qid.clone())).collect::<BTreeSet<_>>().into_iter().collect();
    let mut classes: BTreeSet<String> = BTreeSet::new();
    for chunk in searched.chunks(200) {
        let q = format!("SELECT DISTINCT ?x WHERE {{ VALUES ?x {{ {} }} ?x wdt:P279 ?y }}", crate::wikidata::values(chunk));
        classes.extend(query_both(sparql, &q).iter().filter_map(|r| r.get("x").and_then(crate::wikidata::qid)));
    }
    let own: Vec<String> = SORTS.iter().filter_map(|s| s.class.map(String::from)).collect();
    let own_labels = facts::labels(sparql, &own, &known.lang);
    for f in finds.iter_mut() {
        f.classes.retain(|c| classes.contains(&c.qid));
        if let Some(c) = sort(&f.sort).class {
            f.classes.retain(|x| x.qid != c);
            let (label, description) = own_labels.get(c).cloned().unwrap_or_default();
            f.classes.insert(0, Cand { qid: c.to_string(), label, description, linked: false });
        }
    }
}

/// One thing per item, and per name within a sort: the hu and en articles
/// name the Karancs, the castle and the museum each, and a town article may
/// name a thing twice under different names.
pub fn merge(finds: &mut Vec<Find>) {
    let mut out: Vec<Find> = Vec::new();
    for f in finds.drain(..) {
        let kind = kind_words(&f);
        let cores: BTreeSet<String> = f.all_names().flat_map(|n| [core(n, &kind), core(&unbracketed(n), &kind)]).filter(|c| c.chars().count() >= 4).collect();
        let same = out.iter_mut().find(|g| {
            let (fi, gi) = (f.item.as_ref().map(|i| &i.qid), g.item.as_ref().map(|i| &i.qid));
            let by_item = fi.is_some() && fi == gi;
            let gk = kind_words(g);
            // Two items are two things, whatever their names.
            let by_name = (fi.is_none() || gi.is_none()) && g.sort == f.sort && g.all_names().any(|n| cores.contains(&core(n, &gk)) || cores.contains(&core(&unbracketed(n), &gk)));
            by_item || by_name
        });
        match same {
            Some(g) => {
                // The one with the item stays, under its name.
                let mut f = f;
                if g.item.is_none() && f.item.is_some() {
                    std::mem::swap(g, &mut f);
                }
                for n in f.all_names() {
                    if !g.all_names().any(|m| normalize(m) == normalize(n)) {
                        g.names.push(n.to_string());
                    }
                }
                for x in f.facts {
                    if !g.facts.iter().any(|y| y.property == x.property && y.value == x.value) {
                        g.facts.push(x);
                    }
                }
                if g.address.is_none() {
                    g.address = f.address;
                }
            }
            None => out.push(f),
        }
    }
    *finds = out;
}

/// What reading the finds' articles again gives: the sort and the link of
/// finds read before these were kept, then where each stands now. No model is asked.
pub fn recheck(sparql: &Sparql, mut kept: Finds, known: &Known, named: &[Feature], note: &dyn Fn(String)) -> Finds {
    if kept.version >= VERSION || kept.finds.is_empty() {
        kept.version = VERSION;
        return kept;
    }
    let need: BTreeSet<usize> = kept.finds.iter().filter(|f| f.link.is_none()).map(|f| f.source).collect();
    for i in need {
        let Some(s) = kept.sources.get(i) else { continue };
        note(format!("Reading the links of {}…", s.title));
        let Ok(Some(src)) = facts::article(sparql, &s.lang, &s.title, MAX_AREA_ARTICLE) else { continue };
        for f in kept.finds.iter_mut().filter(|f| f.source == i && f.link.is_none()) {
            f.link = facts::link_for(&f.name, &f.quote, &src.links);
        }
    }
    let mut dropped = Vec::new();
    kept.finds.retain(|f| {
        let company = company_name(&f.name);
        if company {
            dropped.push(Dropped { property: "thing".into(), value: f.name.clone(), why: "a company, not a place".into() });
        }
        !company
    });
    kept.dropped.extend(dropped);
    for f in kept.finds.iter_mut() {
        if f.sort.is_empty() {
            f.sort = sort_of(&f.kind_en).to_string();
        }
    }
    kept.finds.retain(|f| f.sort != ORGANISATION);
    note(format!("Checking {} things against Wikidata and OSM…", kept.finds.len()));
    settle(sparql, &mut kept.finds, known, named);
    merge(&mut kept.finds);
    kept.version = VERSION;
    kept
}

/// One thing checked: its quote in the text and naming it, or why not.
fn shape(raw: &RawFind, src: &Source) -> Result<(), String> {
    if raw.name.trim().is_empty() || raw.kind_en.trim().is_empty() {
        return Err("no name or kind".into());
    }
    if raw.sort == ORGANISATION || company_name(&raw.name) {
        return Err("a company, not a place".into());
    }
    if !facts::quote_in(&raw.quote, &src.text) {
        return Err(format!("its quote “{}” is not in {}", crate::facts::short(&raw.quote, 120), src.title));
    }
    if !named_in(&raw.name, &raw.quote) {
        return Err("its quote does not name it".into());
    }
    Ok(())
}

/// Checks the model's things from one text (`sources[source]`) and adds the
/// new ones to `into`: a name found before keeps its first find, gaining the
/// new facts. Then finds their items and objects, and merges what is one thing.
#[allow(clippy::too_many_arguments)]
pub fn check(
    sparql: &Sparql,
    sources: &[Source],
    source: usize,
    raws: &[RawFind],
    known: &Known,
    named: &[Feature],
    into: &mut Vec<Find>,
    dropped: &mut Vec<Dropped>,
) {
    let src = &sources[source];
    let start = into.len();
    for raw in raws {
        if let Err(why) = shape(raw, src) {
            dropped.push(Dropped { property: "thing".into(), value: raw.name.clone(), why });
            continue;
        }
        let mut fraws = raw.facts.clone();
        fraws.iter_mut().for_each(|f| f.source = source);
        let (fs, fd) = facts::checked_facts(sparql, sources, &fraws, None);
        dropped.extend(fd.into_iter().map(|d| Dropped { value: format!("{}: {}", raw.name, d.value), ..d }));
        let key = normalize(&raw.name);
        if let Some(f) = into.iter_mut().find(|f| f.key == key) {
            for x in fs {
                if !f.facts.iter().any(|y| y.property == x.property && y.value == x.value) {
                    f.facts.push(x);
                }
            }
            continue;
        }
        let name_en = raw.name_en.as_deref().map(str::trim).filter(|e| !e.is_empty());
        let mut classes = facts::search(sparql, &raw.kind_en, "en");
        classes.extend(facts::search(sparql, &raw.kind, &src.lang).into_iter().take(3));
        let mut seen = BTreeSet::new();
        classes.retain(|c| seen.insert(c.qid.clone()));
        classes.truncate(6);
        let sort = if SORTS.iter().any(|s| s.key == raw.sort) { raw.sort.clone() } else { sort_of(&raw.kind_en).to_string() };
        into.push(Find {
            key,
            name: raw.name.trim().to_string(),
            name_en: name_en.map(String::from),
            names: vec![],
            kind: raw.kind.trim().to_string(),
            kind_en: raw.kind_en.trim().to_string(),
            sort,
            address: raw.address.clone().filter(|a| !a.trim().is_empty()),
            lang: src.lang.clone(),
            source,
            quote: raw.quote.trim().to_string(),
            link: facts::link_for(&raw.name, &raw.quote, &src.links),
            classes,
            facts: fs,
            item: None,
            items: vec![],
            category: None,
            objects: vec![],
            status: String::new(),
        });
    }
    settle(sparql, &mut into[start..], known, named);
    // Labels of the facts' items.
    let need: Vec<String> = into[start..]
        .iter()
        .flat_map(|f| f.facts.iter().flat_map(|x| x.candidates.iter()))
        .filter(|c| c.label.is_empty())
        .map(|c| c.qid.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let names = facts::labels(sparql, &need, &known.lang);
    for f in &mut into[start..] {
        for c in f.facts.iter_mut().flat_map(|x| x.candidates.iter_mut()) {
            if let Some((l, d)) = names.get(&c.qid).filter(|_| c.label.is_empty()) {
                c.label = l.clone();
                c.description = d.clone();
            }
        }
    }
    merge(into);
}

/// Reads the articles (one model call each) and checks what they name,
/// adding to what was found before.
#[allow(clippy::too_many_arguments)]
pub fn read(
    sparql: &Sparql,
    key: &str,
    model: &str,
    articles: &[ArticleRef],
    known: &Known,
    named: &[Feature],
    kept: Finds,
    note: &dyn Fn(String),
) -> Result<Finds> {
    let mut kept = recheck(sparql, kept, known, named, note);
    for (i, a) in articles.iter().enumerate() {
        if kept.read.contains(a) {
            continue;
        }
        note(format!("Reading {}: {} ({} of {})…", a.lang, a.title, i + 1, articles.len()));
        let Some(src) = facts::article(sparql, &a.lang, &a.title, MAX_AREA_ARTICLE)? else {
            continue;
        };
        let (raws, m) = ask(key, model, &known.area_name, &src)?;
        note(format!("Checking {} things from {}…", raws.len(), a.title));
        kept.sources.push(src);
        let n = kept.sources.len() - 1;
        check(sparql, &kept.sources, n, &raws, known, named, &mut kept.finds, &mut kept.dropped);
        kept.read.push(a.clone());
        kept.model = m;
    }
    kept.version = VERSION;
    Ok(kept)
}

/// A find the mapper made into an item: what goes into it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewFound {
    pub labels: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    pub class: String,
    pub area: Option<String>,
    pub address: Option<(String, String)>,
    pub source: Source,
    /// The facts ticked, with their items picked.
    pub facts: Vec<facts::Chosen>,
}

/// The new item for wbeditentity: its class and address referenced to the
/// text like its facts; located in the area and its country.
pub fn item_data(n: &NewFound, country: Option<&str>, sources: &[Source], today: (i64, u32, u32)) -> Result<Value> {
    if n.labels.values().all(|l| l.trim().is_empty()) {
        anyhow::bail!("The item needs a label.");
    }
    let item = |q: &str| -> Result<Value> {
        let id: u64 = q.strip_prefix('Q').and_then(|x| x.parse().ok()).with_context(|| format!("not an item: {q}"))?;
        Ok(json!({ "value": { "entity-type": "item", "numeric-id": id, "id": q }, "type": "wikibase-entityid" }))
    };
    let st = |p: &str, dv: Value| json!({ "mainsnak": { "snaktype": "value", "property": p, "datavalue": dv }, "type": "statement", "rank": "normal" });
    let reference = facts::reference(&n.source, today)?;
    let mut claims = vec![];
    let mut p31 = st("P31", item(&n.class)?);
    p31["references"] = json!([reference.clone()]);
    claims.push(p31);
    if let Some(a) = n.area.as_deref().filter(|a| a.starts_with('Q')) {
        claims.push(st("P131", item(a)?));
    }
    if let Some(c) = country.filter(|c| c.starts_with('Q')) {
        claims.push(st("P17", item(c)?));
    }
    if let Some((lang, text)) = n.address.as_ref().filter(|(l, t)| !l.is_empty() && !t.trim().is_empty()) {
        let mut a = st("P6375", json!({ "value": { "text": text.trim(), "language": lang }, "type": "monolingualtext" }));
        a["references"] = json!([reference]);
        claims.push(a);
    }
    claims.extend(facts::statements(&n.facts, sources, today)?);
    let terms = |m: &BTreeMap<String, String>| -> Value {
        m.iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(l, v)| (l.clone(), json!({ "language": l, "value": v.trim() })))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    Ok(json!({ "labels": terms(&n.labels), "descriptions": terms(&n.descriptions), "claims": claims }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BBox, Geometry, OsmRef, OsmType};

    fn feature(id: i64, tags: &[(&str, &str)]) -> Feature {
        Feature {
            osm: OsmRef { t: OsmType::Way, id },
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [19.8, 48.1],
            bbox: BBox { min_lon: 19.8, min_lat: 48.1, max_lon: 19.8, max_lat: 48.1 },
            geom: Geometry::Point([19.8, 48.1]),
            ends: None,
            street_ways: vec![],
            stream_ways: vec![],
            routes: vec![],
        }
    }

    const TEXT: &str = "A város főterén áll a Szent József-templom, amelyet 1890 és 1892 között építettek. \
        A templom mellett található a Petőfi-szobor.";

    fn src() -> Source {
        Source { site: "huwiki".into(), project: "Q53464".into(), lang: "hu".into(), title: "Salgótarján".into(), revid: 1, url: "u".into(), text: TEXT.into(), links: vec![] }
    }

    fn raw(name: &str, quote: &str) -> RawFind {
        RawFind {
            name: name.into(),
            name_en: None,
            kind: "templom".into(),
            kind_en: "church".into(),
            sort: "church".into(),
            address: None,
            quote: quote.into(),
            facts: vec![],
        }
    }

    #[test]
    fn a_thing_must_be_named_in_its_quote() {
        assert!(shape(&raw("Szent József-templom", "A város főterén áll a Szent József-templom"), &src()).is_ok());
        // Inflected: "templomot" still names "templom".
        assert!(named_in("Szent József-templom", "a Szent József-templomot 1892-ben szentelték fel"));
        // A real sentence about something else.
        assert!(shape(&raw("Kossuth-szobor", "A templom mellett található a Petőfi-szobor."), &src()).is_err());
        // A made-up sentence.
        assert!(shape(&raw("Petőfi-szobor", "A Petőfi-szobrot 1950-ben állították."), &src()).is_err());
    }

    fn find(name: &str, kind: &str, kind_en: &str) -> Find {
        Find {
            key: normalize(name),
            name: name.into(),
            name_en: None,
            names: vec![],
            kind: kind.into(),
            kind_en: kind_en.into(),
            sort: sort_of(kind_en).into(),
            address: None,
            lang: "hu".into(),
            source: 0,
            quote: String::new(),
            link: None,
            classes: vec![],
            facts: vec![],
            item: None,
            items: vec![],
            category: None,
            objects: vec![],
            status: String::new(),
        }
    }

    #[test]
    fn osm_objects_of_its_sort_named_like_it() {
        let named = vec![
            feature(1, &[("name", "Szent József-templom"), ("amenity", "place_of_worship"), ("addr:street", "Fő tér")]),
            feature(2, &[("name", "Szent József-plébánia")]),
            feature(3, &[("name", "Petőfi Sándor utca"), ("highway", "residential")]),
        ];
        let mut f = find("Szent József-templom", "templom", "church");
        f.address = Some("Fő tér 1.".into());
        let o = objects_named(&f, &named);
        assert_eq!(o.iter().map(|f| f.osm.id).collect::<Vec<_>>(), [1]);
        // Salgótarján: a road starting like the hotel is not the hotel.
        let named = vec![
            feature(4, &[("name", "Karancs út"), ("highway", "secondary")]),
            feature(5, &[("name", "Karancs Szálló"), ("tourism", "hotel"), ("building", "yes")]),
        ];
        assert_eq!(objects_named(&find("Karancs szálló", "szálló", "hotel"), &named).iter().map(|f| f.osm.id).collect::<Vec<_>>(), [5]);
        // The station is "Zagyvapálfalva" on OSM; the bus stop on its access road is not it.
        let named = vec![
            feature(6, &[("name", "Zagyvapálfalva, vasútállomás bejárati út"), ("highway", "bus_stop"), ("public_transport", "platform")]),
            feature(7, &[("name", "Zagyvapálfalva"), ("railway", "station"), ("wikidata", "Q22071289")]),
            feature(8, &[("name", "Zagyvapálfalva"), ("place", "suburb")]),
        ];
        let o = objects_named(&find("Zagyvapálfalva vasútállomás", "vasútállomás", "railway station"), &named);
        assert_eq!(o.iter().map(|f| f.osm.id).collect::<Vec<_>>(), [7]);
        // A spring is not a rock or an adit with a like name.
        let named = vec![feature(9, &[("name", "Magyar-bánya"), ("natural", "bare_rock")]), feature(10, &[("name", "István-táró"), ("man_made", "adit")])];
        assert!(objects_named(&find("Magyar-bányai-forrás", "forrás", "spring"), &named).is_empty());
        assert!(objects_named(&find("István-forrás", "forrás", "spring"), &named).is_empty());
    }

    #[test]
    fn the_kind_left_out_is_the_same_name() {
        let f = find("Jézus Szíve főplébánia-templom", "főplébánia-templom", "parish church");
        assert!(name_score(&f, "Jézus Szíve templom") >= SURE_NAME);
        assert!(name_score(&f, "Jézus") < SAME_NAME);
        let f = find("Medves-fennsík", "fennsík", "plateau");
        assert!(name_score(&f, "Medves laposa") < SAME_NAME);
        assert!(name_score(&f, "Medves-fennsík") >= SURE_NAME);
        let f = find("Salgótarjáni Kőszénbánya Rt.", "kőszénbánya", "coal mine");
        assert!(name_score(&f, "Salgótarján") < SAME_NAME);
        assert!(company_name(&f.name));
        let f = find("József lejtősakna", "akna / vájat", "mine shaft / gallery");
        assert!(name_score(&f, "József lejtős akna (múzeum)") >= SURE_NAME);
        assert!(!company_name("Szent József-templom"));
    }

    #[test]
    fn an_item_of_another_sort_is_not_it() {
        let reach = |qs: &[&str]| qs.iter().map(|q| q.to_string()).collect::<BTreeSet<_>>();
        // The village Zagyvapálfalva for its station; the roe deer for anything; Jesus for his church.
        assert!(!fits_class(sort("station"), &reach(&["Q486972", "Q2221906"]), 0.95));
        assert!(fits_class(sort("station"), &reach(&["Q55488", "Q2221906"]), 0.95));
        assert!(!fits_class(sort("mine"), &reach(&["Q16521"]), 1.0));
        assert!(!fits_class(sort("church"), &reach(&["Q5"]), 1.0));
        // A church recorded as a plain building, a basin known only as a place.
        assert!(fits_class(sort("church"), &reach(&["Q41176", "Q811979"]), 0.95));
        assert!(fits_class(sort("landform"), &reach(&["Q2221906"]), 0.95));
        assert!(!fits_class(sort("landform"), &reach(&["Q2221906"]), 0.85));
        // A spring is no building.
        assert!(!fits_class(sort("spring"), &reach(&["Q41176"]), 1.0));
    }

    #[test]
    fn sorts_from_the_kind() {
        assert_eq!(sort_of("parish church"), "church");
        assert_eq!(sort_of("railway station"), "station");
        assert_eq!(sort_of("cog railway"), "railway");
        assert_eq!(sort_of("mine shaft / gallery"), "mine");
        assert_eq!(sort_of("Mining Museum"), "museum");
        assert_eq!(sort_of("residential towers"), "building");
        assert_eq!(sort_of("hills"), "landform");
        assert_eq!(sort_of("stream"), "watercourse");
        assert_eq!(sort_of("trust"), ORGANISATION);
    }

    #[test]
    fn one_thing_per_item_and_name() {
        let mut a = find("Karancs", "hegy", "hill");
        let mut b = find("Karancs mountain", "mountain", "mountain");
        b.lang = "en".into();
        let c = find("Karancs-patak", "patak", "stream");
        let mut d = find("Salgó vára", "vár", "castle");
        let mut e = find("Salgó Castle", "castle", "castle");
        d.item = Some(Cand { qid: "Q617538".into(), label: String::new(), description: String::new(), linked: false });
        e.item = d.item.clone();
        a.items = vec![];
        // The English article's castle, its item not found: the Hungarian one's.
        let mut g = find("Salgó Castle", "castle", "castle");
        g.lang = "en".into();
        let mut h = find("Fülek Castle", "castle", "castle");
        h.item = Some(Cand { qid: "Q1".into(), label: String::new(), description: String::new(), linked: false });
        let mut all = vec![a, b, c, g, d, e, h];
        merge(&mut all);
        let names: Vec<&str> = all.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Karancs", "Karancs-patak", "Salgó vára", "Fülek Castle"]);
        assert_eq!(all[0].names, ["Karancs mountain"]);
        assert_eq!(all[2].item.as_ref().map(|i| i.qid.as_str()), Some("Q617538"));
        assert_eq!(all[2].names, ["Salgó Castle"]);
    }

    #[test]
    fn a_new_item_is_referenced_to_its_text() {
        let n = NewFound {
            labels: [("hu".to_string(), "Szent József-templom".to_string())].into(),
            descriptions: BTreeMap::new(),
            class: "Q16970".into(),
            area: Some("Q189769".into()),
            address: Some(("hu".into(), "Fő tér 1.".into())),
            source: src(),
            facts: vec![],
        };
        let d = item_data(&n, Some("Q28"), &[src()], (2026, 12, 11)).unwrap();
        let props: Vec<&str> = d["claims"].as_array().unwrap().iter().map(|c| c["mainsnak"]["property"].as_str().unwrap()).collect();
        assert_eq!(props, ["P31", "P131", "P17", "P6375"]);
        assert_eq!(d["claims"][0]["references"][0]["snaks"]["P143"][0]["datavalue"]["value"]["id"], "Q53464");
        assert!(d.get("sitelinks").is_none());
        let empty = NewFound { labels: BTreeMap::new(), ..n };
        assert!(item_data(&empty, None, &[src()], (2026, 12, 11)).is_err());
    }
}
