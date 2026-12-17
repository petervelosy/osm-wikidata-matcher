//! Facts from text (docs/BUSINESS-LOGIC.md § 4.10): an item's Wikipedia
//! articles and Commons descriptions are read by an OpenAI model, which
//! proposes Wikidata statements, each with the sentence it comes from. The
//! mapper ticks the ones that are right; nothing is added otherwise.
//!
//! What the model says is not trusted:
//! - a fact whose quote is not in the source, word for word, is dropped;
//! - only the properties listed here, with their datatypes, are accepted;
//! - an item value is the article's own link where the quote has one, else
//!   a search the mapper picks from;
//! - a value Wikidata has already is shown, not offered.
//!
//! The text is read without infoboxes (TextExtracts drops tables, and on
//! Commons only the description is kept): many infoboxes show Wikidata's own
//! values, which must not come back as if Wikipedia said them.
//!
//! Every statement is referenced as imported from that Wikimedia project
//! (P143), with the article's revision (P4656) and the day it was read (P813).

use crate::text::normalize;
use crate::wikidata::Sparql;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const DEFAULT_MODEL: &str = "gpt-5.4-mini";
/// Defaults of earlier versions, kept in settings by saving the dialog: read as the default now.
pub const OLD_DEFAULTS: &[&str] = &["gpt-5-mini"];
const OPENAI: &str = "https://api.openai.com/v1/chat/completions";
const COMMONS_API: &str = "https://commons.wikimedia.org/w/api.php";
const WIKIDATA_API: &str = "https://www.wikidata.org/w/api.php";
/// Characters of one article given to the model: about 10 000 tokens.
const MAX_ARTICLE: usize = 40_000;
/// Characters of one Commons description.
const MAX_COMMONS: usize = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Item,
    Time,
    Quantity,
    /// Monolingual text.
    Text,
}

pub struct Prop {
    pub id: &'static str,
    pub kind: Kind,
    pub label: &'static str,
    /// What the model is told to put there.
    pub hint: &'static str,
    /// Units allowed (keys of `UNITS`); "1" is a plain count.
    pub units: &'static [&'static str],
    /// One value is expected: a different one on Wikidata is shown beside it.
    pub single: bool,
    /// Start and end time (P580, P582) are kept.
    pub period: bool,
}

const fn p(id: &'static str, kind: Kind, label: &'static str, hint: &'static str) -> Prop {
    Prop { id, kind, label, hint, units: &[], single: false, period: false }
}
const fn one(id: &'static str, kind: Kind, label: &'static str, hint: &'static str) -> Prop {
    Prop { id, kind, label, hint, units: &[], single: true, period: false }
}
const fn period(id: &'static str, kind: Kind, label: &'static str, hint: &'static str) -> Prop {
    Prop { id, kind, label, hint, units: &[], single: false, period: true }
}
const fn size(id: &'static str, label: &'static str, hint: &'static str, units: &'static [&'static str]) -> Prop {
    Prop { id, kind: Kind::Quantity, label, hint, units, single: true, period: false }
}

/// What may be read from text: facts Linked Open Data clients ask about
/// places and things in general (when, who, what it is made of, how big, what
/// it was called), not only heritage, and that a sentence can state outright.
/// Left out: identifiers and heritage listings (from their registers, not
/// prose), coordinates, websites, and numbers that change every year
/// (visitors, students, employees).
pub const PROPS: &[Prop] = &[
    // When
    one("P571", Kind::Time, "inception", "when it came into being: built (completed), founded, made, set up, unveiled"),
    one("P1619", Kind::Time, "date of official opening", "when it was officially opened or inaugurated"),
    one("P576", Kind::Time, "dissolved, abolished or demolished", "when it was demolished, destroyed for good, closed down or dissolved"),
    one("P1249", Kind::Time, "time of earliest written record", "the year it was first mentioned in writing"),
    period(
        "P793",
        Kind::Item,
        "significant event",
        "an event in its history, with its date: construction (with start and end), reconstruction, restoration, renovation, extension, fire, flood",
    ),
    // Who
    p("P84", Kind::Item, "architect", "the person or firm that designed the building or structure"),
    p("P170", Kind::Item, "creator", "the sculptor, painter or maker of an artwork or object"),
    p("P88", Kind::Item, "commissioned by", "who ordered or paid for it to be made"),
    p("P112", Kind::Item, "founded by", "who founded it (an institution, a settlement, a church)"),
    p("P193", Kind::Item, "main building contractor", "the builder or construction firm"),
    period("P127", Kind::Item, "owned by", "its owner, with the years when the text gives them"),
    period("P137", Kind::Item, "operator", "who runs it, with the years when the text gives them"),
    period("P466", Kind::Item, "occupant", "an institution housed in the building, with the years when the text gives them"),
    p("P138", Kind::Item, "named after", "the person, place or thing it is named after"),
    p("P547", Kind::Item, "commemorates", "the person or event a memorial or plaque commemorates"),
    p("P825", Kind::Item, "dedicated to", "the saint or person a church, chapel or altar is dedicated to"),
    p("P180", Kind::Item, "depicts", "what or whom an artwork shows"),
    // Names
    period(
        "P1448",
        Kind::Text,
        "official name",
        "a name it bears or bore, in the language of that name; a former name gets the year it ended, and the year it started when the text says",
    ),
    p("P1449", Kind::Text, "nickname", "a popular name the text says it is called"),
    // What it is like
    p("P149", Kind::Item, "architectural style", "the style of the building: Gothic, Baroque, Art Nouveau, socialist realism"),
    p("P186", Kind::Item, "made from material", "what it is made of: sandstone, bronze, brick, reinforced concrete"),
    p("P136", Kind::Item, "genre", "the kind of artwork: relief, bust, equestrian statue"),
    Prop { units: &["1"], ..one("P1101", Kind::Quantity, "floors above ground", "the number of storeys above ground") },
    size("P2048", "height", "how tall it is", &["m"]),
    size("P2043", "length", "how long it is", &["m", "km"]),
    size("P2049", "width", "how wide it is", &["m", "km"]),
    size("P2046", "area", "its area", &["m2", "ha", "km2"]),
    size("P2044", "elevation above sea level", "how high above sea level it lies", &["m"]),
    size("P1083", "maximum capacity", "how many people it holds: seats, places, beds", &["1"]),
    // Where and what it belongs to
    p("P140", Kind::Item, "religion or worldview", "the religion or denomination of a church or religious building"),
    p("P361", Kind::Item, "part of", "the larger whole it belongs to: a castle complex, an ensemble, a park"),
    p("P706", Kind::Item, "located in/on physical feature", "the hill, valley, island or river bank it stands on"),
    one("P6375", Kind::Text, "street address", "its street address, in the local language"),
];

/// Unit keys the model may give, and their items.
pub const UNITS: &[(&str, &str, &str)] = &[
    ("m", "Q11573", "m"),
    ("km", "Q828224", "km"),
    ("m2", "Q25343", "m²"),
    ("ha", "Q35852", "ha"),
    ("km2", "Q712226", "km²"),
    ("1", "", ""),
];

pub fn prop(id: &str) -> Option<&'static Prop> {
    PROPS.iter().find(|p| p.id == id)
}

/// Wikimedia projects by database name: Commons and the larger Wikipedias of
/// the region. Others are asked from Wikidata (P1800).
const PROJECTS: &[(&str, &str)] = &[
    ("commonswiki", "Q565"),
    ("enwiki", "Q328"),
    ("huwiki", "Q53464"),
    ("dewiki", "Q48183"),
    ("frwiki", "Q8447"),
    ("itwiki", "Q11920"),
    ("eswiki", "Q8449"),
    ("plwiki", "Q1551807"),
    ("nlwiki", "Q10000"),
    ("cswiki", "Q191168"),
    ("skwiki", "Q192582"),
    ("rowiki", "Q199864"),
    ("hrwiki", "Q203488"),
    ("srwiki", "Q200386"),
    ("slwiki", "Q14380"),
    ("ruwiki", "Q206855"),
    ("ukwiki", "Q199698"),
];

// ---------------------------------------------------------------------------
// Sources

/// What to read for an item.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Request {
    pub qid: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The item's classes, as labels.
    #[serde(default)]
    pub classes: Vec<String>,
    /// Language code to article title.
    #[serde(default)]
    pub sitelinks: BTreeMap<String, String>,
    /// The articles to read, by language, in this order.
    #[serde(default)]
    pub langs: Vec<String>,
    #[serde(default)]
    pub commons_category: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
}

/// A text the model read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Source {
    /// Database name: "huwiki", "commonswiki".
    pub site: String,
    /// The project's item, for P143.
    pub project: String,
    /// The language the text is in ("" for Commons, which mixes them).
    pub lang: String,
    pub title: String,
    pub revid: u64,
    /// The revision read, for P4656.
    pub url: String,
    #[serde(skip)]
    pub text: String,
    /// Link text (normalized) to the page it links, from the wikitext.
    #[serde(skip)]
    pub links: Vec<(String, String)>,
}

fn wikipedia_api(lang: &str) -> String {
    format!("https://{lang}.wikipedia.org/w/api.php")
}

fn host_of(site: &str) -> String {
    match site {
        "commonswiki" => "commons.wikimedia.org".into(),
        s => format!("{}.wikipedia.org", s.trim_end_matches("wiki")),
    }
}

fn permalink(site: &str, title: &str, revid: u64) -> String {
    format!("https://{}/w/index.php?title={}&oldid={revid}", host_of(site), urlencoding::encode(&title.replace(' ', "_")))
}

/// The item of a Wikimedia project, for P143.
fn project_item(sparql: &Sparql, site: &str) -> Result<String> {
    if let Some((_, q)) = PROJECTS.iter().find(|(s, _)| *s == site) {
        return Ok(q.to_string());
    }
    let rows = sparql.query_any(&format!("SELECT ?w WHERE {{ ?w wdt:P1800 \"{site}\" }}"))?;
    rows.iter()
        .find_map(|r| r.get("w").and_then(|v| v.value.rsplit('/').next()).map(String::from))
        .with_context(|| format!("Wikidata has no item for {site}"))
}

/// The Wikipedia articles and Commons pages of the request.
pub fn sources(sparql: &Sparql, req: &Request) -> Result<Vec<Source>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for lang in &req.langs {
        let Some(title) = req.sitelinks.get(lang) else { continue };
        if !seen.insert(lang.clone()) {
            continue;
        }
        if let Some(s) = article(sparql, lang, title, MAX_ARTICLE)? {
            out.push(s);
        }
    }
    if let Some(c) = &req.commons_category {
        if let Some(s) = commons_page(sparql, &format!("Category:{}", c.trim_start_matches("Category:")), false)? {
            out.push(s);
        }
    }
    if let Some(f) = &req.image {
        if let Some(s) = commons_page(sparql, &format!("File:{}", f.trim_start_matches("File:")), true)? {
            out.push(s);
        }
    }
    Ok(out)
}

/// A text the model would read, for the mapper to see first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceText {
    pub site: String,
    pub lang: String,
    pub title: String,
    pub url: String,
    /// As the model gets it (an article cut at its length limit).
    pub text: String,
}

/// One property the app reads, as Wikidata has it now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Current {
    pub property: String,
    pub label: String,
    pub values: Vec<String>,
}

/// What the item has now: the values of the properties the app reads (items
/// by label), and how many statements it has in all. Shown before reading, so
/// the mapper sees whether a reading can add anything (Peter, 12 December).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemNow {
    pub statements: usize,
    pub current: Vec<Current>,
}

pub fn item_now(sparql: &Sparql, qid: &str, lang: &str) -> Result<ItemNow> {
    let r = sparql.with_max_age(Duration::ZERO).mediawiki(WIKIDATA_API, &[("action", "wbgetentities"), ("ids", qid), ("props", "claims")])?;
    let claims = &r["entities"][qid]["claims"];
    let statements = claims.as_object().map(|o| o.values().filter_map(|v| v.as_array()).map(|a| a.len()).sum()).unwrap_or(0);
    let existing = existing_values(claims);
    let need: Vec<String> = PROPS
        .iter()
        .filter(|p| p.kind == Kind::Item)
        .flat_map(|p| existing.get(p.id).map(|e| e.1.clone()).unwrap_or_default())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let names = labels(sparql, &need, lang);
    let current = PROPS
        .iter()
        .filter_map(|p| {
            let (_, shown) = existing.get(p.id)?;
            let values = shown
                .iter()
                .map(|v| match names.get(v) {
                    Some((l, _)) if p.kind == Kind::Item && !l.is_empty() => format!("{l} ({v})"),
                    _ => v.clone(),
                })
                .collect::<Vec<_>>();
            (!values.is_empty()).then(|| Current { property: p.id.into(), label: p.label.into(), values })
        })
        .collect();
    Ok(ItemNow { statements, current })
}

/// The texts `read` would give the model, without asking it.
pub fn texts(sparql: &Sparql, req: &Request) -> Result<Vec<SourceText>> {
    Ok(sources(sparql, req)?
        .into_iter()
        .map(|s| SourceText { site: s.site, lang: s.lang, title: s.title, url: s.url, text: s.text })
        .collect())
}

/// An article's plain text (TextExtracts: no tables, so no infobox) and its
/// links (from the wikitext).
pub(crate) fn article(sparql: &Sparql, lang: &str, title: &str, max: usize) -> Result<Option<Source>> {
    let r = sparql.mediawiki(
        &wikipedia_api(lang),
        &[
            ("action", "query"),
            ("prop", "extracts|revisions"),
            ("explaintext", "1"),
            ("exsectionformat", "wiki"),
            ("rvprop", "ids|content"),
            ("rvslots", "main"),
            ("redirects", "1"),
            ("titles", title),
        ],
    )?;
    let page = &r["query"]["pages"][0];
    let (Some(text), Some(revid)) = (page["extract"].as_str(), page["revisions"][0]["revid"].as_u64()) else {
        return Ok(None);
    };
    let wikitext = page["revisions"][0]["slots"]["main"]["content"].as_str().unwrap_or("");
    let site = format!("{lang}wiki");
    let title = page["title"].as_str().unwrap_or(title).to_string();
    Ok(Some(Source {
        project: project_item(sparql, &site)?,
        url: permalink(&site, &title, revid),
        site,
        lang: lang.to_string(),
        title,
        revid,
        text: cut(text, max),
        links: wiki_links(wikitext),
    }))
}

/// A Commons page's description: a category's text, a file's description
/// field only (its author and date are the photo's, not the object's). The
/// Wikidata infobox and location boxes are left out.
fn commons_page(sparql: &Sparql, title: &str, file: bool) -> Result<Option<Source>> {
    let r = sparql.mediawiki(
        COMMONS_API,
        &[("action", "query"), ("prop", "revisions"), ("rvprop", "ids|content"), ("rvslots", "main"), ("titles", title)],
    )?;
    let page = &r["query"]["pages"][0];
    let (Some(wikitext), Some(revid)) =
        (page["revisions"][0]["slots"]["main"]["content"].as_str(), page["revisions"][0]["revid"].as_u64())
    else {
        return Ok(None);
    };
    let body = if file { template_param(wikitext, "information", "description").unwrap_or_default() } else { wikitext.to_string() };
    let text = cut(&plain(&body), MAX_COMMONS);
    if text.split_whitespace().count() < 4 {
        return Ok(None);
    }
    let site = "commonswiki".to_string();
    Ok(Some(Source {
        project: project_item(sparql, &site)?,
        url: permalink(&site, title, revid),
        site,
        lang: String::new(),
        title: title.to_string(),
        revid,
        links: wiki_links(&body),
        text,
    }))
}

/// A quote shortened for a message.
pub(crate) fn short(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max).collect::<String>())
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.trim().to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim().to_string()
}

/// Splits `{{…}}` and `[[…]]` aware text: the index of the matching close
/// of the opening at `i`.
fn matching(s: &[u8], i: usize, open: &[u8; 2], close: &[u8; 2]) -> Option<usize> {
    let mut depth = 0;
    let mut j = i;
    while j + 1 < s.len() {
        if &s[j..j + 2] == open {
            depth += 1;
            j += 2;
        } else if &s[j..j + 2] == close {
            depth -= 1;
            j += 2;
            if depth == 0 {
                return Some(j);
            }
        } else {
            j += 1;
        }
    }
    None
}

/// The template's parameters, split at top-level pipes: (name, value) with
/// positional ones numbered from 1.
fn params(inner: &str) -> (String, Vec<(String, String)>) {
    let b = inner.as_bytes();
    let mut parts = Vec::new();
    let (mut start, mut i, mut depth) = (0, 0, 0i32);
    while i < b.len() {
        if i + 1 < b.len() && (&b[i..i + 2] == b"{{" || &b[i..i + 2] == b"[[") {
            depth += 1;
            i += 2;
        } else if i + 1 < b.len() && (&b[i..i + 2] == b"}}" || &b[i..i + 2] == b"]]") {
            depth -= 1;
            i += 2;
        } else {
            if b[i] == b'|' && depth == 0 {
                parts.push(&inner[start..i]);
                start = i + 1;
            }
            i += 1;
        }
    }
    parts.push(&inner[start..]);
    let name = parts[0].trim().to_lowercase().replace('_', " ");
    let mut n = 0;
    let ps = parts[1..]
        .iter()
        .map(|p| match p.split_once('=') {
            Some((k, v)) if !k.contains("{{") && !k.contains("[[") => (k.trim().to_lowercase(), v.trim().to_string()),
            _ => {
                n += 1;
                (n.to_string(), p.trim().to_string())
            }
        })
        .collect();
    (name, ps)
}

/// A parameter of the first template of that name.
fn template_param(wikitext: &str, template: &str, param: &str) -> Option<String> {
    let b = wikitext.as_bytes();
    let mut i = 0;
    while let Some(off) = wikitext[i..].find("{{") {
        let at = i + off;
        let end = matching(b, at, b"{{", b"}}")?;
        let (name, ps) = params(&wikitext[at + 2..end - 2]);
        if name == template {
            return ps.into_iter().find(|(k, _)| k == param).map(|(_, v)| v);
        }
        i = at + 2;
    }
    None
}

/// Wikitext to plain text: language templates ({{en|1=…}}) keep their text,
/// other templates, files, categories, references and comments go; links
/// keep their shown text.
pub fn plain(wikitext: &str) -> String {
    let mut s = wikitext.to_string();
    // Comments and references.
    while let Some(a) = s.find("<!--") {
        let e = s[a..].find("-->").map(|e| a + e + 3).unwrap_or(s.len());
        s.replace_range(a..e, "");
    }
    loop {
        let Some(a) = s.find("<ref") else { break };
        let rest = &s[a..];
        let e = match (rest.find("/>"), rest.find('>')) {
            (Some(sc), Some(gt)) if sc + 1 == gt => a + sc + 2,
            _ => rest.find("</ref>").map(|e| a + e + 6).unwrap_or(s.len()),
        };
        s.replace_range(a..e, " ");
    }
    let mut out = String::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with("{{") {
            let Some(end) = matching(b, i, b"{{", b"}}") else { break };
            let (name, ps) = params(&s[i + 2..end - 2]);
            let is_lang = (2..=3).contains(&name.split('-').next().unwrap_or("").len())
                && name.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if is_lang {
                if let Some((_, v)) = ps.iter().find(|(k, _)| k == "1") {
                    out.push(' ');
                    out.push_str(&plain(v));
                    out.push(' ');
                }
            }
            i = end;
        } else if s[i..].starts_with("[[") {
            let Some(end) = matching(b, i, b"[[", b"]]") else { break };
            let inner = &s[i + 2..end - 2];
            let (target, shown) = inner.split_once('|').unwrap_or((inner, inner));
            // Files and categories go (Commons writes their namespaces in English);
            // an interwiki link keeps its text.
            let ns = target.trim().trim_start_matches(':').split_once(':').map(|(n, _)| n.trim().to_lowercase());
            if !matches!(ns.as_deref(), Some("category" | "file" | "image" | "media")) {
                out.push_str(&plain(shown));
            }
            i = end;
        } else if s[i..].starts_with('[') && s[i..].starts_with("[http") {
            let e = s[i..].find(']').map(|e| i + e).unwrap_or(s.len());
            if let Some((_, t)) = s[i + 1..e].split_once(' ') {
                out.push_str(t);
            }
            i = (e + 1).min(s.len());
        } else if s[i..].starts_with('<') {
            i = s[i..].find('>').map(|e| i + e + 1).unwrap_or(s.len());
        } else {
            let c = s[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    let out = out.replace("'''", "").replace("''", "").replace("&nbsp;", " ");
    out.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Main-namespace links of the wikitext: (normalized shown text, target).
pub fn wiki_links(wikitext: &str) -> Vec<(String, String)> {
    let b = wikitext.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = wikitext[i..].find("[[") {
        let at = i + off;
        let Some(end) = matching(b, at, b"[[", b"]]") else { break };
        let inner = &wikitext[at + 2..end - 2];
        let (target, shown) = inner.split_once('|').unwrap_or((inner, inner));
        let target = target.split('#').next().unwrap_or("").trim();
        if !target.is_empty() && !target.contains(':') && !shown.contains("[[") {
            out.push((normalize(shown), target.to_string()));
        }
        i = at + 2;
    }
    out
}

// ---------------------------------------------------------------------------
// Asking the model

/// A date as the model gives it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct When {
    pub year: i64,
    pub month: Option<u32>,
    pub day: Option<u32>,
    /// day, month, year, decade, century
    pub precision: String,
    pub circa: bool,
}

/// One fact as the model gives it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Raw {
    pub property: String,
    pub value: String,
    pub value_en: Option<String>,
    /// The others, when the text names several for one property (two
    /// architects): split by the model, which reads every language.
    #[serde(default)]
    pub others: Vec<Other>,
    pub time: Option<When>,
    pub quantity: Option<Amount>,
    pub language: Option<String>,
    pub start: Option<When>,
    pub end: Option<When>,
    pub point_in_time: Option<When>,
    pub source: usize,
    pub quote: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Other {
    pub value: String,
    pub value_en: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Amount {
    pub amount: f64,
    pub unit: String,
}

/// The schema's date type, under `$defs/when`.
pub(crate) fn when_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false,
        "required": ["year", "month", "day", "precision", "circa"],
        "properties": {
            "year": { "type": "integer" },
            "month": { "type": ["integer", "null"] },
            "day": { "type": ["integer", "null"] },
            "precision": { "type": "string", "enum": ["day", "month", "year", "decade", "century"] },
            "circa": { "type": "boolean" }
        }
    })
}

/// One fact in the model's answer.
pub(crate) fn fact_schema() -> Value {
    let maybe = |r: &str| json!({ "anyOf": [{ "$ref": r }, { "type": "null" }] });
    json!({
            "type": "object", "additionalProperties": false,
            "required": ["property", "value", "value_en", "others", "time", "quantity", "language", "start", "end", "point_in_time", "source", "quote"],
            "properties": {
                "property": { "type": "string", "enum": PROPS.iter().map(|p| p.id).collect::<Vec<_>>() },
                "value": { "type": "string" },
                "value_en": { "type": ["string", "null"] },
                "others": { "type": "array", "items": {
                    "type": "object", "additionalProperties": false, "required": ["value", "value_en"],
                    "properties": { "value": { "type": "string" }, "value_en": { "type": ["string", "null"] } }
                } },
                "time": maybe("#/$defs/when"),
                "quantity": { "anyOf": [{
                    "type": "object", "additionalProperties": false, "required": ["amount", "unit"],
                    "properties": {
                        "amount": { "type": "number" },
                        "unit": { "type": "string", "enum": UNITS.iter().map(|u| u.0).collect::<Vec<_>>() }
                    }
                }, { "type": "null" }] },
                "language": { "type": ["string", "null"] },
                "start": maybe("#/$defs/when"),
                "end": maybe("#/$defs/when"),
                "point_in_time": maybe("#/$defs/when"),
                "source": { "type": "integer" },
                "quote": { "type": "string" }
            }
    })
}

fn schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["facts"],
        "$defs": { "when": when_schema() },
        "properties": { "facts": { "type": "array", "items": fact_schema() } }
    })
}

/// The property list as the model is told it.
pub(crate) fn property_list() -> String {
    let mut s = String::new();
    for p in PROPS {
        let units = if p.units.is_empty() || p.units == ["1"] { String::new() } else { format!(" (units: {})", p.units.join(", ")) };
        s.push_str(&format!("- {} {}: {}{units}\n", p.id, p.label, p.hint));
    }
    s
}

/// The rules for facts, shared by both readings.
pub(crate) const FACT_RULES: &str = "- Only facts the text states outright about this thing itself. Not about a building that stood there before, \
         another building, the town, or a person mentioned. Do not infer, estimate or complete anything.\n\
         - quote: copy the sentence that states the fact, character for character as it is in the text (at most 300 \
         characters; shorten with … only between copied parts). source: the number of the text it is from.\n\
         - Item values (architect, style, material…): value is the name as the text gives it, in its base form if the \
         language inflects it; value_en is its English name if you know it, else null.\n\
         - Dates go in time; precision is what the text gives (a century: precision century and the century's first \
         year, so the 13th century is 1201). circa is true for 'around', 'about', 'probably' and the like. A \
         construction period (built 1890–1892) is a significant event 'construction' with start and end; inception \
         is then the year it was completed, only if the text says it was completed then. One year in which the text \
         says it was built, completed, erected, set up, unveiled or made is its inception, whatever the wording ('built \
         in 1882', 'Épült: 1936.', '1882-re épült fel', 'erbaut 1905', a statue's 'Felállítás 1983', 'unveiled in \
         1970'). A year is never an elevation, height or other measure.\n\
         - Names: language is the language code of the name (hu, de, en…). A former name gets end (and start when the \
         text says when it began).\n\
         - Owners, operators and occupants get start and end when the text gives them. A significant event gets \
         point_in_time, or start and end.\n\
         - Numbers go in quantity, with one of the units; a count of floors or seats has unit 1. Only a measure the text \
         gives with its unit (\"70 m\", \"12 méter magas\"); a year is never a height, length or area.\n\
         - One person or thing per value. When the text names several for one property (two architects, three \
         materials), value is the first and others holds the rest, each on its own, in its base form; however the \
         language joins them (and, és, -que, と, 、…). others is empty otherwise.\n\
         - Fields that do not apply are null. Give each fact once, from the text that states it best.\n";

fn instructions() -> String {
    format!(
        "You read texts about one thing (a building, monument, place, organisation or object) and extract facts about it \
         for Wikidata. A person checks every fact against its quote before it is saved.\n\nRules:\n{FACT_RULES}\
         - No fact: an empty list.\n\nProperties:\n{}",
        property_list()
    )
}

fn prompt(req: &Request, sources: &[Source]) -> String {
    let mut s = format!("The thing: {}", req.label);
    if let Some(d) = req.description.as_deref().filter(|d| !d.is_empty()) {
        s.push_str(&format!(" ({d})"));
    }
    if !req.classes.is_empty() {
        s.push_str(&format!("; a {}", req.classes.join(", ")));
    }
    s.push('\n');
    for (i, src) in sources.iter().enumerate() {
        s.push_str(&format!("\n=== Text {i}: {} {} ===\n{}\n", src.site, src.title, src.text));
    }
    s
}

/// One structured call to OpenAI: the parsed answer and the model that gave it.
/// The models the key may use (OpenAI's list).
pub fn openai_models(key: &str) -> Result<Vec<String>> {
    let http = reqwest::blocking::Client::builder().user_agent(crate::wikidata::USER_AGENT).timeout(Duration::from_secs(30)).build()?;
    let resp = http.get("https://api.openai.com/v1/models").bearer_auth(key.trim()).send().context("contacting OpenAI")?;
    let status = resp.status();
    let r: Value = resp.json().unwrap_or_default();
    if !status.is_success() {
        bail!("OpenAI answered {status}: {}", r["error"]["message"].as_str().unwrap_or(""));
    }
    let mut ids: Vec<String> = r["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from)).collect();
    ids.sort();
    Ok(ids)
}

/// The stand-in for a model the key no longer has: the newest small one,
/// "gpt-<version>-mini" (gpt-5-mini was withdrawn in December 2026; gpt-5.4-mini
/// then came after it).
pub fn fallback_model(models: &[String]) -> Option<String> {
    let version = |id: &str| -> Option<Vec<u32>> {
        let v = id.strip_prefix("gpt-")?.strip_suffix("-mini")?;
        v.split('.').map(|x| x.parse().ok()).collect()
    };
    models.iter().filter_map(|m| Some((version(m)?, m))).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, m)| m.clone())
}

/// Asks the model for a JSON answer to the schema; returns it and the model
/// that answered. A model the key no longer has (withdrawn) is replaced by
/// `fallback_model` once.
pub(crate) fn openai(key: &str, model: &str, system: &str, user: &str, name: &str, schema: Value) -> Result<(Value, String)> {
    match openai_once(key, model, system, user, name, schema.clone()) {
        Err(e) if e.to_string().starts_with(NO_MODEL) => {
            let Some(other) = openai_models(key).ok().and_then(|m| fallback_model(&m)).filter(|m| m != model) else { return Err(e) };
            openai_once(key, &other, system, user, name, schema)
        }
        r => r,
    }
}

const NO_MODEL: &str = "OpenAI does not offer the model";

fn openai_once(key: &str, model: &str, system: &str, user: &str, name: &str, schema: Value) -> Result<(Value, String)> {
    let body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ],
        "response_format": { "type": "json_schema", "json_schema": { "name": name, "strict": true, "schema": schema } }
    });
    let http = reqwest::blocking::Client::builder()
        .user_agent(crate::wikidata::USER_AGENT)
        .timeout(Duration::from_secs(600))
        .build()?;
    let resp = http.post(OPENAI).bearer_auth(key.trim()).json(&body).send().context("contacting OpenAI")?;
    let status = resp.status();
    let r: Value = resp.json().unwrap_or_default();
    if !status.is_success() {
        let msg = r["error"]["message"].as_str().unwrap_or("");
        match status.as_u16() {
            401 => bail!("OpenAI did not accept the key: {msg}"),
            404 => bail!("{NO_MODEL} {model} to this key: {msg}"),
            400 if msg.contains("deprecated") || msg.contains("does not exist") => bail!("{NO_MODEL} {model} to this key: {msg}"),
            429 => bail!("OpenAI's limit for this key is reached: {msg}"),
            _ => bail!("OpenAI answered {status}: {msg}"),
        }
    }
    let msg = &r["choices"][0]["message"];
    if let Some(refusal) = msg["refusal"].as_str() {
        bail!("The model declined: {refusal}");
    }
    let content = msg["content"].as_str().context("no answer from the model")?;
    let parsed: Value = serde_json::from_str(content).context("the model's answer is not JSON")?;
    Ok((parsed, r["model"].as_str().unwrap_or(model).to_string()))
}

/// Asks the model; returns its facts and the model that answered.
pub fn ask(key: &str, model: &str, req: &Request, sources: &[Source]) -> Result<(Vec<Raw>, String)> {
    let (parsed, model) = openai(key, model, &instructions(), &prompt(req, sources), "facts", schema())?;
    let facts = serde_json::from_value(parsed["facts"].clone()).context("the model's answer has the wrong shape")?;
    Ok((facts, model))
}

// ---------------------------------------------------------------------------
// Checking

/// A candidate item for an item value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cand {
    pub qid: String,
    pub label: String,
    pub description: String,
    /// The quote links this item in the article.
    #[serde(default)]
    pub linked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Qualifier {
    pub property: String,
    pub datavalue: Value,
    pub display: String,
}

/// A fact checked against its source and Wikidata, as shown to the mapper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    pub property: String,
    pub label: String,
    pub kind: Kind,
    /// As the text has it.
    pub value: String,
    /// The value for anything but items.
    pub datavalue: Option<Value>,
    pub display: String,
    /// Compared with Wikidata's values; items compare by Q-id.
    pub key: Option<String>,
    /// For items: linked one first, then search results.
    pub candidates: Vec<Cand>,
    pub qualifiers: Vec<Qualifier>,
    pub source: usize,
    pub quote: String,
    /// Wikidata's values for the property (keys and Q-ids).
    pub existing: Vec<String>,
    /// Wikidata's values for the property, readable.
    pub existing_display: Vec<String>,
    pub single: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dropped {
    pub property: String,
    pub value: String,
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Found {
    pub sources: Vec<Source>,
    pub facts: Vec<Fact>,
    pub dropped: Vec<Dropped>,
    pub model: String,
}

/// The quote is in the text: word for word, ignoring case, accents and
/// punctuation; parts cut with … each in order.
pub fn quote_in(quote: &str, text: &str) -> bool {
    let t = normalize(text);
    let mut from = 0;
    let parts: Vec<String> = quote.split(['…']).flat_map(|p| p.split("...")).map(normalize).filter(|p| !p.is_empty()).collect();
    // Three words at least, so a bare "1936" proves nothing; two when they stand
    // in the text exactly as quoted: Commons descriptions are terse ("Épült:
    // 1936.", Pasaréti út 7, 12 December).
    let words = parts.iter().map(|p| p.split(' ').count()).sum::<usize>();
    if parts.is_empty() || words < 2 || (words == 2 && !text.contains(quote.trim())) {
        return false;
    }
    for p in parts {
        match t[from..].find(&p) {
            Some(i) => from += i + p.len(),
            None => return false,
        }
    }
    true
}

fn precision_of(w: &When) -> u8 {
    match w.precision.as_str() {
        "day" if w.month.is_some() && w.day.is_some() => 11,
        "day" | "month" if w.month.is_some() => 10,
        "decade" => 8,
        "century" => 7,
        _ => 9,
    }
}

/// Wikidata's time value. Dates before 1583 are Julian, as Wikidata asks.
pub fn time_value(w: &When) -> Value {
    let prec = precision_of(w);
    let (m, d) = match prec {
        11 => (w.month.unwrap_or(0), w.day.unwrap_or(0)),
        10 => (w.month.unwrap_or(0), 0),
        _ => (0, 0),
    };
    let year = match prec {
        8 => w.year - w.year.rem_euclid(10),
        _ => w.year,
    };
    let sign = if year < 0 { "-" } else { "+" };
    let model = if year < 1583 { "Q1985786" } else { "Q1985727" };
    json!({ "value": { "time": format!("{sign}{:04}-{m:02}-{d:02}T00:00:00Z", year.abs()), "timezone": 0, "before": 0, "after": 0,
        "precision": prec, "calendarmodel": format!("http://www.wikidata.org/entity/{model}") }, "type": "time" })
}

fn century(year: i64) -> i64 {
    (year - 1).div_euclid(100) + 1
}

/// The keys of a time: its year, decade and century as far as its precision
/// goes; a fact matches Wikidata when its own key is among them.
fn time_keys(year: i64, prec: u8) -> Vec<String> {
    let mut k = vec![format!("c:{}", century(year))];
    if prec >= 8 {
        k.push(format!("d:{}", year - year.rem_euclid(10)));
    }
    if prec >= 9 {
        k.push(format!("y:{year}"));
    }
    k
}

fn time_key(year: i64, prec: u8) -> String {
    time_keys(year, prec).pop().unwrap()
}

pub fn show_time(w: &When) -> String {
    let p = precision_of(w);
    let mut s = match p {
        11 => format!("{}-{:02}-{:02}", w.year, w.month.unwrap_or(0), w.day.unwrap_or(0)),
        10 => format!("{}-{:02}", w.year, w.month.unwrap_or(0)),
        8 => format!("{}s", w.year - w.year.rem_euclid(10)),
        7 => format!("{}. century", century(w.year)),
        _ => w.year.to_string(),
    };
    if w.circa {
        s = format!("c. {s}");
    }
    s
}

fn amount_str(a: f64) -> String {
    let s = format!("{a}");
    if a >= 0.0 {
        format!("+{s}")
    } else {
        s
    }
}

/// Wikidata's values of an item, by property: keys for comparing, and readable.
fn existing_values(claims: &Value) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let mut out: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for p in PROPS {
        for st in claims[p.id].as_array().into_iter().flatten() {
            if st["rank"] == "deprecated" {
                continue;
            }
            let v = &st["mainsnak"]["datavalue"]["value"];
            let e = out.entry(p.id.to_string()).or_default();
            match p.kind {
                Kind::Item => {
                    if let Some(q) = v["id"].as_str() {
                        e.0.push(q.to_string());
                        e.1.push(q.to_string());
                    }
                }
                Kind::Time => {
                    let (Some(t), Some(prec)) = (v["time"].as_str(), v["precision"].as_u64()) else { continue };
                    let neg = t.starts_with('-');
                    let Some(y) = t[1..].split('-').next().and_then(|y| y.parse::<i64>().ok()) else { continue };
                    let y = if neg { -y } else { y };
                    e.0.extend(time_keys(y, prec as u8));
                    e.1.push(if prec >= 9 { t[1..11.min(t.len())].trim_end_matches("-00").to_string() } else { format!("{y} (precision {prec})") });
                }
                Kind::Quantity => {
                    if let Some(a) = v["amount"].as_str().and_then(|a| a.parse::<f64>().ok()) {
                        e.0.push(format!("q:{a}"));
                        e.1.push(a.to_string());
                    }
                }
                Kind::Text => {
                    if let Some(t) = v["text"].as_str() {
                        e.0.push(format!("s:{}", normalize(t)));
                        e.1.push(t.to_string());
                    }
                }
            }
        }
    }
    out
}

/// Main-namespace page titles to their items, through redirects.
pub(crate) fn titles_to_items(sparql: &Sparql, lang: &str, titles: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for chunk in titles.chunks(50) {
        let joined = chunk.join("|");
        let Ok(r) = sparql.mediawiki(
            &wikipedia_api(lang),
            &[("action", "query"), ("prop", "pageprops"), ("ppprop", "wikibase_item"), ("redirects", "1"), ("titles", joined.as_str())],
        ) else {
            continue;
        };
        let mut to: BTreeMap<String, String> = BTreeMap::new();
        for key in ["normalized", "redirects"] {
            for n in r["query"][key].as_array().into_iter().flatten() {
                if let (Some(f), Some(t)) = (n["from"].as_str(), n["to"].as_str()) {
                    to.insert(f.to_string(), t.to_string());
                }
            }
        }
        let items: BTreeMap<&str, &str> = r["query"]["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p["title"].as_str()?, p["pageprops"]["wikibase_item"].as_str()?)))
            .collect();
        for t in chunk {
            let mut cur = t.clone();
            for _ in 0..3 {
                match to.get(&cur) {
                    Some(n) => cur = n.clone(),
                    None => break,
                }
            }
            if let Some(q) = items.get(cur.as_str()) {
                out.insert(t.clone(), q.to_string());
            }
        }
    }
    out
}

/// The link in the quote that stands for the value: its shown text in the
/// quote by whole words (inflected forms add to a word's end), and the value
/// itself, or the value within it ("gótikus" for [[Gótika|gótikus stílus]]).
/// A link on a part of the value names something else: "Jézus" in "Jézus
/// Szíve-templom", "Salgótarján" in "Salgótarjáni Kőszénbánya", "2015" in
/// "renovated 2013–2015".
pub fn link_for(value: &str, quote: &str, links: &[(String, String)]) -> Option<String> {
    use crate::text::{word_similarity, words_in};
    let q = normalize(quote);
    let v = normalize(value);
    if v.is_empty() {
        return None;
    }
    let vw = v.split(' ').count();
    links
        .iter()
        .filter(|(shown, _)| !shown.is_empty() && words_in(shown, &q))
        .filter_map(|(shown, target)| {
            let t = normalize(target);
            let score = [shown.as_str(), t.as_str()]
                .iter()
                .map(|s| {
                    let sw = s.split(' ').count();
                    if *s == v {
                        1.0
                    } else if words_in(&v, s) {
                        0.9
                    } else if sw >= 2 && 2 * sw >= vw && words_in(s, &v) {
                        0.85
                    } else {
                        word_similarity(s, &v)
                    }
                })
                .fold(0.0, f64::max);
            (score >= 0.85).then_some((score, target))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, t)| t.clone())
}

pub(crate) fn search(sparql: &Sparql, text: &str, lang: &str) -> Vec<Cand> {
    let lang = if lang.is_empty() { "en" } else { lang };
    let Ok(r) = sparql.mediawiki(
        WIKIDATA_API,
        &[("action", "wbsearchentities"), ("search", text), ("language", lang), ("uselang", lang), ("type", "item"), ("limit", "5")],
    ) else {
        return Vec::new();
    };
    r["search"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Cand {
                qid: s["id"].as_str()?.to_string(),
                label: s["label"].as_str().unwrap_or("").to_string(),
                description: s["description"].as_str().unwrap_or("").to_string(),
                linked: false,
            })
        })
        .collect()
}

/// Labels and descriptions of items, in the language or English.
pub(crate) fn labels(sparql: &Sparql, qids: &[String], lang: &str) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    let langs = format!("{lang}|en");
    for chunk in qids.chunks(50) {
        let ids = chunk.join("|");
        let Ok(r) = sparql.mediawiki(
            WIKIDATA_API,
            &[("action", "wbgetentities"), ("ids", ids.as_str()), ("props", "labels|descriptions"), ("languages", langs.as_str()), ("languagefallback", "1")],
        ) else {
            continue;
        };
        for q in chunk {
            let e = &r["entities"][q];
            let pick = |k: &str| e[k][lang]["value"].as_str().or(e[k]["en"]["value"].as_str()).unwrap_or("").to_string();
            out.insert(q.clone(), (pick("labels"), pick("descriptions")));
        }
    }
    out
}

/// One raw fact made a Fact, or why not.
pub(crate) fn shape(raw: &Raw, sources: &[Source]) -> Result<Fact, String> {
    let p = prop(&raw.property).ok_or("not a property the app reads")?;
    let src = sources.get(raw.source).ok_or("no such text")?;
    if !quote_in(&raw.quote, &src.text) {
        return Err(format!("its quote “{}” is not in {}", crate::facts::short(&raw.quote, 120), src.title));
    }
    let (datavalue, display, key) = match p.kind {
        Kind::Item => {
            if raw.value.trim().is_empty() {
                return Err("no value".into());
            }
            (None, raw.value.trim().to_string(), None)
        }
        Kind::Time => {
            // A date the model named but did not fill in: its year, when the quote has it.
            let rescued = raw.time.is_none().then(|| year_in(&raw.value, &raw.quote)).flatten();
            let w = raw.time.as_ref().or(rescued.as_ref()).ok_or("no date")?;
            if w.year == 0 || w.year > 2100 {
                return Err("not a year".into());
            }
            let v = time_value(w);
            let prec = v["value"]["precision"].as_u64().unwrap_or(9) as u8;
            (Some(v), show_time(w), Some(time_key(w.year, prec)))
        }
        Kind::Quantity => {
            let a = raw.quantity.as_ref().ok_or("no number")?;
            if !a.amount.is_finite() || a.amount <= 0.0 {
                return Err("not a number".into());
            }
            if !p.units.contains(&a.unit.as_str()) {
                return Err(format!("unit {} does not fit {}", a.unit, p.label));
            }
            if !stated_with_unit(&raw.quote, a.amount, &a.unit) {
                return Err(format!("its quote does not give {} with its unit", a.amount));
            }
            let (_, q, shown) = UNITS.iter().find(|u| u.0 == a.unit).unwrap();
            let unit = if q.is_empty() { "1".to_string() } else { format!("http://www.wikidata.org/entity/{q}") };
            let v = json!({ "value": { "amount": amount_str(a.amount), "unit": unit }, "type": "quantity" });
            (Some(v), format!("{} {shown}", a.amount).trim().to_string(), Some(format!("q:{}", a.amount)))
        }
        Kind::Text => {
            let t = raw.value.trim();
            let lang = raw.language.as_deref().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(&src.lang);
            if t.is_empty() || lang.is_empty() {
                return Err("no text or language".into());
            }
            let v = json!({ "value": { "text": t, "language": lang }, "type": "monolingualtext" });
            (Some(v), format!("{t} ({lang})"), Some(format!("s:{}", normalize(t))))
        }
    };
    let mut qualifiers = Vec::new();
    if let Some(w) = raw.time.as_ref().filter(|w| w.circa) {
        qualifiers.push(Qualifier {
            property: "P1480".into(),
            datavalue: json!({ "value": { "entity-type": "item", "numeric-id": 5727902, "id": "Q5727902" }, "type": "wikibase-entityid" }),
            display: format!("circa ({})", show_time(w)),
        });
    }
    let mut when = |pid: &str, w: &Option<When>, what: &str| {
        if let Some(w) = w {
            qualifiers.push(Qualifier { property: pid.into(), datavalue: time_value(w), display: format!("{what} {}", show_time(w)) });
        }
    };
    if p.period || p.id == "P793" {
        when("P580", &raw.start, "from");
        when("P582", &raw.end, "until");
    }
    if p.id == "P793" {
        when("P585", &raw.point_in_time, "in");
    }
    Ok(Fact {
        property: p.id.into(),
        label: p.label.into(),
        kind: p.kind,
        value: raw.value.trim().to_string(),
        datavalue,
        display,
        key,
        candidates: Vec::new(),
        qualifiers,
        source: raw.source,
        quote: raw.quote.trim().to_string(),
        existing: Vec::new(),
        existing_display: Vec::new(),
        single: p.single,
    })
}

/// Checks the model's facts: quotes in their texts, values of the right
/// kind, items found, Wikidata's own values beside them.
pub fn check(sparql: &Sparql, req: &Request, sources: &[Source], raws: &[Raw]) -> Result<(Vec<Fact>, Vec<Dropped>)> {
    let lang = req.langs.first().cloned().unwrap_or_else(|| "en".into());
    // A name or address in a Commons text, which has no language of its own: the area's language.
    let raws: Vec<Raw> = raws
        .iter()
        .map(|r| {
            let commons = sources.get(r.source).is_some_and(|s| s.lang.is_empty());
            let text = prop(&r.property).is_some_and(|p| p.kind == Kind::Text);
            if commons && text && r.language.as_deref().is_none_or(|l| l.trim().is_empty()) {
                Raw { language: Some(lang.clone()), ..r.clone() }
            } else {
                r.clone()
            }
        })
        .collect();
    // Not a value: the thing's own name (Üvegfúvók's material "Üvegfúvók"), or
    // one the text itself doubts ("rézlemez?"). The same fact from two texts is one.
    let own = normalize(&req.label);
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut doubted = Vec::new();
    let raws: Vec<Raw> = raws
        .into_iter()
        .filter(|r| {
            let item = prop(&r.property).is_some_and(|p| p.kind == Kind::Item);
            let v = r.value.trim();
            if item && (normalize(v) == own || v.ends_with('?')) {
                doubted.push(Dropped {
                    property: r.property.clone(),
                    value: r.value.clone(),
                    why: if v.ends_with('?') { "the text itself doubts it".into() } else { "the thing's own name".into() },
                });
                return false;
            }
            let key = (r.property.clone(), normalize(v));
            item.then(|| seen.insert(key)).unwrap_or(true)
        })
        .collect();
    let (mut facts, mut dropped) = checked_facts(sparql, sources, &raws, Some(&req.qid));
    dropped.extend(doubted);
    // Wikidata's own values.
    let r = sparql.with_max_age(Duration::ZERO).mediawiki(
        WIKIDATA_API,
        &[("action", "wbgetentities"), ("ids", req.qid.as_str()), ("props", "claims")],
    )?;
    let existing = existing_values(&r["entities"][req.qid.as_str()]["claims"]);
    let mut need: BTreeSet<String> = BTreeSet::new();
    for f in &facts {
        need.extend(f.candidates.iter().filter(|c| c.label.is_empty()).map(|c| c.qid.clone()));
        if f.kind == Kind::Item {
            need.extend(existing.get(&f.property).map(|e| e.0.clone()).unwrap_or_default());
        }
    }
    let names = labels(sparql, &need.into_iter().collect::<Vec<_>>(), &lang);
    for f in &mut facts {
        for c in f.candidates.iter_mut().filter(|c| c.label.is_empty()) {
            if let Some((l, d)) = names.get(&c.qid) {
                c.label = l.clone();
                c.description = d.clone();
            }
        }
        if let Some((keys, shown)) = existing.get(&f.property) {
            // A value naming one the item has: that one first ("Imre Varga" is its Varga Imre, Q558415, not Q57305678).
            if f.kind == Kind::Item {
                let had = keys.iter().find(|q| names.get(*q).is_some_and(|(l, _)| crate::text::word_similarity(l, &f.value) >= 0.9));
                if let Some(q) = had {
                    let (l, d) = names.get(q).cloned().unwrap_or_default();
                    f.candidates.retain(|c| &c.qid != q);
                    f.candidates.insert(0, Cand { qid: q.clone(), label: l, description: d, linked: false });
                }
            }
            f.existing = keys.clone();
            f.existing_display = shown
                .iter()
                .map(|s| match names.get(s) {
                    Some((l, _)) if f.kind == Kind::Item && !l.is_empty() => format!("{l} ({s})"),
                    _ => s.clone(),
                })
                .collect();
        }
    }
    Ok((facts, dropped))
}

/// The year of a date the model named but did not fill in (1000–2100): the
/// one the value names, when its quote names it too (inception "1912" with no
/// date, Hűvösvölgyi út 85, 12 December), or the quote's only one.
pub(crate) fn year_in(value: &str, quote: &str) -> Option<When> {
    let years = |s: &str| -> Vec<i64> {
        s.split(|c: char| !c.is_ascii_digit()).filter(|w| w.len() == 4).filter_map(|w| w.parse().ok()).filter(|y| (1000..=2100).contains(y)).collect()
    };
    let in_quote = years(quote);
    let in_value = years(value);
    // The value's year, or, when the value names none (the model put the
    // thing's name there: Üvegfúvók, "Felállítás 1983"), the quote's only year.
    let y = match (in_value.as_slice(), in_quote.as_slice()) {
        ([y], _) if in_quote.contains(y) => *y,
        ([], [y]) => *y,
        _ => return None,
    };
    Some(When { year: y, month: None, day: None, precision: "year".into(), circa: false })
}

/// Words a unit is written with after its number (normalized, as a word's start).
fn unit_words(unit: &str) -> &'static [&'static str] {
    match unit {
        "m" => &["m", "meter", "metre", "meteres", "mes"],
        "km" => &["km", "kilometer", "kilometre"],
        "m2" => &["m2", "m²", "negyzetmeter", "square met", "nm", "qm", "quadratmeter"],
        "ha" => &["ha", "hektar", "hectare"],
        "km2" => &["km2", "km²", "negyzetkilometer", "square kilomet", "quadratkilometer"],
        _ => &[],
    }
}

/// The quote gives the amount as a number, followed by its unit when it has
/// one: "Építés éve: 1912." is no height of 1912 m (Hűvösvölgyi út 85, 12 December).
pub fn stated_with_unit(quote: &str, amount: f64, unit: &str) -> bool {
    let chars: Vec<char> = quote.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || (i > 0 && chars[i - 1].is_ascii_digit()) {
            i += 1;
            continue;
        }
        // A number: digits, with decimal commas or points and thin or plain spaces between groups.
        let mut j = i;
        while j < chars.len()
            && (chars[j].is_ascii_digit()
                || (matches!(chars[j], ',' | '.' | ' ' | '\u{a0}' | '\u{202f}') && chars.get(j + 1).is_some_and(|c| c.is_ascii_digit())))
        {
            j += 1;
        }
        let text: String = chars[i..j].iter().filter(|c| !c.is_whitespace() && **c != '\u{a0}' && **c != '\u{202f}').collect();
        let readings = [text.replace(',', "."), text.replace([',', '.'], ""), text.replace(',', "")];
        let same = readings.iter().filter_map(|r| r.parse::<f64>().ok()).any(|v| (v - amount).abs() < 1e-6 * amount.max(1.0));
        if same {
            let words = unit_words(unit);
            if words.is_empty() {
                return true;
            }
            let after: String = chars[j..].iter().take(30).collect::<String>().to_lowercase();
            let after = after.trim_start_matches(|c: char| c.is_whitespace() || c == '-' || c == '\u{a0}');
            // "m²" before normalizing (it drops the ²), then the words.
            if words.iter().any(|w| w.contains('²') && after.starts_with(w)) {
                return true;
            }
            let n = normalize(after);
            if words.iter().any(|w| n == *w || n.starts_with(&format!("{w} ")) || (w.len() > 2 && n.starts_with(w))) {
                return true;
            }
        }
        i = j.max(i + 1);
    }
    false
}

/// Several named for one property: one fact each, with the same sentence.
/// The model splits them; no list of "and" in every language could
/// (Janszky Béla és Szivessy Tibor, Hűvösvölgyi út 85, 12 December).
pub(crate) fn one_per_value(raws: &[Raw]) -> Vec<Raw> {
    raws.iter()
        .flat_map(|r| {
            let first = Raw { others: vec![], ..r.clone() };
            // Only people and things: a corner address ("Úttörők útja és Rákóczi út sarok") is one text.
            if prop(&r.property).is_none_or(|p| p.kind != Kind::Item) {
                return vec![first];
            }
            std::iter::once(first).chain(
                r.others
                    .iter()
                    .filter(|o| !o.value.trim().is_empty())
                    .map(|o| Raw { value: o.value.trim().to_string(), value_en: o.value_en.clone(), others: vec![], ..r.clone() }),
            )
            .collect()
        })
        .collect()
}

/// The model's facts shaped and checked against their texts, item values
/// with their candidates (the article's link first, then searches; never
/// `exclude`, the item itself). Labels of linked candidates are filled by the caller.
pub(crate) fn checked_facts(sparql: &Sparql, sources: &[Source], raws: &[Raw], exclude: Option<&str>) -> (Vec<Fact>, Vec<Dropped>) {
    let mut facts = Vec::new();
    let mut dropped = Vec::new();
    let raws = one_per_value(raws);
    let raws = raws.as_slice();
    for raw in raws {
        match shape(raw, sources) {
            Ok(f) => facts.push(f),
            Err(why) => dropped.push(Dropped { property: raw.property.clone(), value: raw.value.clone(), why }),
        }
    }
    // Item values: the article's link in the quote first.
    let mut wanted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut link_of: Vec<Option<String>> = Vec::new();
    for f in &facts {
        let src = &sources[f.source];
        let l = (f.kind == Kind::Item && src.site != "commonswiki")
            .then(|| link_for(&f.value, &f.quote, &src.links))
            .flatten();
        if let Some(t) = &l {
            wanted.entry(src.lang.clone()).or_default().insert(t.clone());
        }
        link_of.push(l);
    }
    let mut linked: BTreeMap<(String, String), String> = BTreeMap::new();
    for (lang, titles) in &wanted {
        for (t, q) in titles_to_items(sparql, lang, &titles.iter().cloned().collect::<Vec<_>>()) {
            linked.insert((lang.clone(), t), q);
        }
    }
    let mut raw_en: BTreeMap<(String, usize), Option<String>> = BTreeMap::new();
    for r in raws {
        raw_en.insert((r.value.trim().to_string(), r.source), r.value_en.clone());
    }
    for (f, l) in facts.iter_mut().zip(&link_of) {
        if f.kind != Kind::Item {
            continue;
        }
        let src_lang = sources[f.source].lang.clone();
        let mut c = Vec::new();
        if let Some(q) = l.as_ref().and_then(|t| linked.get(&(src_lang.clone(), t.clone()))) {
            c.push(Cand { qid: q.clone(), label: String::new(), description: String::new(), linked: true });
        }
        c.extend(search(sparql, &f.value, &src_lang));
        if let Some(Some(en)) = raw_en.get(&(f.value.clone(), f.source)) {
            if normalize(en) != normalize(&f.value) {
                c.extend(search(sparql, en, "en"));
            }
        }
        let mut seen = BTreeSet::new();
        c.retain(|x| Some(x.qid.as_str()) != exclude && seen.insert(x.qid.clone()));
        c.truncate(8);
        f.candidates = c;
    }
    (facts, dropped)
}

/// Reads the item's texts, asks the model and checks its answer.
pub fn read(sparql: &Sparql, key: &str, model: &str, req: &Request, note: &dyn Fn(String)) -> Result<Found> {
    note("Fetching the articles…".into());
    let sources = sources(sparql, req)?;
    if sources.is_empty() {
        bail!("The item has no article or Commons description to read.");
    }
    note(format!("Reading {} text{} with {model}…", sources.len(), if sources.len() == 1 { "" } else { "s" }));
    let (raws, model) = ask(key, model, req, &sources)?;
    note("Checking the facts against the texts and Wikidata…".into());
    let (facts, dropped) = check(sparql, req, &sources, &raws)?;
    Ok(Found { sources, facts, dropped, model })
}

// ---------------------------------------------------------------------------
// Writing

/// A fact the mapper ticked; for an item value, the item picked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chosen {
    pub fact: Fact,
    pub qid: Option<String>,
}

fn day_value(today: (i64, u32, u32)) -> Value {
    time_value(&When { year: today.0, month: Some(today.1), day: Some(today.2), precision: "day".into(), circa: false })
}

fn snak(p: &str, datavalue: Value) -> Value {
    json!({ "snaktype": "value", "property": p, "datavalue": datavalue })
}

fn item_dv(q: &str) -> Result<Value> {
    let n: u64 = q.strip_prefix('Q').and_then(|n| n.parse().ok()).with_context(|| format!("not an item: {q}"))?;
    Ok(json!({ "value": { "entity-type": "item", "numeric-id": n, "id": q }, "type": "wikibase-entityid" }))
}

/// Imported from the text's project (P143), its revision (P4656), read today (P813).
pub fn reference(src: &Source, today: (i64, u32, u32)) -> Result<Value> {
    Ok(json!({
        "snaks": {
            "P143": [snak("P143", item_dv(&src.project)?)],
            "P4656": [snak("P4656", json!({ "value": src.url, "type": "string" }))],
            "P813": [snak("P813", day_value(today))]
        },
        "snaks-order": ["P143", "P4656", "P813"]
    }))
}

/// The statements to add, each referenced as imported from its project, its
/// revision and the day.
pub fn statements(chosen: &[Chosen], sources: &[Source], today: (i64, u32, u32)) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for c in chosen {
        let f = &c.fact;
        let p = prop(&f.property).with_context(|| format!("{} is not read from text", f.property))?;
        let src = sources.get(f.source).context("the fact's text is gone")?;
        let dv = match p.kind {
            Kind::Item => item_dv(c.qid.as_deref().with_context(|| format!("pick the item for {}", f.value))?)?,
            _ => f.datavalue.clone().context("no value")?,
        };
        let mut st = json!({ "mainsnak": snak(&f.property, dv), "type": "statement", "rank": "normal" });
        if !f.qualifiers.is_empty() {
            let mut q = serde_json::Map::new();
            let mut order = Vec::new();
            for x in &f.qualifiers {
                if !order.contains(&x.property) {
                    order.push(x.property.clone());
                }
                q.entry(x.property.clone()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(snak(&x.property, x.datavalue.clone()));
            }
            st["qualifiers"] = q.into();
            st["qualifiers-order"] = json!(order);
        }
        st["references"] = json!([reference(src, today)?]);
        out.push(st);
    }
    Ok(out)
}

/// The edit summary: the texts the statements come from, and how they were found.
pub fn summary(chosen: &[Chosen], sources: &[Source], model: &str) -> String {
    let used: BTreeSet<usize> = chosen.iter().map(|c| c.fact.source).collect();
    let pages: Vec<String> = used
        .iter()
        .filter_map(|i| sources.get(*i))
        .map(|s| match s.site.as_str() {
            "commonswiki" => format!("[[c:{}]]", s.title),
            _ => format!("[[:{}:{}]]", s.lang, s.title),
        })
        .collect();
    let n = chosen.len();
    let s = format!(
        "{n} statement{} from {}, proposed by an AI model ({model}) and checked one by one against the quoted text, with Basilical Map Enricher",
        if n == 1 { "" } else { "s" },
        pages.join(", ")
    );
    s.chars().take(480).collect()
}

/// Today's date (UTC).
pub fn today() -> (i64, u32, u32) {
    let days = (crate::now_secs() / 86_400) as i64;
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOWER: &str = "Az 58 méter magas soproni Tűztorony a város jelképe. A Fő téren áll. A 13. században építették, majd \
        évszázadokon át szolgálta a várost.\nEredetileg várostorony volt: alsó, szögletes részét 1290 és 1340 között gótikus \
        stílusban építették valószínűleg római kaputoronyra. Írásban először 1409-ben említették.";
    const TOWER_WIKI: &str = "Az 58 méter magas [[sopron]]i '''[[Tűztorony]]''' a város jelképe. Eredetileg várostorony volt: \
        alsó, szögletes részét [[1290]] és [[1340]] között [[Gótika|gótikus stílus]]ban építették.<ref>[http://x.hu Kép]</ref>";

    fn src() -> Vec<Source> {
        vec![Source {
            site: "huwiki".into(),
            project: "Q53464".into(),
            lang: "hu".into(),
            title: "Tűztorony (Sopron)".into(),
            revid: 28715194,
            url: permalink("huwiki", "Tűztorony (Sopron)", 28715194),
            text: TOWER.into(),
            links: wiki_links(TOWER_WIKI),
        }]
    }

    fn raw(property: &str, value: &str, quote: &str) -> Raw {
        Raw {
            property: property.into(),
            value: value.into(),
            value_en: None,
            others: vec![],
            time: None,
            quantity: None,
            language: None,
            start: None,
            end: None,
            point_in_time: None,
            source: 0,
            quote: quote.into(),
        }
    }

    #[test]
    fn a_quote_must_be_in_the_text() {
        assert!(quote_in("Írásban először 1409-ben említették.", TOWER));
        // Case, punctuation and cut parts do not matter.
        assert!(quote_in("az 58 méter magas soproni tűztorony … a Fő téren áll", TOWER));
        // A word changed is not the text.
        assert!(!quote_in("Írásban először 1410-ben említették.", TOWER));
        // Too short to say anything.
        assert!(!quote_in("1409", TOWER));
    }

    #[test]
    fn a_made_up_quote_is_dropped() {
        let mut r = raw("P84", "Ybl Miklós", "A tornyot Ybl Miklós tervezte.");
        r.source = 0;
        let e = shape(&r, &src()).unwrap_err();
        assert!(e.contains("not in"), "{e}");
        assert!(shape(&raw("P9999", "x", "A Fő téren áll."), &src()).is_err());
    }

    #[test]
    fn a_short_quote_counts_when_it_stands_as_written() {
        let text = "Egy emeletes lakóház. Építész: Molnár Farkas. Épült: 1936.";
        assert!(quote_in("Épült: 1936.", text));
        assert!(!quote_in("1936", text));
        assert!(!quote_in("epult 1936", text));
        assert!(quote_in("Építész: Molnár Farkas.", text));
    }

    #[test]
    fn a_year_named_without_a_date_is_taken_from_its_quote() {
        assert_eq!(year_in("1912", "Építés éve: 1912.").map(|w| w.year), Some(1912));
        assert!(year_in("1912", "Építés éve: 1913.").is_none());
        assert!(year_in("1890–1892", "1890 és 1892 között").is_none());
        // No year in the value: the quote's only one (Üvegfúvók, "Felállítás 1983").
        assert_eq!(year_in("Üvegfúvók", "Üvegfúvók(Felállítás 1983, id. Kalló Viktor)").map(|w| w.year), Some(1983));
        assert!(year_in("Üvegfúvók", "1983 és 1985 között").is_none());
        let mut r = raw("P571", "1936", "Épült: 1936.");
        r.time = None;
        let text = Source { text: "Épült: 1936.".into(), ..src().remove(0) };
        assert_eq!(shape(&r, &[text]).unwrap().key.as_deref(), Some("y:1936"));
    }

    #[test]
    fn a_measure_needs_its_unit_in_the_quote() {
        // Hűvösvölgyi út 85: the year it was built is no height.
        assert!(!stated_with_unit("Építés éve: 1912.", 1912.0, "m"));
        assert!(stated_with_unit("A torony 70 m magas.", 70.0, "m"));
        assert!(stated_with_unit("magassága 12,5 méter", 12.5, "m"));
        assert!(stated_with_unit("alapterülete 1 200 m²", 1200.0, "m2"));
        assert!(stated_with_unit("21 emeletes", 21.0, "1"));
        assert!(!stated_with_unit("1974-ben adták át", 1974.0, "m"));
    }

    #[test]
    fn several_names_are_several_facts() {
        let mut r = raw("P84", "Janszky Béla", "Tervezte Janszky Béla és Szivessy Tibor.");
        r.others = vec![Other { value: "Szivessy Tibor".into(), value_en: None }];
        let split = one_per_value(&[r]);
        let values: Vec<&str> = split.iter().map(|x| x.value.as_str()).collect();
        assert_eq!(values, ["Janszky Béla", "Szivessy Tibor"]);
        assert!(split.iter().all(|x| x.quote == "Tervezte Janszky Béla és Szivessy Tibor." && x.others.is_empty()));
        // A text value stays whole: a corner is one address.
        let mut a = raw("P6375", "Úttörők útja", "Úttörők útja és Rákóczi út sarok");
        a.others = vec![Other { value: "Rákóczi út sarok".into(), value_en: None }];
        assert_eq!(one_per_value(&[a]).len(), 1);
        // The schema asks for the others.
        assert!(fact_schema()["required"].as_array().unwrap().iter().any(|x| x == "others"));
    }

    #[test]
    fn a_withdrawn_model_gives_way_to_the_newest_mini() {
        let ids: Vec<String> =
            ["gpt-4.1-mini", "gpt-4o-mini", "gpt-5.4-mini", "gpt-5.4-mini-2026-03-17", "gpt-5.4-nano", "gpt-5.5", "gpt-6-luna", "gpt-4o-mini-tts"]
                .iter()
                .map(|s| s.to_string())
                .collect();
        assert_eq!(fallback_model(&ids).as_deref(), Some("gpt-5.4-mini"));
        assert_eq!(fallback_model(&["gpt-5.5".to_string()]), None);
    }

    #[test]
    fn the_articles_link_names_the_item() {
        let links = wiki_links(TOWER_WIKI);
        assert!(links.contains(&("gotikus stilus".into(), "Gótika".into())));
        // "gótikus" in the quote is the link [[Gótika|gótikus stílus]].
        let q = "alsó, szögletes részét 1290 és 1340 között gótikus stílusban építették";
        assert_eq!(link_for("gótikus", q, &links).as_deref(), Some("Gótika"));
        // A link not in the quote is not taken.
        assert_eq!(link_for("Tűztorony", q, &links), None);
        // A link on a part of the name, or inside one of its words, is something else.
        let links = vec![("jezus".to_string(), "Jézus".to_string()), ("oz".to_string(), "Őz".to_string()), ("2015".to_string(), "2015".to_string())];
        assert_eq!(link_for("Jézus Szíve főplébánia-templom", "a Jézus Szíve főplébánia-templom", &links), None);
        assert_eq!(link_for("József lejtősakna", "az egykori József lejtősakna, ahol őz is élt", &links), None);
        assert_eq!(link_for("felújítás 2013–2015", "2013–2015 között újították fel", &links), None);
    }

    #[test]
    fn dates_heights_and_names_become_wikidata_values() {
        let mut r = raw("P1249", "1409", "Írásban először 1409-ben említették.");
        r.time = Some(When { year: 1409, month: None, day: None, precision: "year".into(), circa: false });
        let f = shape(&r, &src()).unwrap();
        let v = &f.datavalue.as_ref().unwrap()["value"];
        assert_eq!(v["time"], "+1409-00-00T00:00:00Z");
        assert_eq!(v["precision"], 9);
        // Before 1583: Julian.
        assert_eq!(v["calendarmodel"], "http://www.wikidata.org/entity/Q1985786");

        let mut r = raw("P571", "13. század", "A 13. században építették");
        r.time = Some(When { year: 1201, month: None, day: None, precision: "century".into(), circa: true });
        let f = shape(&r, &src()).unwrap();
        assert_eq!(f.datavalue.as_ref().unwrap()["value"]["precision"], 7);
        assert_eq!(f.display, "c. 13. century");
        assert_eq!(f.qualifiers[0].property, "P1480");

        let mut r = raw("P2048", "58 méter", "Az 58 méter magas soproni Tűztorony a város jelképe.");
        r.quantity = Some(Amount { amount: 58.0, unit: "m".into() });
        let f = shape(&r, &src()).unwrap();
        assert_eq!(f.datavalue.as_ref().unwrap()["value"], json!({ "amount": "+58", "unit": "http://www.wikidata.org/entity/Q11573" }));
        // A unit that does not fit the property.
        r.quantity = Some(Amount { amount: 58.0, unit: "ha".into() });
        assert!(shape(&r, &src()).is_err());

        let mut r = raw("P1448", "várostorony", "Eredetileg várostorony volt");
        r.end = Some(When { year: 1700, month: None, day: None, precision: "year".into(), circa: false });
        let f = shape(&r, &src()).unwrap();
        assert_eq!(f.datavalue.as_ref().unwrap()["value"], json!({ "text": "várostorony", "language": "hu" }));
        assert_eq!(f.qualifiers[0].property, "P582");
    }

    #[test]
    fn a_value_wikidata_has_is_known() {
        let claims = json!({
            "P571": [{ "rank": "normal", "mainsnak": { "datavalue": { "value": { "time": "+1290-00-00T00:00:00Z", "precision": 9 } } } }],
            "P84": [{ "rank": "normal", "mainsnak": { "datavalue": { "value": { "id": "Q123" } } } }]
        });
        let e = existing_values(&claims);
        // 1290 covers "1290s" and "13th century" too.
        assert!(e["P571"].0.contains(&"y:1290".to_string()));
        assert!(e["P571"].0.contains(&"c:13".to_string()));
        assert!(e["P571"].0.contains(&time_key(1201, 7)));
        assert_eq!(e["P84"].0, ["Q123"]);
    }

    #[test]
    fn statements_carry_the_source() {
        let mut r = raw("P149", "gótikus", "alsó, szögletes részét 1290 és 1340 között gótikus stílusban építették");
        r.start = Some(When { year: 1290, month: None, day: None, precision: "year".into(), circa: false });
        let f = shape(&r, &src()).unwrap();
        // Not a property with a period: no start.
        assert!(f.qualifiers.is_empty());
        let chosen = [Chosen { fact: f.clone(), qid: Some("Q176483".into()) }];
        let st = statements(&chosen, &src(), (2026, 12, 11)).unwrap();
        assert_eq!(st[0]["mainsnak"]["datavalue"]["value"]["id"], "Q176483");
        let refs = &st[0]["references"][0]["snaks"];
        assert_eq!(refs["P143"][0]["datavalue"]["value"]["id"], "Q53464");
        assert_eq!(
            refs["P4656"][0]["datavalue"]["value"],
            "https://hu.wikipedia.org/w/index.php?title=T%C5%B1ztorony_%28Sopron%29&oldid=28715194"
        );
        assert_eq!(refs["P813"][0]["datavalue"]["value"]["time"], "+2026-12-11T00:00:00Z");
        assert_eq!(refs["P813"][0]["datavalue"]["value"]["precision"], 11);
        // An item value needs its item picked.
        assert!(statements(&[Chosen { fact: f, qid: None }], &src(), (2026, 12, 11)).is_err());
        let s = summary(&chosen, &src(), "gpt-5-mini");
        assert!(s.starts_with("1 statement from [[:hu:Tűztorony (Sopron)]]"), "{s}");
    }

    #[test]
    fn commons_text_keeps_descriptions_only() {
        let w = "{{Wikidata Infobox}}\n{{en|1=Bronze statue by [[w:Tar István|István Tar]], 1961.}}\n{{hu|Tar István szobra}}\n\
                 {{Object location|48.1|19.8}}\n[[Category:Statues in Salgótarján]]<!-- x -->";
        let t = plain(w);
        assert_eq!(t, "Bronze statue by István Tar, 1961.\nTar István szobra");
        let file = "{{Information\n|description={{en|1=The town hall}}\n|author=Somebody\n|date=2015}}";
        assert_eq!(plain(&template_param(file, "information", "description").unwrap()), "The town hall");
    }

    #[test]
    fn today_is_a_date() {
        let (y, m, d) = today();
        assert!(y >= 2025 && (1..=12).contains(&m) && (1..=31).contains(&d));
    }

    /// Reads a real article (no model): `cargo test -p matcher-core -- --ignored facts_sources`.
    #[test]
    #[ignore]
    fn facts_sources() {
        let sparql = Sparql::new(None).unwrap();
        let req = Request {
            qid: "Q613995".into(),
            label: "Tűztorony".into(),
            sitelinks: [("hu".to_string(), "Tűztorony (Sopron)".to_string())].into(),
            langs: vec!["hu".into()],
            ..Default::default()
        };
        let s = sources(&sparql, &req).unwrap();
        assert_eq!(s[0].project, "Q53464");
        assert!(s[0].text.contains("1409"));
        assert!(!s[0].text.contains("{{"));
        assert!(s[0].links.iter().any(|(_, t)| t == "Gótika"));
    }
}
