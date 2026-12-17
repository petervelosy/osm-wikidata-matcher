//! Secondary wikidata tags found from the OSM side: a person's name in a
//! street name, an architect=* or artist_name=* text, and so on, looked up
//! by exact label on Wikidata.

use crate::model::*;
use crate::names::words as name_words;
use crate::wikidata::{lang_list, pick_lang, qid, values, Sparql};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The object already carries the tag (Linked tab).
    Existing,
    /// Copied from other ways of the same street.
    Street,
    /// A name:etymology=* text tag.
    EtymologyTag,
    /// The full name of a person inside the object's name.
    Name,
    /// Only a surname before a street word ("Kossuth utca").
    Surname,
    /// architect=*, artist_name=*, subject=*, buried=*, operator=*, owner=*.
    TextTag,
    /// A Commons category placed by its photos (commons.rs).
    Commons,
    /// The item of a house or vehicle type (designs.rs): building:design=*, model=*.
    Design,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub qid: String,
    pub label: String,
    pub description: Option<String>,
    pub sitelinks: u32,
    pub born: Option<String>,
    pub died: Option<String>,
    pub human: bool,
    pub score: f64,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagSuggestion {
    /// "<primary>|<key>|<text>", also the decision key.
    pub id: String,
    pub key: String,
    pub primary: OsmRef,
    pub members: Vec<OsmRef>,
    /// The text the lookup started from ("Petőfi Sándor").
    pub text: String,
    pub source: Source,
    /// The tag the text came from ("name", "architect"...).
    pub from_tag: String,
    pub candidates: Vec<Entity>,
    /// One candidate clearly stands out.
    pub confident: bool,
    /// The objects already carry this tag on OSM; the candidate is its value.
    pub linked: bool,
}

/// Text tags and the secondary key they feed.
const TEXT_TAGS: &[(&str, &str)] = &[
    ("name:etymology", "name:etymology:wikidata"),
    ("architect", "architect:wikidata"),
    ("artist_name", "artist:wikidata"),
    ("artist", "artist:wikidata"),
    ("subject", "subject:wikidata"),
    ("buried", "buried:wikidata"),
    ("operator", "operator:wikidata"),
    ("owner", "owner:wikidata"),
];

/// Keys whose value must be a person.
fn wants_human(key: &str) -> bool {
    matches!(key, "architect:wikidata" | "artist:wikidata" | "buried:wikidata")
}

/// Street ways and street relations; bus stops are named after the street,
/// not after its namesake.
fn is_street(f: &Feature) -> bool {
    let t = |k: &str| f.tags.get(k).map(|s| s.as_str());
    (f.osm.t != OsmType::Node && t("highway").is_some_and(|h| !matches!(h, "bus_stop" | "platform" | "elevator")))
        || t("place") == Some("square")
        || matches!(t("type"), Some("street" | "associatedStreet"))
}

/// Objects whose name is borrowed from a street or a line, not given in honour.
fn borrowed_name(f: &Feature) -> bool {
    let t = |k: &str| f.tags.get(k).map(|s| s.as_str());
    matches!(t("type"), Some("route" | "route_master" | "public_transport"))
        || t("public_transport").is_some()
        || t("highway").is_some()
        || t("railway").is_some_and(|r| matches!(r, "stop" | "station" | "halt" | "tram_stop" | "platform"))
        || f.tags.contains_key("addr:street") && f.name() == f.tags.get("addr:street").map(|s| s.as_str())
        || f.name().is_some_and(names_a_street)
}

/// The name mentions a street, so a person in it is the street's namesake.
fn names_a_street(name: &str) -> bool {
    name.split(|c: char| c.is_whitespace() || c == '-').any(|w| {
        let w = w.to_lowercase();
        name_words().street_adjectives.contains(w.as_str())
            || name_words().road_words.contains(w.as_str())
            || name_words().glued_road_words.iter().any(|g| w.strip_suffix(g).is_some_and(|stem| stem.chars().count() >= 3))
    })
}

/// Splits "Beethoven-Haus" and "Rodin-Museum" into the name and the museum word.
fn museum_tokens(name: &str) -> Vec<&str> {
    name.split_whitespace()
        .flat_map(|w| match w.rsplit_once('-') {
            Some((a, b)) if !name_words().museum_words.contains(&w.to_lowercase()) && name_words().museum_words.contains(&b.to_lowercase()) => {
                vec![a, b]
            }
            _ => vec![w],
        })
        .collect()
}

/// The person a museum is about: its name is the person and museum words
/// only. "Varga Imre Gyűjtemény", "Maison natale de Victor Hugo", "Musée
/// Rodin". A topic word makes the museum only named after someone ("Kresz
/// Géza Mentőmúzeum" is about ambulances, "Völgyes Ferenc Helytörténeti
/// Gyűjtemény" about local history), and so does a particle before a single
/// word ("Museo del Prado").
fn museum_person(name: &str) -> Option<(String, Source)> {
    let mut words = museum_tokens(name);
    let museum = |w: &str| name_words().museum_words.contains(&w.to_lowercase());
    let lower = |w: &str| w.to_lowercase();
    let particle_word = |w: &str| name_words().museum_particles.contains(&lower(w));
    let filler = |w: &str| name_words().museum_fillers.contains(&lower(w)) || particle_word(w);
    let (mut found, mut particle) = (false, false);
    loop {
        let (first, last) = (words.first().copied(), words.last().copied());
        if let Some(w) = first.filter(|w| museum(w) || found && filler(w)) {
            found |= museum(w);
            particle |= particle_word(w);
            words.remove(0);
        } else if let Some(w) = last.filter(|w| museum(w) || found && filler(w)) {
            found |= museum(w);
            particle |= particle_word(w);
            words.pop();
        } else {
            break;
        }
    }
    // Titles: "Dr. Zsitvay Tibor".
    while words.len() > 1 && words[0].ends_with('.') {
        words.remove(0);
    }
    let caps = |w: &str| w.chars().next().is_some_and(|c| c.is_uppercase()) && w.chars().all(|c| c.is_alphabetic() || c == '-');
    let ok = found
        && (1..=5).contains(&words.len())
        && words.first().is_some_and(|w| caps(w))
        && words.last().is_some_and(|w| caps(w))
        && words.iter().all(|w| caps(w) || name_words().name_particles.contains(*w));
    if !ok {
        return None;
    }
    match words.as_slice() {
        [w] if !particle && w.chars().count() >= 3 => Some((w.to_string(), Source::Surname)),
        [_] => None,
        _ => Some((words.join(" "), Source::Name)),
    }
}

/// The key a person's name in this object's name implies.
fn name_key(f: &Feature) -> &'static str {
    let t = |k: &str| f.tags.get(k).map(|s| s.as_str());
    if matches!(t("historic"), Some("tomb" | "grave")) || t("cemetery") == Some("grave") {
        "buried:wikidata"
    } else if matches!(t("historic"), Some("memorial" | "monument")) || t("tourism") == Some("artwork") {
        "subject:wikidata"
    } else {
        "name:etymology:wikidata"
    }
}

/// What to look up for this object's name: (text, source).
pub fn name_lookups(name: &str, street: bool) -> Vec<(String, Source)> {
    let words: Vec<&str> = name.split_whitespace().collect();
    let mut out = Vec::new();
    if street {
        // "Szent István-tér": Hungarian joins some names to the street word.
        let mut words = words;
        if let Some(last) = words.last().copied() {
            if let Some((head, tail)) = last.rsplit_once('-') {
                if name_words().street_after.contains(&tail.to_lowercase()) && !head.is_empty() {
                    words.pop();
                    words.push(head);
                    words.push(tail);
                }
            }
        }
        // "Goethestraße", "Van Goghstraat": the glued street word is the last word.
        let street_word = |w: &str| name_words().street_after.contains(&w.to_lowercase());
        let mut words = words;
        if let Some(last) = words.last().copied().filter(|w| !street_word(w)) {
            let lower = last.to_lowercase();
            if let Some(g) = name_words().glued.iter().find(|g| lower.strip_suffix(g.as_str()).is_some_and(|s| !s.is_empty())) {
                let cut = last.len() - g.len();
                words.pop();
                words.push(&last[..cut]);
                words.push(&last[cut..]);
            }
        }
        let mut core: Vec<&str> = words.clone();
        while core.last().is_some_and(|w| street_word(w)) {
            core.pop();
        }
        if core.len() < words.len() && !core.is_empty() {
            let mut text = core.join(" ").trim_end_matches('-').to_string();
            let after = words[core.len()].to_lowercase();
            // German writes "Johann-Sebastian-Bach-Straße"; a Hungarian hyphen is
            // part of the surname ("Bajcsy-Zsilinszky utca").
            if name_words().glued.contains(&after) {
                text = text.replace('-', " ");
            }
            if name_words().genitive.contains(&after) && text.chars().count() > 4 {
                if let Some(t) = text.strip_suffix('s') {
                    text = t.to_string();
                }
            }
            push_name(&mut out, &text);
            return out;
        }
        // "Rue Victor Hugo", "Calle de Miguel de Cervantes". After a
        // preposition a single word is a place or a thing: "Rue de la Gare",
        // "Place de Metz", "Rue d'Amsterdam" (Luxembourg: 71 of 85 such rows).
        if words.len() > 1 && name_words().street_before.contains(&words[0].to_lowercase()) {
            let mut rest = &words[1..];
            let mut particle = false;
            while rest.len() > 1 && name_words().street_particles.contains(&rest[0].to_lowercase()) {
                rest = &rest[1..];
                particle = true;
            }
            let mut rest: Vec<&str> = rest.to_vec();
            if let Some(first) = rest.first_mut() {
                for p in ["d'", "d’", "l'", "l’", "dell'", "dell’"] {
                    if let Some(s) = first.strip_prefix(p) {
                        *first = s;
                        particle = true;
                    }
                }
            }
            if rest.len() > 1 || !particle {
                push_name(&mut out, &rest.join(" "));
            }
        }
        return out;
    }
    // "arkangyal-templom", "Szent Ányos-templom": a lowercase suffix is the next word.
    let split: Vec<&str> = words
        .iter()
        .flat_map(|w| match w.split_once('-') {
            Some((a, b)) if b.chars().next().is_some_and(|c| c.is_lowercase()) => vec![a, b],
            _ => vec![*w],
        })
        .collect();
    // Any other name: runs of 2-3 capitalised words may be a person.
    let caps = |w: &str| w.chars().next().is_some_and(|c| c.is_uppercase()) && w.chars().all(|c| c.is_alphabetic());
    for k in [2, 3] {
        for win in split.windows(k) {
            if win.iter().all(|w| caps(w)) {
                out.push((win.join(" "), Source::Name));
            }
        }
    }
    // A name followed by a lowercase title: "Szent András apostol templom"
    // holds "András apostol", Wikidata's label, as "Sankt Michael Erzengel"
    // would. Such runs only ever count for a person or a saint (score()).
    let lower = |w: &str| w.chars().next().is_some_and(|c| c.is_lowercase()) && w.chars().all(|c| c.is_alphabetic());
    for k in [2, 3, 4] {
        for win in split.windows(k) {
            let titled = caps(win[0]) && lower(win[k - 1]) && win.iter().all(|w| caps(w) || lower(w));
            let text = win.join(" ");
            if titled && !out.iter().any(|(t, _)| *t == text) {
                out.push((text, Source::Name));
            }
        }
    }
    out
}


fn push_name(out: &mut Vec<(String, Source)>, text: &str) {
    let n = text.split_whitespace().count();
    if n >= 2 {
        out.push((text.to_string(), Source::Name));
    } else if n == 1 && text.chars().next().is_some_and(|c| c.is_uppercase()) && text.chars().count() >= 3 {
        out.push((text.to_string(), Source::Surname));
    }
}

#[derive(Default, Clone)]
struct Info {
    label: String,
    description: Option<String>,
    sitelinks: u32,
    human: bool,
    /// Has a canonization status (P411): a saint, a blessed, an archangel.
    saint: bool,
    citizen: Vec<String>,
    architect: bool,
    artist: bool,
    born: Option<String>,
    died: Option<String>,
    /// Places of burial (P119).
    buried: Vec<String>,
}

/// Where a candidate for a grave is buried, against the grave's position.
#[derive(Clone, Copy, PartialEq)]
enum Burial {
    Unknown,
    Here,
    Elsewhere,
}

/// A place of burial this close to the grave is its cemetery: Kerepesi is
/// about 1.1 km across, and its item's point is near the middle.
const BURIAL_NEAR_M: f64 = 1500.0;

struct Want {
    key: &'static str,
    primary: OsmRef,
    members: Vec<OsmRef>,
    text: String,
    source: Source,
    from_tag: String,
    /// Already on OSM: shown under Linked, nothing to look up.
    existing: Option<String>,
    /// Other ways of the same street carry this value already.
    sibling: Option<String>,
}

/// The secondary keys this module proposes.
const KEYS: &[&str] = &[
    "name:etymology:wikidata",
    "architect:wikidata",
    "artist:wikidata",
    "subject:wikidata",
    "buried:wikidata",
    "operator:wikidata",
    "owner:wikidata",
];

pub fn find(
    features: &[Feature],
    area: &Area,
    sparql: &Sparql,
    langs: &[String],
    progress: ProgressFn,
) -> Result<Vec<TagSuggestion>> {
    report(progress, "Reading names and text tags", None);
    let wants = collect_wants(features);
    let lang = langs.first().cloned().unwrap_or_else(|| "en".into());

    // Exact labels -> entities. Surnames go through family-name items (P734).
    let full: BTreeSet<String> = wants.iter().filter(|w| w.source != Source::Surname).map(|w| w.text.clone()).collect();
    let surnames: BTreeSet<String> =
        wants.iter().filter(|w| w.source == Source::Surname).map(|w| w.text.clone()).collect();
    let lit = |s: &String| {
        let j = serde_json::to_string(s).unwrap_or_default();
        format!("{j}@{lang} {j}@mul")
    };
    let mut by_text: HashMap<String, Vec<String>> = HashMap::new();
    let mut info: HashMap<String, Info> = HashMap::new();
    let full: Vec<String> = full.into_iter().collect();
    for (i, chunk) in full.chunks(800).enumerate() {
        report(progress, "Looking up names on Wikidata", Some(i as f32 * 800.0 / full.len().max(1) as f32));
        let vals = chunk.iter().map(lit).collect::<Vec<_>>().join(" ");
        let rows = sparql.query_any(&format!(
            "SELECT ?l ?h ?n WHERE {{ VALUES ?l {{ {vals} }} ?h rdfs:label ?l ; wikibase:sitelinks ?n . \
             FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q4167410 }} FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q4167836 }} \
             FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q101352 }} FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q202444 }} }}"
        ))?;
        for r in rows {
            let (Some(l), Some(h)) = (r.get("l"), r.get("h").and_then(qid)) else { continue };
            let n = r.get("n").and_then(|v| v.value.parse().ok()).unwrap_or(0);
            let e = by_text.entry(l.value.clone()).or_default();
            if !e.contains(&h) {
                e.push(h.clone());
            }
            let inf = info.entry(h).or_default();
            inf.label = l.value.clone();
            inf.sitelinks = n;
        }
    }
    // Aliases too: "Szent András" is a disambiguation page and St Andrew's
    // alias, "Szent István" the alias of "I. István magyar király". Not for
    // operators and owners: aliases of "BCA" or "One" are concepts and songs,
    // where a person or a saint is checked for everything else (score()).
    let aliased: Vec<String> = wants
        .iter()
        .filter(|w| w.source != Source::Surname && !matches!(w.key, "operator:wikidata" | "owner:wikidata"))
        .map(|w| w.text.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    for chunk in aliased.chunks(400) {
        report(progress, "Looking up names among aliases on Wikidata", None);
        let vals = chunk.iter().map(lit).collect::<Vec<_>>().join(" ");
        let rows = sparql.query_any(&format!(
            "SELECT ?l ?h ?n WHERE {{ VALUES ?l {{ {vals} }} ?h skos:altLabel ?l ; wikibase:sitelinks ?n . \
             FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q4167410 }} FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q4167836 }} \
             FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q101352 }} FILTER NOT EXISTS {{ ?h wdt:P31 wd:Q202444 }} }}"
        ))?;
        for r in rows {
            let (Some(l), Some(h)) = (r.get("l"), r.get("h").and_then(qid)) else { continue };
            let n = r.get("n").and_then(|v| v.value.parse().ok()).unwrap_or(0);
            let e = by_text.entry(l.value.clone()).or_default();
            if !e.contains(&h) {
                e.push(h.clone());
            }
            let inf = info.entry(h).or_default();
            if inf.label.is_empty() {
                inf.label = l.value.clone();
            }
            inf.sitelinks = n;
        }
    }
    let surnames: Vec<String> = surnames.into_iter().collect();
    for chunk in surnames.chunks(300) {
        report(progress, "Looking up surnames on Wikidata", None);
        let vals = chunk.iter().map(lit).collect::<Vec<_>>().join(" ");
        let rows = sparql.query_any(&format!(
            "SELECT ?l ?h ?n WHERE {{ VALUES ?l {{ {vals} }} ?f rdfs:label ?l ; wdt:P31 wd:Q101352 . \
             ?h wdt:P734 ?f ; wdt:P31 wd:Q5 ; wikibase:sitelinks ?n }}"
        ))?;
        let mut per: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        for r in rows {
            let (Some(l), Some(h)) = (r.get("l"), r.get("h").and_then(qid)) else { continue };
            let n = r.get("n").and_then(|v| v.value.parse().ok()).unwrap_or(0);
            per.entry(l.value.clone()).or_default().push((h, n));
        }
        // Only the best known bearers of a surname are plausible namesakes.
        for (l, mut hs) in per {
            hs.sort_by(|a, b| b.1.cmp(&a.1));
            hs.dedup_by(|a, b| a.0 == b.0);
            for (h, n) in hs.into_iter().take(5) {
                let e = by_text.entry(format!("surname:{l}")).or_default();
                e.push(h.clone());
                let inf = info.entry(h).or_default();
                inf.sitelinks = n;
                inf.human = true;
            }
        }
    }

    report(progress, "Fetching details of people and organisations", None);
    // Values already on OSM need names too.
    for w in &wants {
        for v in w.existing.iter().chain(w.sibling.iter()) {
            for q in v.split(';').map(str::trim).filter(|q| q.starts_with('Q')) {
                info.entry(q.to_string()).or_insert_with(|| Info { label: q.to_string(), ..Default::default() });
            }
        }
    }
    let ids: Vec<String> = info.keys().cloned().collect();
    let country = area_country(sparql, area);
    let ll = lang_list(langs);
    let mut occupations: HashMap<String, Vec<String>> = HashMap::new();
    for chunk in ids.chunks(400) {
        let v = values(chunk);
        let rows = sparql.query_any(&format!(
            "SELECT ?h ?p ?x WHERE {{ VALUES ?h {{ {v} }} VALUES ?p {{ wdt:P31 wdt:P27 wdt:P569 wdt:P570 wdt:P106 wdt:P411 wdt:P119 }} ?h ?p ?x }}"
        ))?;
        for r in rows {
            let (Some(h), Some(p), Some(x)) = (r.get("h").and_then(qid), r.get("p"), r.get("x")) else { continue };
            let inf = info.get_mut(&h).unwrap();
            match p.value.rsplit('/').next().unwrap_or("") {
                "P31" if x.value.ends_with("/Q5") => inf.human = true,
                "P411" => inf.saint = true,
                "P27" => inf.citizen.extend(qid(x)),
                "P569" => inf.born = Some(x.value.chars().take(4).collect()),
                "P570" => inf.died = Some(x.value.chars().take(4).collect()),
                "P106" => occupations.entry(h).or_default().extend(qid(x)),
                "P119" => inf.buried.extend(qid(x)),
                _ => {}
            }
        }
        // Separate queries: a UNION of label and description is slow on QLever.
        let mut labels: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut descs: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for (pred, target) in [("rdfs:label", &mut labels), ("schema:description", &mut descs)] {
            let rows = sparql.query_any(&format!(
                "SELECT ?h ?l WHERE {{ VALUES ?h {{ {v} }} ?h {pred} ?l . FILTER(LANG(?l) IN ({ll},\"mul\")) }}"
            ))?;
            for r in rows {
                let (Some(h), Some(l)) = (r.get("h").and_then(qid), r.get("l")) else { continue };
                target.entry(h).or_default().push((l.lang.clone().unwrap_or_default(), l.value.clone()));
            }
        }
        for (h, ls) in labels {
            if let Some(l) = pick_lang(&ls, langs) {
                info.get_mut(&h).unwrap().label = l;
            }
        }
        for (h, ds) in descs {
            info.get_mut(&h).unwrap().description = pick_lang(&ds, langs);
        }
    }

    // Which occupations are kinds of architect or artist, asked once per occupation.
    let occ: Vec<String> =
        occupations.values().flatten().cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let mut is_architect: HashSet<String> = HashSet::new();
    let mut is_artist: HashSet<String> = HashSet::new();
    for chunk in occ.chunks(300) {
        let v = values(chunk);
        // "sculptor" no longer reaches "artist" (Q483501) on Wikidata; it goes
        // through "visual artist" to "creative and performing artist".
        for (roots, set) in [
            ("wd:Q42973", &mut is_architect),
            ("wd:Q483501 wd:Q3391743 wd:Q108289408 wd:Q1294787", &mut is_artist),
        ] {
            let rows = sparql.query_any(&format!(
                "SELECT DISTINCT ?o WHERE {{ VALUES ?o {{ {v} }} VALUES ?r {{ {roots} }} ?o wdt:P279* ?r }}"
            ))?;
            set.extend(rows.iter().filter_map(|r| r.get("o").and_then(qid)));
        }
    }
    for (h, os) in &occupations {
        let inf = info.get_mut(h).unwrap();
        inf.architect = os.iter().any(|o| is_architect.contains(o));
        inf.artist = os.iter().any(|o| is_artist.contains(o));
    }

    // Where the candidates for graves lie: a namesake buried in the same
    // cemetery is the one ("Rubik Ernő" is the father, the son is alive).
    let places: Vec<String> = info.values().flat_map(|i| i.buried.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    let mut place_at: HashMap<String, Vec<Coord>> = HashMap::new();
    for chunk in places.chunks(400) {
        report(progress, "Finding where people are buried", None);
        let v = values(chunk);
        for r in sparql.query_any(&format!("SELECT ?b ?c WHERE {{ VALUES ?b {{ {v} }} ?b wdt:P625 ?c }}"))? {
            let (Some(b), Some(c)) = (r.get("b").and_then(qid), r.get("c").and_then(|c| crate::wikidata::parse_point(&c.value))) else { continue };
            place_at.entry(b).or_default().push(c);
        }
    }
    let centers: HashMap<OsmRef, Coord> = features.iter().map(|f| (f.osm, f.center)).collect();
    let burial = |w: &Want, i: &Info| {
        let Some(at) = centers.get(&w.primary) else { return Burial::Unknown };
        let pts: Vec<&Coord> = i.buried.iter().filter_map(|b| place_at.get(b)).flatten().collect();
        if pts.is_empty() {
            Burial::Unknown
        } else if pts.iter().any(|c| crate::geom::haversine_m(**c, *at) <= BURIAL_NEAR_M) {
            Burial::Here
        } else {
            Burial::Elsewhere
        }
    };
    let year = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 31_556_952) as i32 + 1970;

    let mut out = Vec::new();
    for w in wants {
        if let Some(v) = w.existing.as_ref().or(w.sibling.as_ref()) {
            let linked = w.existing.is_some();
            let candidates: Vec<Entity> = v
                .split(';')
                .map(str::trim)
                .filter(|q| q.starts_with('Q'))
                .map(|q| {
                    let i = info.get(q).cloned().unwrap_or_default();
                    Entity {
                        qid: q.to_string(),
                        label: if i.label.is_empty() { q.to_string() } else { i.label },
                        description: i.description,
                        sitelinks: i.sitelinks,
                        born: i.born,
                        died: i.died,
                        human: i.human,
                        score: 1.0,
                        reasons: vec![if linked { "already on OSM" } else { "other parts of this street have it" }.into()],
                    }
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            out.push(TagSuggestion {
                id: format!("{}|{}|{}", w.primary, w.key, w.text),
                key: w.key.to_string(),
                primary: w.primary,
                members: w.members,
                text: w.text,
                source: w.source,
                from_tag: w.from_tag,
                candidates,
                confident: true,
                linked,
            });
            continue;
        }
        let lookup = if w.source == Source::Surname { format!("surname:{}", w.text) } else { w.text.clone() };
        let Some(hits) = by_text.get(&lookup) else { continue };
        let mut cands: Vec<Entity> = hits
            .iter()
            .filter_map(|h| info.get(h).map(|i| (h, i)))
            .filter_map(|(h, i)| score(&w, h, i, country.as_deref(), burial(&w, i), year))
            .collect();
        if cands.is_empty() {
            continue;
        }
        cands.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.sitelinks.cmp(&a.sitelinks)));
        cands.truncate(6);
        let lead = cands[0].score - cands.get(1).map(|c| c.score).unwrap_or(0.0);
        // A single exact hit is as good as a clear winner; surnames never are.
        let confident =
            w.source != Source::Surname && cands[0].score >= 0.55 && (cands.len() == 1 || lead >= 0.15);
        out.push(TagSuggestion {
            id: format!("{}|{}|{}", w.primary, w.key, w.text),
            key: w.key.to_string(),
            primary: w.primary,
            members: w.members,
            text: w.text,
            source: w.source,
            from_tag: w.from_tag,
            candidates: cands,
            confident,
            linked: false,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    // "Szent András" and "Szent András apostol" find the same man: one row,
    // the longer text.
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(out[i].text.chars().count()));
    let mut seen: HashSet<(OsmRef, String, String)> = HashSet::new();
    let mut keep = vec![true; out.len()];
    for i in order {
        let t = &out[i];
        if t.linked || matches!(t.source, Source::Existing | Source::Street) {
            continue;
        }
        keep[i] = seen.insert((t.primary, t.key.clone(), t.candidates[0].qid.clone()));
    }
    let mut k = keep.into_iter();
    out.retain(|_| k.next().unwrap());
    Ok(out)
}

fn score(w: &Want, h: &str, i: &Info, country: Option<&str>, burial: Burial, year: i32) -> Option<Entity> {
    let mut reasons = Vec::new();
    if wants_human(w.key) && !i.human {
        return None;
    }
    // A namesake, subject or burial is a person here unless the tag says
    // otherwise; saints count (archangel Michael is no human on Wikidata).
    if matches!(w.source, Source::Name | Source::Surname) && !i.human && !i.saint {
        return None;
    }
    if matches!(w.key, "operator:wikidata" | "owner:wikidata") && i.human {
        return None;
    }
    let mut s = match w.source {
        // Never scored: these rows carry a known value. Commons rows are
        // scored in commons.rs, never here.
        Source::Existing | Source::Street | Source::Commons | Source::Design => 1.0,
        Source::EtymologyTag | Source::TextTag => 0.55,
        Source::Name => 0.45,
        Source::Surname => 0.25,
    };
    reasons.push(match w.source {
        Source::Surname => format!("bears the surname {}", w.text),
        _ => format!("named “{}”", i.label),
    });
    // Found through an alias that shares no word with the label: a nickname
    // ("Da Vinci" for a Ukrainian soldier), never sure on its own. Saints'
    // aliases share the name ("Szent András" / "András apostol").
    // Operators and owners are not looked up among aliases.
    let aliased = matches!(w.source, Source::Name | Source::TextTag | Source::EtymologyTag)
        && !matches!(w.key, "operator:wikidata" | "owner:wikidata");
    if aliased && !i.label.is_empty() {
        let words = |t: &str| crate::text::normalize(t).split(' ').filter(|x| x.chars().count() >= 3).map(String::from).collect::<HashSet<_>>();
        let (a, b) = (words(&w.text), words(&i.label));
        if !a.is_empty() && !b.is_empty() && a.is_disjoint(&b) {
            s -= 0.25;
            reasons.push("only an alias of this name".into());
        }
    }
    if let Some(c) = country {
        if i.citizen.iter().any(|x| x == c) {
            s += 0.15;
            reasons.push("citizen of this country".into());
        }
    }
    match w.key {
        "architect:wikidata" if i.architect => {
            s += 0.2;
            reasons.push("architect".into());
        }
        "artist:wikidata" if i.artist => {
            s += 0.2;
            reasons.push("artist".into());
        }
        "architect:wikidata" | "artist:wikidata" => {
            s -= 0.3;
            reasons.push("occupation does not fit".into());
        }
        _ => {}
    }
    if w.key == "buried:wikidata" {
        // The living are not buried: no date of death and born within 110 years.
        if i.died.is_none() && i.born.as_deref().and_then(|b| b.parse::<i32>().ok()).is_some_and(|b| b > year - 110) {
            return None;
        }
        match burial {
            Burial::Here => {
                s += 0.35;
                reasons.push("buried in this cemetery".into());
            }
            Burial::Elsewhere => {
                s -= 0.3;
                reasons.push("buried elsewhere".into());
            }
            Burial::Unknown => {}
        }
    }
    if w.key == "name:etymology:wikidata" && i.human {
        // Streets and schools are named after people who have died.
        match (&i.died, i.born.as_deref().and_then(|b| b.parse::<i32>().ok())) {
            (Some(_), _) => s += 0.05,
            (None, Some(b)) if b > 1960 => {
                s -= 0.3;
                reasons.push("born after 1960".into());
            }
            _ => {}
        }
    }
    let fame = ((1.0 + i.sitelinks as f64).ln() / 60f64.ln()).min(1.0);
    s += 0.2 * fame;
    reasons.push(format!("{} Wikipedia articles", i.sitelinks));
    Some(Entity {
        qid: h.to_string(),
        label: i.label.clone(),
        description: i.description.clone(),
        sitelinks: i.sitelinks,
        born: i.born.clone(),
        died: i.died.clone(),
        human: i.human,
        score: s.min(1.0),
        reasons,
    })
}

fn area_country(sparql: &Sparql, area: &Area) -> Option<String> {
    let q = area.tags.get("wikidata")?;
    let rows = sparql.query_any(&format!("SELECT ?c WHERE {{ wd:{q} wdt:P17 ?c }}")).ok()?;
    rows.iter().find_map(|r| r.get("c").and_then(qid))
}

/// What each object could get: one entry per (object or street, key).
fn collect_wants(features: &[Feature]) -> Vec<Want> {
    let mut out = Vec::new();
    // All ways of a street share one suggestion.
    let mut streets: BTreeMap<String, Vec<&Feature>> = BTreeMap::new();
    // A street mapped as a street relation is one object: the relation. Its
    // ways are not tagged, only read for what they already say.
    let street_of = crate::model::street_relations(features);
    let mut relations: Vec<&Feature> = Vec::new();
    for f in features {
        if street_of.contains_key(&f.osm) {
            continue;
        }
        if f.is_street_relation() {
            relations.push(f);
            continue;
        }
        if is_street(f) {
            if let Some(n) = f.name() {
                streets.entry(n.to_string()).or_default().push(f);
            }
            continue;
        }
        for key in KEYS {
            if let Some(v) = f.tags.get(*key) {
                // Show the text the tag stands for: architect=*, or the name.
                let text = TEXT_TAGS
                    .iter()
                    .find(|(_, k)| k == key)
                    .and_then(|(t, _)| f.tags.get(*t))
                    .or_else(|| f.tags.get("name"))
                    .cloned()
                    .unwrap_or_default();
                out.push(Want {
                    key,
                    primary: f.osm,
                    members: vec![f.osm],
                    text,
                    source: Source::Existing,
                    from_tag: key.to_string(),
                    existing: Some(v.clone()),
                    sibling: None,
                });
            }
        }
        for (tag, key) in TEXT_TAGS {
            let Some(v) = f.tags.get(*tag) else { continue };
            if f.tags.contains_key(*key) {
                continue;
            }
            // artist=* is sometimes a Q-id or a URL; only names are looked up.
            for part in v.split(';').map(str::trim).filter(|p| !p.is_empty() && !p.starts_with('Q') && !p.contains("://")) {
                out.push(Want {
                    key,
                    primary: f.osm,
                    members: vec![f.osm],
                    text: part.to_string(),
                    source: if *tag == "name:etymology" { Source::EtymologyTag } else { Source::TextTag },
                    from_tag: tag.to_string(),
                    existing: None,
                    sibling: None,
                });
            }
        }
        if f.tags.contains_key("name:etymology") || borrowed_name(f) {
            continue;
        }
        if let Some(n) = f.name() {
            // A museum about a person: the person is its subject (OSM wiki,
            // Key:subject:wikidata); another name in it is only a namesake.
            let person = if f.tags.get("tourism").is_some_and(|t| t == "museum") { museum_person(n) } else { None };
            let mut lookups = name_lookups(n, false);
            if let Some(p) = person.as_ref().filter(|p| !lookups.iter().any(|(t, _)| *t == p.0)) {
                lookups.push(p.clone());
            }
            for (text, source) in lookups {
                let key = if person.as_ref().is_some_and(|p| p.0 == text) { "subject:wikidata" } else { name_key(f) };
                // A museum linked to its person under either key has it. A grave
                // with subject:wikidata commemorates someone a mapper did not
                // call buried there (a cenotaph): its name is not a burial.
                if f.tags.contains_key(key)
                    || person.is_some() && f.tags.contains_key("name:etymology:wikidata")
                    || key == "buried:wikidata" && f.tags.contains_key("subject:wikidata")
                {
                    continue;
                }
                out.push(Want {
                    key,
                    primary: f.osm,
                    members: vec![f.osm],
                    text,
                    source,
                    from_tag: "name".into(),
                    existing: None,
                    sibling: None,
                });
            }
        }
    }
    // A street is the connected run of same-named ways: two separate
    // "Kossuth utca" in merged villages may honour different people.
    // (name, objects to tag, ways of a street relation that are only read)
    let mut runs: Vec<(String, Vec<&Feature>, Vec<&Feature>)> = Vec::new();
    // Ways next to a same-named street relation but not in it belong to that
    // street all the same (the relation lacks them): they get nothing new.
    let near_relation = |name: &str, run: &[&Feature]| {
        relations.iter().filter(|r| r.name() == Some(name)).any(|r| {
            let b = r.bbox.buffered(30.0);
            run.iter().any(|f| {
                b.min_lon <= f.bbox.max_lon && f.bbox.min_lon <= b.max_lon && b.min_lat <= f.bbox.max_lat && f.bbox.min_lat <= b.max_lat
            })
        })
    };
    for (name, ways) in streets {
        for run in connected_runs(ways) {
            if near_relation(&name, &run) {
                for f in run.iter().filter(|f| f.tags.contains_key("name:etymology:wikidata")) {
                    out.push(Want {
                        key: "name:etymology:wikidata",
                        primary: f.osm,
                        members: vec![f.osm],
                        text: name.clone(),
                        source: Source::Existing,
                        from_tag: "name:etymology:wikidata".into(),
                        existing: Some(f.tags["name:etymology:wikidata"].clone()),
                        sibling: None,
                    });
                }
                continue;
            }
            runs.push((name.clone(), run, vec![]));
        }
    }
    let by_ref: HashMap<OsmRef, &Feature> = features.iter().map(|f| (f.osm, f)).collect();
    for r in relations {
        let Some(name) = r.name() else { continue };
        let ways = r.street_ways.iter().filter_map(|w| by_ref.get(&OsmRef::way(*w)).copied()).collect();
        runs.push((name.to_string(), vec![r], ways));
    }
    for (name, ways, read_only) in runs {
        let (done, todo): (Vec<&Feature>, Vec<&Feature>) =
            ways.iter().copied().partition(|f| f.tags.contains_key("name:etymology:wikidata"));
        let have = done.first().map(|f| f.tags["name:etymology:wikidata"].clone());
        // The relation lacks it but some of its ways have it: the street has it.
        let from_ways = || read_only.iter().find_map(|f| f.tags.get("name:etymology:wikidata").cloned());
        if let Some(v) = &have {
            out.push(Want {
                key: "name:etymology:wikidata",
                primary: done.iter().map(|f| f.osm).min().unwrap(),
                members: done.iter().map(|f| f.osm).collect(),
                text: name.clone(),
                source: Source::Existing,
                from_tag: "name:etymology:wikidata".into(),
                existing: Some(v.clone()),
                sibling: None,
            });
        }
        if todo.is_empty() {
            continue;
        }
        // The lowest id names the street: the extract is read in parallel, and
        // a decision is keyed by it.
        let mut members: Vec<OsmRef> = todo.iter().map(|f| f.osm).collect();
        members.sort();
        let primary = members[0];
        // Part of the street is tagged: the rest is the same street.
        if let Some(v) = have.or_else(from_ways) {
            out.push(Want {
                key: "name:etymology:wikidata",
                primary,
                members,
                text: name.clone(),
                source: Source::Street,
                from_tag: "name:etymology:wikidata".into(),
                existing: None,
                sibling: Some(v),
            });
            continue;
        }
        // An explicit name:etymology on any piece beats parsing the name.
        let etym = todo.iter().chain(&read_only).find_map(|f| f.tags.get("name:etymology"));
        let lookups = match etym {
            Some(e) => vec![(e.clone(), Source::EtymologyTag)],
            None => name_lookups(&name, true),
        };
        for (text, source) in lookups {
            out.push(Want {
                key: "name:etymology:wikidata",
                primary,
                members: members.clone(),
                text,
                source,
                from_tag: if source == Source::EtymologyTag { "name:etymology".into() } else { "name".into() },
                existing: None,
                sibling: None,
            });
        }
    }
    // One row per object (a street counts as one object): each is checked on its own.
    let mut seen: HashSet<(OsmRef, &'static str, String)> = HashSet::new();
    out.retain(|w| seen.insert((w.primary, w.key, w.text.clone())));
    out
}

/// Splits same-named ways into groups lying within ~60 m of each other.
/// Shared end nodes are not enough: dual carriageways and unnamed roundabout
/// pieces break the chain of one street.
fn connected_runs(ways: Vec<&Feature>) -> Vec<Vec<&Feature>> {
    let n = ways.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let boxes: Vec<BBox> = ways.iter().map(|f| f.bbox.buffered(30.0)).collect();
    let overlap = |a: &BBox, b: &BBox| {
        a.min_lon <= b.max_lon && b.min_lon <= a.max_lon && a.min_lat <= b.max_lat && b.min_lat <= a.max_lat
    };
    for i in 0..n {
        for j in i + 1..n {
            if overlap(&boxes[i], &boxes[j]) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                parent[ri] = rj;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<&Feature>> = BTreeMap::new();
    for (i, f) in ways.into_iter().enumerate() {
        groups.entry(root(&mut parent, i)).or_default().push(f);
    }
    groups.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graves_go_to_whoever_lies_in_this_cemetery() {
        // Kerepesi: "Rubik Ernő" is the aircraft designer (1910–1997), not
        // his son the inventor, who is alive and better known.
        let w = Want {
            key: "buried:wikidata",
            primary: OsmRef::node(6420604405),
            members: vec![],
            text: "Rubik Ernő".into(),
            source: Source::Name,
            from_tag: "name".into(),
            existing: None,
            sibling: None,
        };
        let person = |born: &str, died: Option<&str>, sitelinks| Info {
            label: "Rubik Ernő".into(),
            human: true,
            sitelinks,
            born: Some(born.into()),
            died: died.map(String::from),
            ..Default::default()
        };
        let son = person("1944", None, 59);
        let father = person("1910", Some("1997"), 9);
        assert!(score(&w, "Q186089", &son, None, Burial::Unknown, 2026).is_none());
        let here = score(&w, "Q1251492", &father, None, Burial::Here, 2026).unwrap();
        let away = score(&w, "Q1251492", &father, None, Burial::Elsewhere, 2026).unwrap();
        let unknown = score(&w, "Q1251492", &father, None, Burial::Unknown, 2026).unwrap();
        assert!(here.score >= unknown.score + 0.3 && away.score <= unknown.score - 0.3);
        // A person born long ago without a date of death is a gap in the data.
        assert!(score(&w, "Q1", &person("1850", None, 1), None, Burial::Unknown, 2026).is_some());
    }

    #[test]
    fn street_names() {
        assert_eq!(name_lookups("Petőfi Sándor utca", true), vec![("Petőfi Sándor".into(), Source::Name)]);
        assert_eq!(name_lookups("Kossuth utca", true), vec![("Kossuth".into(), Source::Surname)]);
        assert_eq!(name_lookups("Szent István-tér", true), vec![("Szent István".into(), Source::Name)]);
        assert_eq!(name_lookups("Széchenyi István tér", true), vec![("Széchenyi István".into(), Source::Name)]);
        assert_eq!(name_lookups("Goethestraße", true), vec![("Goethe".into(), Source::Surname)]);
        assert_eq!(
            name_lookups("Johann-Sebastian-Bach-Straße", true),
            vec![("Johann Sebastian Bach".into(), Source::Name)]
        );
        assert_eq!(name_lookups("Fő utca", true), vec![]);
        assert_eq!(name_lookups("Bajcsy-Zsilinszky utca", true), vec![("Bajcsy-Zsilinszky".into(), Source::Surname)]);
        let name = |n: &str| name_lookups(n, true).first().map(|l| l.0.clone()).unwrap_or_default();
        assert_eq!(name("Rue Victor Hugo"), "Victor Hugo");
        assert_eq!(name("Calle de Miguel de Cervantes"), "Miguel de Cervantes");
        assert_eq!(name("Place Charles de Gaulle"), "Charles de Gaulle");
        assert_eq!(name("Via Giuseppe Garibaldi"), "Giuseppe Garibaldi");
        assert_eq!(name("Rua Augusta"), "Augusta");
        assert_eq!(name("Bulevardul Nicolae Bălcescu"), "Nicolae Bălcescu");
        assert_eq!(name("Aleja Jana Pawła II"), "Jana Pawła II");
        assert_eq!(name("Van Goghstraat"), "Van Gogh");
        assert_eq!(name("Strindbergsgatan"), "Strindberg");
        assert_eq!(name("Karl Johans gate"), "Karl Johan");
        assert_eq!(name("Atatürk Caddesi"), "Atatürk");
        assert_eq!(name("Mannerheimintie"), "");
        assert_eq!(name("Rue Nennig"), "Nennig");
        assert_eq!(name("Rue de la Paix"), "");
        assert_eq!(name("Rue d'Amsterdam"), "");
        assert_eq!(name("Fifth Avenue"), "Fifth");
    }

    /// The examples the Rules table shows for each language.
    #[test]
    fn language_examples() {
        let mut wrong = Vec::new();
        for l in crate::names::languages() {
            for e in &l.examples {
                let want = e.person.clone().unwrap_or_default();
                let source = if e.surname { Source::Surname } else { Source::Name };
                let ok = match e.kind.as_str() {
                    "street" => match name_lookups(&e.name, true).first() {
                        Some((t, s)) => *t == want && *s == source,
                        None => want.is_empty(),
                    },
                    "museum" => match museum_person(&e.name) {
                        Some((t, s)) => t == want && s == source,
                        None => want.is_empty(),
                    },
                    "other" => {
                        let found = name_lookups(&e.name, false);
                        if want.is_empty() {
                            found.is_empty()
                        } else {
                            found.iter().any(|(t, _)| *t == want)
                        }
                    }
                    "borrowed" => names_a_street(&e.name),
                    "former" => crate::names::without_former(&e.name) == Some(crate::text::normalize(&want)),
                    k => panic!("unknown kind {k}"),
                };
                if !ok {
                    let got = match e.kind.as_str() {
                        "street" => format!("{:?}", name_lookups(&e.name, true)),
                        "museum" => format!("{:?}", museum_person(&e.name)),
                        "other" => format!("{:?}", name_lookups(&e.name, false)),
                        "former" => format!("{:?}", crate::names::without_former(&e.name)),
                        _ => "not a street".into(),
                    };
                    wrong.push(format!("{} {:?}: want {want:?} {source:?}, got {got}", l.code, e.name));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn museums_about_a_person() {
        let p = |n: &str| museum_person(n).map(|p| p.0);
        assert_eq!(p("Varga Imre Gyűjtemény").as_deref(), Some("Varga Imre"));
        assert_eq!(p("Fekete István Emlékmúzeum").as_deref(), Some("Fekete István"));
        assert_eq!(p("Petőfi Sándor Emlékház és Múzeum").as_deref(), Some("Petőfi Sándor"));
        assert_eq!(p("Dr. Zsitvay Tibor Emlékház").as_deref(), Some("Zsitvay Tibor"));
        assert_eq!(p("Maison natale de Victor Hugo").as_deref(), Some("Victor Hugo"));
        assert_eq!(p("Casa Museo Joaquín Sorolla").as_deref(), Some("Joaquín Sorolla"));
        assert_eq!(p("Van Gogh Museum").as_deref(), Some("Van Gogh"));
        assert_eq!(p("Beethoven-Haus").as_deref(), Some("Beethoven"));
        assert_eq!(museum_person("Musée Rodin"), Some(("Rodin".into(), Source::Surname)));
        assert_eq!(p("The Freud Museum").as_deref(), Some("Freud"));
        assert_eq!(p("Musée national Picasso").as_deref(), Some("Picasso"));
        assert_eq!(p("Atatürk Evi").as_deref(), Some("Atatürk"));
        // Named after someone, about something else.
        assert_eq!(p("Kresz Géza Mentőmúzeum"), None);
        assert_eq!(p("Museo del Prado"), None);
        assert_eq!(p("Musée du Louvre"), None);
        assert_eq!(p("Musée d'Orsay"), None);
    }

    #[test]
    fn museum_person_is_its_subject() {
        let m = |name: &str, extra: &[(&str, &str)]| {
            let mut tags = vec![("tourism", "museum"), ("name", name)];
            tags.extend_from_slice(extra);
            let wants = collect_wants(&[feature(OsmRef::relation(2586811), &tags, vec![])]);
            wants.iter().map(|w| (w.key, w.text.clone())).collect::<Vec<_>>()
        };
        let w = m("Varga Imre Gyűjtemény", &[]);
        assert!(w.contains(&("subject:wikidata", "Varga Imre".into())), "{w:?}");
        assert!(!w.iter().any(|(k, t)| *k == "name:etymology:wikidata" && t == "Varga Imre"), "{w:?}");
        let w = m("Völgyes Ferenc Helytörténeti Gyűjtemény", &[]);
        assert!(w.contains(&("name:etymology:wikidata", "Völgyes Ferenc".into())), "{w:?}");
        assert!(!w.contains(&("subject:wikidata", "Völgyes Ferenc".into())), "{w:?}");
        // Linked under the other key already.
        let w = m("Madách Imre Emlékmúzeum", &[("name:etymology:wikidata", "Q366331")]);
        assert!(!w.iter().any(|(k, t)| t == "Madách Imre" && *k != "name:etymology:wikidata"), "{w:?}");
    }

    fn feature(osm: OsmRef, tags: &[(&str, &str)], street_ways: Vec<i64>) -> Feature {
        Feature {
            osm,
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [16.59, 47.68],
            bbox: BBox { min_lon: 16.59, min_lat: 47.68, max_lon: 16.6, max_lat: 47.69 },
            geom: Geometry::Line(vec![[16.59, 47.68], [16.6, 47.69]]),
            ends: None,
            street_ways,
            stream_ways: Vec::new(),
            routes: Vec::new(),
        }
    }

    #[test]
    fn street_relation_is_tagged_not_its_ways() {
        let street = [("highway", "residential"), ("name", "Petőfi Sándor utca")];
        let mut tagged = street.to_vec();
        tagged.push(("name:etymology:wikidata", "Q81219"));
        let fs = vec![
            feature(OsmRef::relation(9), &[("type", "street"), ("name", "Petőfi Sándor utca")], vec![1, 2]),
            feature(OsmRef::way(1), &tagged, vec![]),
            feature(OsmRef::way(2), &street, vec![]),
            // Not a member, but the same street next to the relation.
            feature(OsmRef::way(3), &street, vec![]),
        ];
        let wants = collect_wants(&fs);
        assert_eq!(wants.len(), 1, "{:?}", wants.iter().map(|w| (w.primary, w.source)).collect::<Vec<_>>());
        assert_eq!(wants[0].primary, OsmRef::relation(9));
        assert_eq!(wants[0].members, vec![OsmRef::relation(9)]);
        assert_eq!(wants[0].sibling.as_deref(), Some("Q81219"));
    }

    #[test]
    fn names_inside_other_names() {
        let l = name_lookups("Petőfi Sándor Általános Iskola", false);
        assert!(l.contains(&("Petőfi Sándor".into(), Source::Name)));
        assert!(names_a_street("Kodály Zoltán Utcai Óvoda"));
        let l = name_lookups("Szent András apostol templom", false);
        assert!(l.contains(&("András apostol".into(), Source::Name)), "{l:?}");
        assert!(l.contains(&("Szent András apostol".into(), Source::Name)));
        assert!(name_lookups("Szent Mihály arkangyal-templom", false).contains(&("Mihály arkangyal".into(), Source::Name)));
        assert!(name_lookups("Sankt Michael Erzengel Kirche", false).contains(&("Michael Erzengel".into(), Source::Name)));
        // Two patrons: each is looked up (Balatonfüred r20589014).
        let l = name_lookups("Szűz Mária és Szent Ányos-templom", false);
        assert!(l.contains(&("Szűz Mária".into(), Source::Name)) && l.contains(&("Szent Ányos".into(), Source::Name)), "{l:?}");
        assert!(names_a_street("Széchenyi téri kút"));
        assert!(!names_a_street("Kodály Zoltán Gimnázium"));
    }
}
