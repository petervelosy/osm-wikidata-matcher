pub mod commons;
pub mod oauth;
pub mod export;
pub mod geom;
pub mod matching;
pub mod model;
pub mod models;
pub mod names;
pub mod pbf;
pub mod secondary;
pub mod status;
pub mod text;
pub mod wikidata;

use anyhow::Result;
use model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const INDEX_VERSION: u32 = 2;

/// Reads the file index from the cache, or builds and caches it.
pub fn load_index(pbf: &Path, cache_dir: &Path, progress: ProgressFn) -> Result<pbf::FileIndex> {
    let (size, modified) = pbf::file_stamp(pbf)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // The version changes when the index learns something new (routes).
    (pbf.display().to_string(), size, modified, INDEX_VERSION).hash(&mut h);
    let path = cache_dir.join("index").join(format!("{:016x}.json", h.finish()));
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok(ix) = serde_json::from_slice::<pbf::FileIndex>(&bytes) {
            if ix.size == size && ix.modified == modified {
                return Ok(ix);
            }
        }
    }
    let ix = pbf::build_index(pbf, progress)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, serde_json::to_vec(&ix)?)?;
    Ok(ix)
}

/// Picks the Wikipedia language for the area: among the official languages
/// of its country (Wikidata lists minority languages too, e.g. German for
/// Hungary) the one whose name:xx most often equals name on the area's
/// objects; without country data, simply the most frequent such language.
pub fn guess_language(area: &Area, features: &[Feature], sparql: &wikidata::Sparql) -> String {
    let country: Vec<String> = area
        .tags
        .get("wikidata")
        .and_then(|q| wikidata::country_languages(sparql, q).ok())
        .unwrap_or_default();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for tags in features.iter().map(|f| &f.tags).chain([&area.tags]) {
        let Some(name) = tags.get("name") else { continue };
        for (k, v) in tags {
            if let Some(l) = k.strip_prefix("name:") {
                if v == name && l.len() <= 3 && l != "en" {
                    *counts.entry(l).or_default() += 1;
                }
            }
        }
    }
    let count = |l: &str| counts.get(l).copied().unwrap_or(0);
    if let Some(l) = country.iter().max_by_key(|l| count(l)) {
        if count(l) > 0 || country.len() == 1 {
            return l.clone();
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(l, _)| l.to_string())
        .or_else(|| country.first().cloned())
        .unwrap_or_else(|| "en".to_string())
}

/// Distinct OSM names worth looking up on Wikidata: not streets (their items
/// carry locations), not already linked, and not bare numbers or initials.
fn lookup_names(features: &[Feature]) -> Vec<String> {
    let mut names: Vec<String> = features
        .iter()
        .filter(|f| !f.tags.contains_key("wikidata") && !f.tags.contains_key("highway"))
        .filter_map(|f| f.name())
        .filter(|n| n.chars().filter(|c| c.is_alphabetic()).count() >= 4)
        .map(String::from)
        .collect();
    names.sort();
    names.dedup();
    names
}

pub struct AnalyzeOptions {
    pub relation_id: i64,
    /// For a route: how far either side of it to search.
    pub radius_m: f64,
    /// None: guess from the area.
    pub primary_lang: Option<String>,
    /// Also look up every OSM name in the area on Wikidata, for items with no
    /// location claims at all. Slow (a minute for a city) and low-yield.
    pub by_name: bool,
}

pub fn analyze(
    pbf_path: &Path,
    index: &pbf::FileIndex,
    status_file: &Path,
    cache_dir: &Path,
    opts: &AnalyzeOptions,
    progress: ProgressFn,
) -> Result<matching::Session> {
    let area = pbf::load_area(pbf_path, opts.relation_id, opts.radius_m, progress)?;
    let mut features = pbf::extract_features(pbf_path, &area, progress)?;
    // Edits made on OSM since the extract (Update status from OSM).
    let mut index = index.clone();
    if let Some(st) = status::load_for(pbf_path, status_file) {
        status::apply_to_index(&mut index, &st);
        status::apply_to_features(&mut features, &st);
    }
    let index = &index;
    let sparql = wikidata::Sparql::new(Some(cache_dir.to_path_buf()))?;
    let lang = opts.primary_lang.clone().unwrap_or_else(|| guess_language(&area, &features, &sparql));
    let mut langs = vec![lang.clone()];
    for l in ["en", "de"] {
        if !langs.iter().any(|x| x == l) {
            langs.push(l.to_string());
        }
    }
    let wd = wikidata::fetch(&sparql, &area, &if opts.by_name { lookup_names(&features) } else { Vec::new() }, &langs, progress)?;
    report(progress, "Matching", None);
    let mut tag_suggestions = secondary::find(&features, &area, &sparql, &langs, progress)?;
    report(progress, "Looking up vehicle models", None);
    tag_suggestions.extend(models::find(&features, &sparql, &langs)?);
    // Commons is a third-party service here; the analysis goes on without it.
    let commons = commons::category_links(&features, &area, &wd.items, &lang, &sparql, progress).unwrap_or_else(|e| {
        report(progress, &format!("Commons categories skipped ({e})"), None);
        Default::default()
    });
    tag_suggestions.extend(commons.links);
    let keep = tag_suggestions.iter().flat_map(|t| t.members.iter().copied()).collect();
    let settings = matching::Settings { primary_lang: lang, ..Default::default() };
    let mut session = matching::build_session(area, features, &wd, index, &settings, &keep);
    session.tag_suggestions = tag_suggestions;
    session.new_items = commons.new_items;
    Ok(session)
}

// ---------------------------------------------------------------------------
// Decisions the user made, kept across sessions.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    Accepted,
    Rejected,
    /// A Wikidata item created for a Commons category; its link to OSM is a
    /// separate decision keyed by the new Q-id.
    Created,
    /// Accepted and written to an export file.
    Exported,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub kind: DecisionKind,
    #[serde(default)]
    pub members: Vec<OsmRef>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    #[serde(default)]
    pub at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Decisions {
    pub items: BTreeMap<String, Decision>,
}

impl Decisions {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("decisions.json")
    }
    pub fn load(data_dir: &Path) -> Decisions {
        std::fs::read(Self::path(data_dir))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, data_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(data_dir)?;
        let p = Self::path(data_dir);
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
