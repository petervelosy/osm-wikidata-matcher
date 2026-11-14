//! Wikidata candidates via SPARQL: QLever first (fast, no timeouts on geo
//! filters), the official query service as a fallback.

use crate::geom;
use crate::model::*;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// Item-valued properties whose values become secondary OSM tags.
pub const CLAIMS: &[&str] = &["P170", "P84", "P138", "P547", "P180", "P921", "P137", "P127", "P16", "P361"];
const CLAIM_PROPS: &str =
    "wdt:P170 wdt:P84 wdt:P138 wdt:P547 wdt:P180 wdt:P921 wdt:P137 wdt:P127 wdt:P16 wdt:P361";
/// Operators, owners and networks: their Wikipedia articles go into
/// operator:wikipedia, owner:wikipedia and network:wikipedia.
pub const WIKI_CLAIMS: &[&str] = &["P137", "P127", "P16", "P361"];

pub const USER_AGENT: &str = concat!(
    "BasilicalOsmWikidataMatcher/",
    env!("CARGO_PKG_VERSION"),
    " (desktop tool matching OSM objects to Wikidata items)"
);

const PREFIXES: &str = "PREFIX wd: <http://www.wikidata.org/entity/>
PREFIX wdt: <http://www.wikidata.org/prop/direct/>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX skos: <http://www.w3.org/2004/02/skos/core#>
PREFIX schema: <http://schema.org/>
PREFIX geof: <http://www.opengis.net/def/function/geosparql/>
PREFIX geo: <http://www.opengis.net/ont/geosparql#>
PREFIX wikibase: <http://wikiba.se/ontology#>
PREFIX p: <http://www.wikidata.org/prop/>
PREFIX ps: <http://www.wikidata.org/prop/statement/>
PREFIX pq: <http://www.wikidata.org/prop/qualifier/>
PREFIX psv: <http://www.wikidata.org/prop/statement/value/>
PREFIX pr: <http://www.wikidata.org/prop/reference/>
PREFIX prov: <http://www.w3.org/ns/prov#>
PREFIX bd: <http://www.bigdata.com/rdf#>
";

const ENTITY: &str = "http://www.wikidata.org/entity/";

/// Classes whose instances are never a mappable thing on the ground.
pub const EXCLUDED_ROOTS: &[(&str, &str)] = &[
    ("Q5", "human"),
    ("Q1190554", "occurrence"),
    ("Q4167836", "Wikimedia category"),
    ("Q13406463", "Wikimedia list article"),
    ("Q17442446", "Wikimedia internal item"),
    ("Q3305213", "painting"),
    ("Q16521", "taxon"),
    ("Q7725634", "literary work"),
    ("Q1002697", "periodical"),
    ("Q27020041", "sports season"),
    ("Q15238777", "legislative term"),
    ("Q93288", "contract"),
    ("Q12973014", "sports team"),
    ("Q2088357", "musical ensemble"),
    // Chains and brands go into brand:wikidata on OSM, never wikidata.
    ("Q431289", "brand"),
    ("Q507619", "retail chain"),
    ("Q167270", "trademark"),
    ("Q4167410", "Wikimedia disambiguation page"),
    ("Q101352", "family name"),
    ("Q202444", "given name"),
    ("Q2431196", "audiovisual work"),
    ("Q482994", "album"),
    ("Q105543609", "musical work"),
    // Only for items found by name alone: a company of that name is the
    // brand of the branch here, not the branch (see matching.rs).
    ("Q43229", "organization"),
    // Never excluding: a company's item belongs in operator:wikidata on the
    // building it works from (see matching.rs).
    ("Q4830453", "business"),
    ("Q327333", "government agency"),
    // Never excluding either: an item with a P576 date under these lives on
    // in what OSM maps today, a village as a suburb, a monastery as its ruin
    // (see matching.rs). A destroyed building does not, unless it is a ruin.
    ("Q486972", "settlement"),
    ("Q811979", "structure"),
    ("Q839954", "archaeological site"),
    ("Q109607", "ruins"),
    ("Q19860854", "destroyed building"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Endpoint {
    QLever,
    Wdqs,
}

impl Endpoint {
    fn url(self) -> &'static str {
        match self {
            Endpoint::QLever => "https://qlever.dev/api/wikidata",
            Endpoint::Wdqs => "https://query.wikidata.org/sparql",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Value {
    pub value: String,
    pub lang: Option<String>,
}

pub type Row = HashMap<String, Value>;

pub struct Sparql {
    client: reqwest::blocking::Client,
    cache_dir: Option<PathBuf>,
    /// Cached responses younger than this are reused.
    pub max_age: Duration,
}

impl Sparql {
    pub fn new(cache_dir: Option<PathBuf>) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(180))
            .build()?;
        Ok(Sparql { client, cache_dir, max_age: Duration::from_secs(24 * 3600) })
    }

    fn cache_path(&self, ep: Endpoint, q: &str) -> Option<PathBuf> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (ep.url(), q).hash(&mut h);
        self.cache_dir.as_ref().map(|d| d.join("sparql").join(format!("{:016x}.json", h.finish())))
    }

    /// QLever first, the official service if QLever fails.
    pub fn query_any(&self, body: &str) -> Result<Vec<Row>> {
        self.query(Endpoint::QLever, body).or_else(|_| self.query(Endpoint::Wdqs, body))
    }

    pub fn query(&self, ep: Endpoint, body: &str) -> Result<Vec<Row>> {
        let q = format!("{PREFIXES}{body}");
        let cache = self.cache_path(ep, &q);
        let text = match cache.as_ref().and_then(|p| read_fresh(p, self.max_age)) {
            Some(t) => t,
            None => {
                let mut attempt = 0;
                let text = loop {
                    attempt += 1;
                    let sent = self
                        .client
                        .post(ep.url())
                        .header("Accept", "application/sparql-results+json")
                        .form(&[("query", q.as_str())])
                        .send()
                        .and_then(|r| {
                            let status = r.status();
                            r.text().map(|t| (status, t))
                        });
                    // Both services drop connections or answer 429/5xx when busy; retry with backoff.
                    let retry = match &sent {
                        Ok((status, _)) => matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504),
                        Err(_) => true,
                    };
                    if retry && attempt < 3 {
                        std::thread::sleep(Duration::from_secs(4 * attempt));
                        continue;
                    }
                    let (status, text) = sent.with_context(|| format!("contacting {}", ep.url()))?;
                    if !status.is_success() {
                        bail!("{} answered {status}: {}", ep.url(), text.chars().take(400).collect::<String>());
                    }
                    break text;
                };
                if let Some(p) = &cache {
                    let _ = std::fs::create_dir_all(p.parent().unwrap());
                    let _ = std::fs::write(p, &text);
                }
                text
            }
        };
        parse_results(&text)
    }
}

impl Sparql {
    /// A MediaWiki API GET (Commons), cached like the queries. Asked one at
    /// a time, as the mapper opens items; Commons answers bursts with 429, so
    /// that and maxlag back off.
    pub fn mediawiki(&self, api: &str, params: &[(&str, &str)]) -> Result<serde_json::Value> {
        let mut all: Vec<(&str, &str)> = vec![("format", "json"), ("formatversion", "2"), ("maxlag", "5")];
        all.extend_from_slice(params);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (api, &all).hash(&mut h);
        let cache = self.cache_dir.as_ref().map(|d| d.join("mediawiki").join(format!("{:016x}.json", h.finish())));
        if let Some(t) = cache.as_ref().and_then(|p| read_fresh(p, self.max_age)) {
            return Ok(serde_json::from_str(&t)?);
        }
        let mut attempt = 0;
        let text = loop {
            attempt += 1;
            let sent = self.client.get(api).query(&all).send().and_then(|r| {
                let status = r.status();
                r.text().map(|t| (status, t))
            });
            // maxlag answers 200 with an error body.
            let lagged = matches!(&sent, Ok((_, t)) if t.contains("\"code\":\"maxlag\""));
            let retry = lagged
                || match &sent {
                    Ok((status, _)) => matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504),
                    Err(_) => true,
                };
            if retry && attempt < 4 {
                std::thread::sleep(Duration::from_secs(5 * attempt));
                continue;
            }
            let (status, text) = sent.with_context(|| format!("contacting {api}"))?;
            if !status.is_success() || lagged {
                bail!("{api} answered {status}: {}", text.chars().take(300).collect::<String>());
            }
            break text;
        };
        if let Some(p) = &cache {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, &text);
        }
        Ok(serde_json::from_str(&text)?)
    }
}

fn read_fresh(p: &PathBuf, max_age: Duration) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let age = SystemTime::now().duration_since(m.modified().ok()?).ok()?;
    if age > max_age {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

fn parse_results(text: &str) -> Result<Vec<Row>> {
    #[derive(Deserialize)]
    struct Resp {
        results: Results,
    }
    #[derive(Deserialize)]
    struct Results {
        bindings: Vec<HashMap<String, Binding>>,
    }
    #[derive(Deserialize)]
    struct Binding {
        value: String,
        #[serde(rename = "xml:lang")]
        lang: Option<String>,
    }
    let r: Resp = serde_json::from_str(text).map_err(|e| {
        anyhow!("unexpected SPARQL response ({e}): {}", text.chars().take(300).collect::<String>())
    })?;
    Ok(r.results
        .bindings
        .into_iter()
        .map(|b| b.into_iter().map(|(k, v)| (k, Value { value: v.value, lang: v.lang })).collect())
        .collect())
}

pub fn qid(v: &Value) -> Option<String> {
    v.value.strip_prefix(ENTITY).filter(|s| s.starts_with('Q')).map(String::from)
}

/// Parses "Point(lon lat)"; rejects coordinates on other globes.
pub fn parse_point(wkt: &str) -> Option<Coord> {
    let s = wkt.trim();
    if s.starts_with('<') && !s.starts_with("<http://www.wikidata.org/entity/Q2>") {
        return None;
    }
    let s = &s[s.find('(')? + 1..s.rfind(')')?];
    let mut it = s.split_whitespace();
    let lon: f64 = it.next()?.parse().ok()?;
    let lat: f64 = it.next()?.parse().ok()?;
    Some([lon, lat])
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WdItem {
    pub qid: String,
    pub label: Option<String>,
    pub description: Option<String>,
    /// Labels and aliases in the languages of interest, for name matching.
    pub names: Vec<String>,
    pub coords: Vec<Coord>,
    pub classes: Vec<String>,
    /// Wikipedia language code (subdomain) -> article title.
    pub sitelinks: BTreeMap<String, String>,
    pub commons_category: Option<String>,
    pub image: Option<String>,
    /// OSM elements Wikidata itself points at (P402, P10689, P11693).
    pub osm_ids: Vec<OsmRef>,
    pub heritage: bool,
    pub demolished: bool,
    /// The year of P576 (dissolved, abolished or demolished), when given.
    pub dissolved_year: Option<i32>,
    /// For items without coordinates: the item in the area Wikidata ties
    /// them to (the settlement, a district, a building, a street...).
    pub located_via: Option<String>,
    /// Found only because its label equals an OSM name in the area; Wikidata
    /// has no coordinates or location claims for it.
    pub found_by_name: bool,
    /// Item-valued claims behind secondary OSM tags (P170 creator, P84
    /// architect, P138 named after, ...). "P119<" holds the people buried
    /// here, filled for tombs and graves only.
    pub claims: BTreeMap<String, Vec<String>>,
    /// Street address (P6375), preferring the primary language.
    pub address: Option<String>,
    /// When an operator or owner held the role, from the statement's start
    /// and end time qualifiers: "P137 Q55426046" -> (Some(2019), None).
    #[serde(default)]
    pub claim_periods: BTreeMap<String, (Option<i32>, Option<i32>)>,
    /// Inception (P571) as OSM start_date values ("1876-08-20", "1850s",
    /// "C18"), preferred-rank statements only when there are any.
    #[serde(default)]
    pub inception: Vec<String>,
    /// The coordinate is referenced to GeoNames (stated in / imported from
    /// Q1194038): Lsjbot's hills, often a kilometre or more off.
    #[serde(default)]
    pub geonames_coords: bool,
    /// Every point lies outside the area, within GeoNames' error of it.
    #[serde(default)]
    pub outside: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WdClass {
    pub qid: String,
    pub label: Option<String>,
    /// OSM tags from P1282 along the subclass chain, as "key=value" or "key".
    pub tags: Vec<String>,
    /// Names of the excluded root classes this is a subclass of.
    pub excluded: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WdData {
    pub items: Vec<WdItem>,
    pub classes: HashMap<String, WdClass>,
    /// Labels of the entities named in claims (artists, namesakes...).
    pub entity_labels: HashMap<String, String>,
    /// Operator/owner/network item -> "hu:Title", in the primary language.
    #[serde(default)]
    pub entity_wikipedia: HashMap<String, String>,
    pub endpoint: Endpoint,
}

pub(crate) fn values(ids: &[String]) -> String {
    ids.iter().map(|q| format!("wd:{q}")).collect::<Vec<_>>().join(" ")
}

pub(crate) fn lang_list(langs: &[String]) -> String {
    langs.iter().map(|l| format!("\"{l}\"")).collect::<Vec<_>>().join(",")
}

/// The Wikimedia language codes of the official languages of the item's country.
pub fn country_languages(sparql: &Sparql, settlement_qid: &str) -> Result<Vec<String>> {
    let body = format!(
        "SELECT DISTINCT ?code WHERE {{ wd:{settlement_qid} wdt:P17 ?c . ?c wdt:P37 ?l . ?l wdt:P424 ?code }}"
    );
    let rows = sparql.query(Endpoint::QLever, &body).or_else(|_| sparql.query(Endpoint::Wdqs, &body))?;
    Ok(rows.iter().filter_map(|r| r.get("code").map(|v| v.value.clone())).collect())
}

/// `osm_names`: names of OSM objects in the area, to find Wikidata items that
/// have no location information at all.
pub fn fetch(
    sparql: &Sparql,
    area: &Area,
    osm_names: &[String],
    langs: &[String],
    progress: ProgressFn,
) -> Result<WdData> {
    match fetch_from(sparql, Endpoint::QLever, area, osm_names, langs, progress) {
        Ok(d) => Ok(d),
        Err(e) => {
            report(progress, &format!("QLever failed ({e}); trying query.wikidata.org"), None);
            fetch_from(sparql, Endpoint::Wdqs, area, osm_names, langs, progress)
        }
    }
}

fn fetch_from(
    sparql: &Sparql,
    ep: Endpoint,
    area: &Area,
    osm_names: &[String],
    langs: &[String],
    progress: ProgressFn,
) -> Result<WdData> {
    // Wider than the area: a GeoNames point may lie over the boundary from
    // the place it stands for (Homlajt-hegy, Nőtincs, is 1.36 km east).
    let b = area.bbox.buffered(GEONAMES_SLACK_M);
    let outline = crate::model::Geometry::Polygon(area.outers.clone());
    report(progress, "Finding Wikidata items in the area", None);
    let body = match ep {
        Endpoint::QLever => format!(
            "SELECT ?item ?loc WHERE {{ ?item wdt:P625 ?loc . \
             FILTER(geof:latitude(?loc) >= {} && geof:latitude(?loc) <= {} && \
             geof:longitude(?loc) >= {} && geof:longitude(?loc) <= {}) }}",
            b.min_lat, b.max_lat, b.min_lon, b.max_lon
        ),
        Endpoint::Wdqs => format!(
            "SELECT ?item ?loc WHERE {{ SERVICE wikibase:box {{ ?item wdt:P625 ?loc . \
             bd:serviceParam wikibase:cornerSouthWest \"Point({} {})\"^^geo:wktLiteral . \
             bd:serviceParam wikibase:cornerNorthEast \"Point({} {})\"^^geo:wktLiteral . }} }}",
            b.min_lon, b.min_lat, b.max_lon, b.max_lat
        ),
    };
    let mut items: BTreeMap<String, WdItem> = BTreeMap::new();
    for row in sparql.query(ep, &body)? {
        let (Some(q), Some(loc)) = (row.get("item").and_then(qid), row.get("loc")) else { continue };
        let Some(c) = parse_point(&loc.value) else { continue };
        let inside = geom::polygon_contains(&area.outers, &area.inners, c);
        if !inside && geom::distance_m(&outline, c) > GEONAMES_SLACK_M {
            continue;
        }
        let it = items.entry(q.clone()).or_insert_with(|| WdItem { qid: q, outside: true, ..Default::default() });
        it.outside &= !inside;
        if !it.coords.contains(&c) {
            it.coords.push(c);
        }
    }
    // Items with no coordinates of their own that Wikidata still places here:
    // located in, at, on a street of, part of, or headquartered in the
    // settlement or anything inside it.
    const LINKS: &str = "wdt:P131|wdt:P276|wdt:P361|wdt:P669|wdt:P159";
    if let Some(area_q) = area.tags.get("wikidata").filter(|q| q.starts_with('Q')) {
        report(progress, "Finding Wikidata items without coordinates", None);
        let body = format!(
            "SELECT DISTINCT ?item ?x WHERE {{ ?x wdt:P131* wd:{area_q} . ?item {LINKS} ?x . \
             FILTER NOT EXISTS {{ ?item wdt:P625 ?c }} }}"
        );
        for row in sparql.query(ep, &body)? {
            let (Some(q), Some(x)) = (row.get("item").and_then(qid), row.get("x").and_then(qid)) else { continue };
            items.entry(q.clone()).or_insert_with(|| WdItem { qid: q, located_via: Some(x), ..Default::default() });
        }
    }
    // ... or that belong to something here which has coordinates but no P131.
    let located: Vec<String> = items.values().filter(|i| !i.coords.is_empty()).map(|i| i.qid.clone()).collect();
    for chunk in located.chunks(400) {
        let body = format!(
            "SELECT DISTINCT ?item ?x WHERE {{ VALUES ?x {{ {} }} ?item {LINKS} ?x . \
             FILTER NOT EXISTS {{ ?item wdt:P625 ?c }} }}",
            values(chunk)
        );
        for row in sparql.query(ep, &body)? {
            let (Some(q), Some(x)) = (row.get("item").and_then(qid), row.get("x").and_then(qid)) else { continue };
            items.entry(q.clone()).or_insert_with(|| WdItem { qid: q, located_via: Some(x), ..Default::default() });
        }
    }
    // Items with no location claims at all, whose label equals an OSM name
    // here. Most are homonyms (people, brands); class checks weed them out.
    // Empty unless the caller asked for this (slow) search.
    let lang = langs.first().cloned().unwrap_or_else(|| "en".into());
    let chunks: Vec<&[String]> = osm_names.chunks(500).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        report(progress, "Looking up OSM names on Wikidata", Some(i as f32 / chunks.len() as f32));
        let labels = chunk
            .iter()
            .flat_map(|n| {
                let lit = serde_json::to_string(n).unwrap_or_default();
                [format!("{lit}@{lang}"), format!("{lit}@mul")]
            })
            .collect::<Vec<_>>()
            .join(" ");
        let body = format!(
            "SELECT DISTINCT ?item WHERE {{ VALUES ?l {{ {labels} }} ?item rdfs:label ?l . \
             FILTER NOT EXISTS {{ ?item wdt:P625|wdt:P131|wdt:P276|wdt:P361|wdt:P669|wdt:P159 ?z }} }}"
        );
        for row in sparql.query(ep, &body)? {
            let Some(q) = row.get("item").and_then(qid) else { continue };
            items.entry(q.clone()).or_insert_with(|| WdItem { qid: q, found_by_name: true, ..Default::default() });
        }
    }
    let ids: Vec<String> = items.keys().cloned().collect();
    // The official service times out on big VALUES blocks; QLever does not.
    let (item_chunk, class_chunk) = match ep {
        Endpoint::QLever => (400, 300),
        Endpoint::Wdqs => (100, 8),
    };
    let chunks: Vec<&[String]> = ids.chunks(item_chunk).collect();
    let ll = lang_list(langs);

    for (i, chunk) in chunks.iter().enumerate() {
        report(progress, "Fetching item details", Some(i as f32 / chunks.len() as f32));
        let v = values(chunk);

        // One query per kind: a UNION of the three is ten times slower on QLever.
        let mut labels: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut descs: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for (kind, pred) in [("label", "rdfs:label"), ("alias", "skos:altLabel"), ("desc", "schema:description")] {
            let rows = sparql.query(
                ep,
                &format!(
                    "SELECT ?item ?l WHERE {{ VALUES ?item {{ {v} }} ?item {pred} ?l . \
                     FILTER(LANG(?l) IN ({ll},\"mul\")) }}"
                ),
            )?;
            for r in rows {
                let (Some(q), Some(l)) = (r.get("item").and_then(qid), r.get("l")) else { continue };
                let lang = l.lang.clone().unwrap_or_default();
                let Some(it) = items.get_mut(&q) else { continue };
                match kind {
                    "desc" => descs.entry(q).or_default().push((lang, l.value.clone())),
                    "label" => {
                        labels.entry(q).or_default().push((lang, l.value.clone()));
                        push_unique(&mut it.names, &l.value);
                    }
                    _ => push_unique(&mut it.names, &l.value),
                }
            }
        }
        // Bot-made items (GeoNames hills and streams) often have labels only in sv/ceb/nl.
        let unlabelled: Vec<String> = chunk.iter().filter(|q| !labels.contains_key(*q)).cloned().collect();
        if !unlabelled.is_empty() {
            let rows = sparql.query(
                ep,
                &format!("SELECT ?item ?l WHERE {{ VALUES ?item {{ {} }} ?item rdfs:label ?l }}", values(&unlabelled)),
            )?;
            for r in rows {
                let (Some(q), Some(l)) = (r.get("item").and_then(qid), r.get("l")) else { continue };
                let lang = l.lang.clone().unwrap_or_default();
                if let Some(it) = items.get_mut(&q) {
                    push_unique(&mut it.names, &l.value);
                    labels.entry(q).or_default().push((lang, l.value.clone()));
                }
            }
        }
        for (q, ls) in labels {
            items.get_mut(&q).unwrap().label = pick_lang(&ls, langs);
        }
        for (q, ds) in descs {
            items.get_mut(&q).unwrap().description = pick_lang(&ds, langs);
        }

        let rows = sparql.query(
            ep,
            &format!(
                "SELECT ?item ?w ?t WHERE {{ VALUES ?item {{ {v} }} \
                 ?a schema:about ?item ; schema:isPartOf ?w ; schema:name ?t . \
                 FILTER(CONTAINS(STR(?w), \".wikipedia.org/\")) }}"
            ),
        )?;
        for r in rows {
            let (Some(q), Some(w), Some(t)) = (r.get("item").and_then(qid), r.get("w"), r.get("t")) else { continue };
            let host = w.value.trim_start_matches("https://").trim_start_matches("http://");
            let code = host.split(".wikipedia.org").next().unwrap_or("").to_string();
            if let Some(it) = items.get_mut(&q) {
                it.sitelinks.insert(code, t.value.clone());
            }
        }

        let rows = sparql.query(
            ep,
            &format!(
                "SELECT ?item ?p ?v WHERE {{ VALUES ?item {{ {v} }} \
                 VALUES ?p {{ wdt:P31 wdt:P373 wdt:P18 wdt:P402 wdt:P10689 wdt:P11693 wdt:P1435 wdt:P576 wdt:P6375 {CLAIM_PROPS} }} \
                 ?item ?p ?v }}"
            ),
        )?;
        for r in rows {
            let (Some(q), Some(p), Some(val)) = (r.get("item").and_then(qid), r.get("p"), r.get("v")) else { continue };
            let Some(it) = items.get_mut(&q) else { continue };
            let p = p.value.rsplit('/').next().unwrap_or("");
            match p {
                "P31" => {
                    if let Some(c) = qid(val) {
                        push_unique(&mut it.classes, &c);
                    }
                }
                "P373" => it.commons_category = Some(val.value.clone()),
                "P18" => {
                    if it.image.is_none() {
                        it.image = commons_file_name(&val.value);
                    }
                }
                "P402" | "P10689" | "P11693" => {
                    if let Ok(id) = val.value.trim().parse::<i64>() {
                        it.osm_ids.push(match p {
                            "P402" => OsmRef::relation(id),
                            "P10689" => OsmRef::way(id),
                            _ => OsmRef::node(id),
                        });
                    }
                }
                "P1435" => it.heritage = true,
                "P6375" => {
                    let primary = val.lang.as_deref() == langs.first().map(|s| s.as_str());
                    if it.address.is_none() || primary {
                        it.address = Some(val.value.clone());
                    }
                }
                "P576" => {
                    it.demolished = true;
                    let y = year_of(&val.value);
                    if y.is_some() && (it.dissolved_year.is_none() || y < it.dissolved_year) {
                        it.dissolved_year = y;
                    }
                }
                p if CLAIMS.contains(&p) => {
                    if let Some(v) = qid(val) {
                        let list = it.claims.entry(p.to_string()).or_default();
                        if !list.contains(&v) {
                            list.push(v);
                        }
                    }
                }
                _ => {}
            }
        }

        // Coordinates taken from GeoNames.
        let rows = sparql.query(
            ep,
            &format!(
                "SELECT DISTINCT ?item WHERE {{ VALUES ?item {{ {v} }} ?item p:P625 ?st . ?st prov:wasDerivedFrom ?r . \
                 VALUES ?rp {{ pr:P248 pr:P143 }} ?r ?rp wd:Q1194038 }}"
            ),
        )?;
        for r in rows {
            if let Some(it) = r.get("item").and_then(qid).and_then(|q| items.get_mut(&q)) {
                it.geonames_coords = true;
            }
        }

        // Inception with its precision: a year on Wikidata is often a decade or a century.
        let rows = sparql.query(
            ep,
            &format!(
                "SELECT ?item ?t ?p ?r WHERE {{ VALUES ?item {{ {v} }} ?item p:P571 ?st . ?st psv:P571 ?val ; wikibase:rank ?r . \
                 ?val wikibase:timeValue ?t ; wikibase:timePrecision ?p }}"
            ),
        )?;
        let mut dates: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
        for r in rows {
            let (Some(q), Some(t), Some(p)) = (r.get("item").and_then(qid), r.get("t"), r.get("p")) else { continue };
            let rank = r.get("r").map(|x| x.value.rsplit('#').next().unwrap_or("").to_string()).unwrap_or_default();
            let Some(d) = p.value.parse().ok().and_then(|p| osm_date(&t.value, p)) else { continue };
            let e = dates.entry(q).or_default();
            match rank.as_str() {
                "PreferredRank" => push_unique(&mut e.0, &d),
                "NormalRank" => push_unique(&mut e.1, &d),
                _ => {}
            }
        }
        for (q, (preferred, normal)) in dates {
            if let Some(it) = items.get_mut(&q) {
                it.inception = if preferred.is_empty() { normal } else { preferred };
            }
        }

        // Operators and owners change; Wikidata keeps the old ones with an end time.
        for prop in PERIOD_CLAIMS {
            let rows = sparql.query(
                ep,
                &format!(
                    "SELECT ?item ?v ?s ?e WHERE {{ VALUES ?item {{ {v} }} ?item p:{prop} ?st . ?st ps:{prop} ?v . \
                     OPTIONAL {{ ?st pq:P580 ?s }} OPTIONAL {{ ?st pq:P582 ?e }} }}"
                ),
            )?;
            for r in rows {
                let (Some(q), Some(val)) = (r.get("item").and_then(qid), r.get("v").and_then(qid)) else { continue };
                let year = |k: &str| r.get(k).and_then(|x| year_of(&x.value));
                let (start, end) = (year("s"), year("e"));
                if start.is_none() && end.is_none() {
                    continue;
                }
                if let Some(it) = items.get_mut(&q) {
                    it.claim_periods.insert(format!("{prop} {val}"), (start, end));
                }
            }
        }
    }

    // Points just outside count only when they come from GeoNames.
    items.retain(|_, it| !it.outside || it.geonames_coords);

    report(progress, "Fetching class information", None);
    let class_ids: Vec<String> = items
        .values()
        .flat_map(|i| i.classes.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut classes: HashMap<String, WdClass> =
        class_ids.iter().map(|q| (q.clone(), WdClass { qid: q.clone(), ..Default::default() })).collect();
    let excluded_values = EXCLUDED_ROOTS.iter().map(|(q, _)| format!("wd:{q}")).collect::<Vec<_>>().join(" ");
    for chunk in class_ids.chunks(class_chunk) {
        let v = values(chunk);
        let rows = sparql.query(
            ep,
            &format!(
                "SELECT ?c ?l WHERE {{ VALUES ?c {{ {v} }} ?c rdfs:label ?l . FILTER(LANG(?l) IN ({ll},\"mul\")) }}"
            ),
        )?;
        let mut labels: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for r in rows {
            if let (Some(c), Some(l)) = (r.get("c").and_then(qid), r.get("l")) {
                labels.entry(c).or_default().push((l.lang.clone().unwrap_or_default(), l.value.clone()));
            }
        }
        // Class names read best in English for most mappers; fall back to the local language.
        let en_first: Vec<String> = std::iter::once("en".to_string()).chain(langs.iter().cloned()).collect();
        for (c, ls) in labels {
            classes.get_mut(&c).unwrap().label = pick_lang(&ls, &en_first);
        }
        let rows = sparql.query(
            ep,
            &format!("SELECT DISTINCT ?c ?tag WHERE {{ VALUES ?c {{ {v} }} ?c wdt:P279* ?s . ?s wdt:P1282 ?tag }}"),
        )?;
        for r in rows {
            if let (Some(c), Some(t)) = (r.get("c").and_then(qid), r.get("tag")) {
                let t = t.value.trim_start_matches("Tag:").trim_start_matches("Key:").to_string();
                let cl = classes.get_mut(&c).unwrap();
                push_unique(&mut cl.tags, &t);
            }
        }
        let rows = sparql.query(
            ep,
            &format!("SELECT DISTINCT ?c ?ex WHERE {{ VALUES ?c {{ {v} }} VALUES ?ex {{ {excluded_values} }} ?c wdt:P279* ?ex }}"),
        )?;
        for r in rows {
            if let (Some(c), Some(ex)) = (r.get("c").and_then(qid), r.get("ex").and_then(qid)) {
                let name = EXCLUDED_ROOTS.iter().find(|(q, _)| *q == ex).map(|(_, n)| n.to_string());
                if let Some(n) = name {
                    push_unique(&mut classes.get_mut(&c).unwrap().excluded, &n);
                }
            }
        }
    }

    // People buried here, for tombs and graves only: a cemetery has
    // thousands, and buried:wikidata belongs on the grave (OSM wiki).
    let is_grave = |it: &WdItem| {
        it.classes.iter().filter_map(|c| classes.get(c)).flat_map(|c| &c.tags).any(|t| {
            matches!(t.as_str(), "historic=tomb" | "historic=grave" | "cemetery=grave" | "building=mausoleum")
        })
    };
    let graves: Vec<String> = items.values().filter(|i| is_grave(i)).map(|i| i.qid.clone()).collect();
    for chunk in graves.chunks(300) {
        report(progress, "Finding who is buried in tombs", None);
        let body = format!(
            "SELECT ?item ?p WHERE {{ VALUES ?item {{ {} }} ?p wdt:P119 ?item . ?p wdt:P31 wd:Q5 }}",
            values(chunk)
        );
        for r in sparql.query(ep, &body)? {
            let (Some(q), Some(p)) = (r.get("item").and_then(qid), r.get("p").and_then(qid)) else { continue };
            if let Some(it) = items.get_mut(&q) {
                let list = it.claims.entry("P119<".to_string()).or_default();
                if !list.contains(&p) {
                    list.push(p);
                }
            }
        }
    }

    // A line's network: "transport network" (P16), else "part of" (P361).
    // Only values that are transport networks (Q924286) count: the two also
    // name bus companies, boulevards a tram runs along, World Heritage sites.
    report(progress, "Checking transport networks", None);
    let nets: Vec<String> = items
        .values()
        .flat_map(|i| ["P16", "P361"].iter().filter_map(|p| i.claims.get(*p)).flatten().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut networks: HashSet<String> = HashSet::new();
    for chunk in nets.chunks(400) {
        let rows = sparql.query(
            ep,
            &format!(
                "SELECT DISTINCT ?e WHERE {{ VALUES ?e {{ {} }} ?e wdt:P31/wdt:P279* wd:Q924286 }}",
                values(chunk)
            ),
        )?;
        networks.extend(rows.iter().filter_map(|r| r.get("e").and_then(qid)));
    }
    for it in items.values_mut() {
        for p in ["P16", "P361"] {
            if let Some(v) = it.claims.get_mut(p) {
                v.retain(|q| networks.contains(q));
                if v.is_empty() {
                    it.claims.remove(p);
                }
            }
        }
    }

    report(progress, "Fetching names of artists, architects and namesakes", None);
    let referenced: Vec<String> = items
        .values()
        .flat_map(|i| i.claims.values().flatten().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut entity_labels = HashMap::new();
    for chunk in referenced.chunks(400) {
        let rows = sparql.query(
            ep,
            &format!(
                "SELECT ?e ?l WHERE {{ VALUES ?e {{ {} }} ?e rdfs:label ?l . FILTER(LANG(?l) IN ({ll},\"mul\")) }}",
                values(chunk)
            ),
        )?;
        let mut by: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for r in rows {
            if let (Some(e), Some(l)) = (r.get("e").and_then(qid), r.get("l")) {
                by.entry(e).or_default().push((l.lang.clone().unwrap_or_default(), l.value.clone()));
            }
        }
        for (e, ls) in by {
            if let Some(l) = pick_lang(&ls, langs) {
                entity_labels.insert(e, l);
            }
        }
    }

    // Articles in the primary language of operators, owners and networks.
    let wiki_refs: Vec<String> = items
        .values()
        .flat_map(|i| WIKI_CLAIMS.iter().filter_map(|p| i.claims.get(*p)).flatten().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut entity_wikipedia = HashMap::new();
    if let Some(lang) = langs.first() {
        for chunk in wiki_refs.chunks(400) {
            let rows = sparql.query(
                ep,
                &format!(
                    "SELECT ?e ?t WHERE {{ VALUES ?e {{ {} }} ?a schema:about ?e ; schema:isPartOf <https://{lang}.wikipedia.org/> ; schema:name ?t }}",
                    values(chunk)
                ),
            )?;
            for r in rows {
                if let (Some(e), Some(t)) = (r.get("e").and_then(qid), r.get("t")) {
                    entity_wikipedia.insert(e, format!("{lang}:{}", t.value));
                }
            }
        }
    }

    Ok(WdData { items: items.into_values().collect(), classes, entity_labels, entity_wikipedia, endpoint: ep })
}

/// A Wikidata time value as an OSM date (Key:start_date): day and month
/// only from 1583 on (Gregorian), "1850s" for a decade, "C18" for a century.
/// Dates before the common era are left out.
pub fn osm_date(t: &str, precision: u8) -> Option<String> {
    if t.starts_with('-') {
        return None;
    }
    let t = t.trim_start_matches('+');
    let mut parts = t.split(['-', 'T']);
    let y: i32 = parts.next()?.parse().ok()?;
    let m = parts.next().unwrap_or("01");
    let d = parts.next().unwrap_or("01");
    if y <= 0 {
        return None;
    }
    Some(match precision {
        11 if y >= 1583 => format!("{y:04}-{m}-{d}"),
        10 if y >= 1583 => format!("{y:04}-{m}"),
        9..=11 => format!("{y}"),
        8 => format!("{}s", y / 10 * 10),
        // Wikidata counts 1700 in the 17th century, 1701 in the 18th.
        7 => format!("C{}", (y + 99) / 100),
        _ => return None,
    })
}

/// How far a point from GeoNames may be from the place: measured, Isten-hegy
/// 923 m (rounded) and Homlajt-hegy 1,359 m (misplaced) in Nógrád.
pub const GEONAMES_SLACK_M: f64 = 1500.0;

/// Claims whose statements carry start and end times worth showing.
pub const PERIOD_CLAIMS: &[&str] = &["P137", "P127"];

/// "2018-12-31T00:00:00Z" -> 2018 (also "-0300-..." for BCE).
fn year_of(t: &str) -> Option<i32> {
    let neg = t.starts_with('-');
    let digits: String = t.trim_start_matches(['-', '+']).chars().take_while(|c| c.is_ascii_digit()).collect();
    let y: i32 = digits.parse().ok()?;
    Some(if neg { -y } else { y })
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    if !v.iter().any(|x| x == s) {
        v.push(s.to_string());
    }
}

pub(crate) fn pick_lang(options: &[(String, String)], langs: &[String]) -> Option<String> {
    for l in langs.iter().map(|s| s.as_str()).chain(["mul"]) {
        if let Some((_, v)) = options.iter().find(|(ol, _)| ol == l) {
            return Some(v.clone());
        }
    }
    options.first().map(|(_, v)| v.clone())
}

/// "http://commons.wikimedia.org/wiki/Special:FilePath/A%20b.jpg" -> "A b.jpg"
fn commons_file_name(url: &str) -> Option<String> {
    let name = url.rsplit("Special:FilePath/").next()?;
    let name = urlencoding::decode(name).ok()?.replace('_', " ");
    if name.is_empty() || name.contains("://") {
        None
    } else {
        Some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_points() {
        assert_eq!(parse_point("POINT(16.590349 47.689924)"), Some([16.590349, 47.689924]));
        assert_eq!(parse_point("Point(1 2)"), Some([1.0, 2.0]));
        assert_eq!(parse_point("<http://www.wikidata.org/entity/Q405> Point(1 2)"), None);
    }

    #[test]
    fn commons_names() {
        assert_eq!(
            commons_file_name("http://commons.wikimedia.org/wiki/Special:FilePath/Sopron%20T%C5%B1zorony.jpg").as_deref(),
            Some("Sopron Tűzorony.jpg")
        );
    }
}
