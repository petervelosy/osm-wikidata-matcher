//! Vehicles on display link their model with `model:wikidata` (OSM wiki,
//! Key:model:wikidata, approved): an aircraft, locomotive or tank at a museum
//! or on a plinth. The model is found from `model=*` or the name ("MiG-21",
//! "MÁV 375 gőzmozdony") by exact label or alias, among Wikidata items that
//! are models, and ranked by whether the model is of the vehicle's kind:
//! "T-34" is a tank and a Beechcraft trainer.

use crate::model::*;
use crate::secondary::{Entity, Source, TagSuggestion};
use crate::wikidata::{lang_list, pick_lang, qid, values, Sparql};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const KEY: &str = "model:wikidata";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Vehicle {
    Aircraft,
    Rail,
    Military,
    Road,
    Ship,
}

/// The kind of vehicle an object on display is, from `historic=*` or
/// `memorial=*`.
pub(crate) fn vehicle(f: &Feature) -> Option<Vehicle> {
    ["historic", "memorial"].iter().filter_map(|k| f.tags.get(*k)).find_map(|v| match v.as_str() {
        "aircraft" => Some(Vehicle::Aircraft),
        "locomotive" | "railway_car" | "wagon" | "tram" => Some(Vehicle::Rail),
        "tank" | "cannon" => Some(Vehicle::Military),
        "vehicle" => Some(Vehicle::Road),
        "ship" | "boat" => Some(Vehicle::Ship),
        _ => None,
    })
}

/// Classes of models of any kind. Wikidata files them under several roots:
/// locomotive classes under "vehicle model" and "product model", aircraft and
/// tank models only under "product family"; tram, truck, artillery and radar
/// models under none of these.
const MODEL_ROOTS: &[&str] = &[
    "Q29048322",  // vehicle model
    "Q10929058",  // product model
    "Q140321286", // product family
    "Q76154857",  // tram model
    "Q21546143",  // truck model
    "Q124056273", // artillery model
    "Q126177905", // radar model
    "Q559026",    // ship class
    "Q15056995",  // aircraft model
    "Q45296117",  // aircraft type
    "Q100710213", // combat vehicle model
    "Q137188246", // military vehicle model
];

/// Classes of models fitting each kind of vehicle.
fn fitting_roots(v: Vehicle) -> &'static [&'static str] {
    match v {
        // aircraft family; aircraft model and type hold the variants (Mi-24D, Il-18V)
        Vehicle::Aircraft => &["Q15056993", "Q15056995", "Q45296117"],
        // rolling stock class (takes in locomotive classes), tram model
        Vehicle::Rail => &["Q811704", "Q76154857"],
        // military vehicle family, weapon family, artillery and radar models
        Vehicle::Military => &["Q137188255", "Q15142889", "Q124056273", "Q126177905", "Q100710213", "Q137188246"],
        // automobile model, truck model, military vehicle family
        Vehicle::Road => &["Q3231690", "Q21546143", "Q137188255", "Q100710213", "Q137188246"],
        Vehicle::Ship => &["Q559026"],
    }
}

/// Texts to look up for a vehicle's model: the designation and the words
/// after it, without the type words, nicknames and registrations that names
/// add ("MiG-21 \"Fishbed\"", "MÁV 375 gőzmozdony", "An-2, HA-MHI",
/// "T-34-es tank"). Each in the spellings Wikidata uses: en dashes ("MiG–21")
/// and capitalised prefixes ("AN-24" is "An-24"). A name without a number and
/// a letter is a vehicle's own name ("Phoenix", "1"), not its model;
/// `model=*` is taken whole.
/// Rolling stock classes are labelled with a class word: "MÁV 424 sorozat",
/// "MÁV 424 class", "Baureihe 52", "řada 498" (class words in names.json).
pub fn model_lookups(text: &str, from_model_tag: bool, rail: bool) -> Vec<String> {
    let first = text.split([',', ';']).next().unwrap_or("").replace('_', " ");
    let mut clean = String::new();
    let mut depth = 0;
    let mut quoted = false;
    for c in first.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '"' | '“' | '”' | '„' => quoted = !quoted,
            _ if depth == 0 && !quoted => clean.push(c),
            _ => {}
        }
    }
    let mut words: Vec<String> = clean.split_whitespace().map(String::from).collect();
    while words.last().is_some_and(|w| w.chars().next().is_some_and(|c| c.is_lowercase())) {
        words.pop();
    }
    // "T-34-es", "T34-Panzer": a Hungarian suffix or a German noun after the number.
    for w in &mut words {
        if let Some((head, tail)) = w.rsplit_once('-') {
            let mut cs = tail.chars();
            let suffix = (1..=3).contains(&tail.chars().count()) && tail.chars().all(|c| c.is_lowercase());
            let noun = cs.next().is_some_and(|c| c.is_uppercase()) && tail.chars().count() >= 4 && cs.all(|c| c.is_lowercase());
            if head.chars().last().is_some_and(|c| c.is_ascii_digit()) && (suffix || noun) {
                *w = head.to_string();
            }
        }
    }
    let digit = |w: &str| w.chars().any(|c| c.is_ascii_digit());
    let mut texts: Vec<String> = Vec::new();
    for n in 1..=words.len() {
        let part = &words[..n];
        if part.iter().any(|w| digit(w)) && part.iter().any(|w| w.chars().any(char::is_alphabetic)) {
            texts.push(words[..n].join(" "));
        }
    }
    if from_model_tag && !words.is_empty() {
        texts.push(words.join(" "));
    }
    let mut out: BTreeSet<String> = BTreeSet::new();
    if rail {
        let with_class: Vec<String> = texts
            .iter()
            .flat_map(|t| {
                crate::names::words().class_after.iter().map(move |c| format!("{t} {c}")).chain(crate::names::words().class_before.iter().map(move |c| format!("{c} {t}")))
            })
            .collect();
        texts.extend(with_class);
    }
    for t in texts {
        let caps = t.split(' ').map(title_prefix).collect::<Vec<_>>().join(" ");
        let dashed = t.split(' ').map(dash_number).collect::<Vec<_>>().join(" ");
        for v in [t.clone(), caps, dashed] {
            out.insert(v.replace('–', "-"));
            out.insert(v.replace('-', "–"));
        }
    }
    out.into_iter().collect()
}

/// "T34" -> "T-34": Wikidata writes a dash between letters and number.
fn dash_number(w: &str) -> String {
    match w.find(|c: char| c.is_ascii_digit()) {
        Some(i) if i > 0 && w[..i].chars().all(char::is_alphabetic) => format!("{}-{}", &w[..i], &w[i..]),
        _ => w.to_string(),
    }
}

/// "AN-24" -> "An-24", "MI-24D" -> "Mi-24D": the letters before the first
/// dash or digit, when all capitals.
fn title_prefix(w: &str) -> String {
    let cut = w.find(|c: char| c == '-' || c == '–' || c.is_ascii_digit()).unwrap_or(w.len());
    let (head, tail) = w.split_at(cut);
    if head.chars().count() >= 2 && head.chars().all(|c| c.is_uppercase()) {
        let mut cs = head.chars();
        let first = cs.next().unwrap();
        format!("{first}{}{tail}", cs.as_str().to_lowercase())
    } else {
        w.to_string()
    }
}

struct Want {
    osm: OsmRef,
    kind: Vehicle,
    text: String,
    source: Source,
    from_tag: &'static str,
    lookups: Vec<String>,
    /// The object's own wikidata=*, which may be the model's item.
    own: Option<String>,
}

pub fn find(features: &[Feature], sparql: &Sparql, langs: &[String]) -> Result<Vec<TagSuggestion>> {
    let mut out = Vec::new();
    let mut wants = Vec::new();
    for f in features {
        let Some(kind) = vehicle(f) else { continue };
        if let Some(v) = f.tags.get(KEY) {
            out.push((f.osm, v.clone()));
            continue;
        }
        let (text, source, from_tag) = match (f.tags.get("model"), f.name()) {
            (Some(m), _) => (m.clone(), Source::TextTag, "model"),
            (None, Some(n)) => (n.to_string(), Source::Name, "name"),
            (None, None) => (String::new(), Source::TextTag, "wikidata"),
        };
        let lookups = if text.is_empty() { vec![] } else { model_lookups(&text, source == Source::TextTag, kind == Vehicle::Rail) };
        let own = f.tags.get("wikidata").filter(|q| q.starts_with('Q')).cloned();
        if lookups.is_empty() && own.is_none() {
            continue;
        }
        wants.push(Want { osm: f.osm, kind, text, source, from_tag, lookups, own });
    }
    if wants.is_empty() && out.is_empty() {
        return Ok(vec![]);
    }

    // Exact labels and aliases -> model items. Separate queries: a UNION is slow on QLever.
    let texts: Vec<String> = wants.iter().flat_map(|w| w.lookups.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    let roots = MODEL_ROOTS.iter().map(|q| format!("wd:{q}")).collect::<Vec<_>>().join(" ");
    let mut hits: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for chunk in texts.chunks(400) {
        let vals = chunk
            .iter()
            .flat_map(|t| {
                let j = serde_json::to_string(t).unwrap_or_default();
                langs.iter().map(String::as_str).chain(["mul"]).map(move |l| format!("{j}@{l}")).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join(" ");
        for (pred, alias) in [("rdfs:label", false), ("skos:altLabel", true)] {
            let rows = sparql.query_any(&format!(
                "SELECT DISTINCT ?l ?h WHERE {{ VALUES ?l {{ {vals} }} ?h {pred} ?l . VALUES ?r {{ {roots} }} ?h wdt:P31/wdt:P279* ?r }}"
            ))?;
            for r in rows {
                let (Some(l), Some(h)) = (r.get("l"), r.get("h").and_then(qid)) else { continue };
                let e = hits.entry(l.value.clone()).or_default();
                if !e.iter().any(|(q, a)| *q == h && (*a || !alias)) {
                    e.retain(|(q, _)| *q != h);
                    e.push((h, alias));
                }
            }
        }
    }

    // Which items are models at all (an object's own wikidata=* may be the
    // vehicle or the model), which fit which kind, and their names.
    let mut ids: BTreeSet<String> = hits.values().flatten().map(|(q, _)| q.clone()).collect();
    ids.extend(wants.iter().filter_map(|w| w.own.clone()));
    ids.extend(out.iter().flat_map(|(_, v)| v.split(';').map(|q| q.trim().to_string())).filter(|q| q.starts_with('Q')));
    let ids: Vec<String> = ids.into_iter().collect();
    let all_roots: BTreeSet<&str> = MODEL_ROOTS
        .iter()
        .copied()
        .chain([Vehicle::Aircraft, Vehicle::Rail, Vehicle::Military, Vehicle::Road, Vehicle::Ship].into_iter().flat_map(fitting_roots).copied())
        .collect();
    let all = all_roots.iter().map(|q| format!("wd:{q}")).collect::<Vec<_>>().join(" ");
    let mut under: HashMap<String, HashSet<String>> = HashMap::new();
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut descs: HashMap<String, String> = HashMap::new();
    let mut sitelinks: HashMap<String, u32> = HashMap::new();
    let ll = lang_list(langs);
    for chunk in ids.chunks(300) {
        let v = values(chunk);
        for r in sparql.query_any(&format!("SELECT DISTINCT ?h ?r WHERE {{ VALUES ?h {{ {v} }} VALUES ?r {{ {all} }} ?h wdt:P31/wdt:P279* ?r }}"))? {
            if let (Some(h), Some(root)) = (r.get("h").and_then(qid), r.get("r").and_then(qid)) {
                under.entry(h).or_default().insert(root);
            }
        }
        for (pred, target) in [("rdfs:label", &mut labels), ("schema:description", &mut descs)] {
            let mut found: HashMap<String, Vec<(String, String)>> = HashMap::new();
            for r in sparql.query_any(&format!(
                "SELECT ?h ?l WHERE {{ VALUES ?h {{ {v} }} ?h {pred} ?l . FILTER(LANG(?l) IN ({ll},\"mul\")) }}"
            ))? {
                let (Some(h), Some(l)) = (r.get("h").and_then(qid), r.get("l")) else { continue };
                found.entry(h).or_default().push((l.lang.clone().unwrap_or_default(), l.value.clone()));
            }
            for (h, ls) in found {
                if let Some(l) = pick_lang(&ls, langs) {
                    target.insert(h, l);
                }
            }
        }
        for r in sparql.query_any(&format!("SELECT ?h ?n WHERE {{ VALUES ?h {{ {v} }} ?h wikibase:sitelinks ?n }}"))? {
            if let (Some(h), Some(n)) = (r.get("h").and_then(qid), r.get("n").and_then(|n| n.value.parse().ok())) {
                sitelinks.insert(h, n);
            }
        }
    }
    let is_model = |q: &str| under.get(q).is_some_and(|rs| rs.iter().any(|r| MODEL_ROOTS.contains(&r.as_str())));
    let fits = |q: &str, k: Vehicle| under.get(q).is_some_and(|rs| fitting_roots(k).iter().any(|r| rs.contains(*r)));
    let entity = |q: &str, score: f64, reasons: Vec<String>| Entity {
        qid: q.to_string(),
        label: labels.get(q).cloned().unwrap_or_else(|| q.to_string()),
        description: descs.get(q).cloned(),
        sitelinks: sitelinks.get(q).copied().unwrap_or(0),
        born: None,
        died: None,
        human: false,
        score,
        reasons,
    };

    let mut rows = Vec::new();
    for (osm, v) in out {
        let candidates: Vec<Entity> =
            v.split(';').map(str::trim).filter(|q| q.starts_with('Q')).map(|q| entity(q, 1.0, vec!["already on OSM".into()])).collect();
        if candidates.is_empty() {
            continue;
        }
        rows.push(TagSuggestion {
            id: format!("{osm}|{KEY}|{v}"),
            key: KEY.into(),
            primary: osm,
            members: vec![osm],
            text: v.clone(),
            source: Source::Existing,
            from_tag: KEY.into(),
            candidates,
            confident: true,
            linked: true,
        });
    }
    for w in wants {
        let mut best: BTreeMap<String, Entity> = BTreeMap::new();
        let mut add = |e: Entity| {
            if best.get(&e.qid).is_none_or(|b| b.score < e.score) {
                best.insert(e.qid.clone(), e);
            }
        };
        for t in &w.lookups {
            for (q, alias) in hits.get(t).into_iter().flatten() {
                let mut reasons = vec![format!("{} “{t}”", if *alias { "alias" } else { "named" })];
                // A longer text names the model more precisely: "MiG-21 Bisz" over "MiG-21".
                let mut s = if *alias { 0.5 } else { 0.6 } + 0.05 * (t.split(' ').count() as f64 - 1.0).min(2.0);
                if fits(q, w.kind) {
                    s += 0.3;
                    reasons.push("a model of this kind".into());
                } else {
                    s -= 0.2;
                    reasons.push("a model of another kind".into());
                }
                // Wikidata often has a family item with the articles beside a
                // bare item of the same name (MiG–21: 60 articles; MiG-21: 1).
                let n = sitelinks.get(q).copied().unwrap_or(0);
                s += 0.2 * ((1.0 + n as f64).ln() / 60f64.ln()).min(1.0);
                reasons.push(format!("{n} Wikipedia articles"));
                add(entity(q, s, reasons));
            }
        }
        // wikidata=* holding the model, not this one vehicle: the wiki moves
        // it to model:wikidata.
        if let Some(q) = w.own.as_deref().filter(|q| is_model(q)) {
            add(entity(q, 0.95, vec!["the object's wikidata=* is this model, not the vehicle itself".into()]));
        }
        // Below this a model of another kind on a few words of the name:
        // "V60,003" (a locomotive) is no Volvo V60.
        let mut cands: Vec<Entity> = best.into_values().filter(|e| e.score >= 0.4).collect();
        if cands.is_empty() {
            continue;
        }
        cands.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.sitelinks.cmp(&a.sitelinks)));
        cands.truncate(6);
        // The lead counts before the score is capped at 1.
        let lead = cands[0].score - cands.get(1).map(|c| c.score).unwrap_or(0.0);
        let confident = cands[0].score >= 0.8 && (cands.len() == 1 || lead >= 0.15);
        for c in &mut cands {
            c.score = c.score.min(1.0);
        }
        let text = if w.text.is_empty() { w.own.clone().unwrap_or_default() } else { w.text };
        rows.push(TagSuggestion {
            id: format!("{}|{KEY}|{text}", w.osm),
            key: KEY.into(),
            primary: w.osm,
            members: vec![w.osm],
            text,
            source: w.source,
            from_tag: w.from_tag.into(),
            candidates: cands,
            confident,
            linked: false,
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_texts() {
        let l = model_lookups("MiG-21 \"Fishbed\"", false, false);
        assert!(l.contains(&"MiG–21".to_string()) && l.contains(&"MiG-21".to_string()), "{l:?}");
        assert!(model_lookups("MÁV 375 gőzmozdony", false, false).contains(&"MÁV 375".to_string()));
        assert!(model_lookups("MÁV 424 gőzmozdony", false, true).contains(&"MÁV 424 sorozat".to_string()));
        assert!(model_lookups("T-34-es tank (II. világháborús emlékmű)", false, false).contains(&"T-34".to_string()));
        assert!(model_lookups("An-2, HA-MHI", false, false).contains(&"An-2".to_string()));
        assert!(model_lookups("AN-24", false, false).contains(&"An-24".to_string()));
        assert!(model_lookups("T34-Panzer", false, false).contains(&"T–34".to_string()));
        assert!(model_lookups("Saab_J_35Oe_Draken", true, false).contains(&"Saab J 35Oe Draken".to_string()));
        assert!(model_lookups("MiG-21 Bisz 75A", false, false).contains(&"MiG-21 Bisz".to_string()));
        assert_eq!(model_lookups("Phoenix", false, false), Vec::<String>::new());
        assert_eq!(model_lookups("1", false, false), Vec::<String>::new());
        assert!(model_lookups("Hargita", true, false).contains(&"Hargita".to_string()));
    }
}

