pub mod export;
pub mod geom;
pub mod matching;
pub mod model;
pub mod pbf;
pub mod text;
pub mod wikidata;

use anyhow::Result;
use model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Reads the file index from the cache, or builds and caches it.
pub fn load_index(pbf: &Path, cache_dir: &Path, progress: ProgressFn) -> Result<pbf::FileIndex> {
    let (size, modified) = pbf::file_stamp(pbf)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (pbf.display().to_string(), size, modified).hash(&mut h);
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

/// Picks the Wikipedia language for the area: the country's official
/// language from Wikidata, else the language whose name:xx equals name.
pub fn guess_language(area: &Area, sparql: &wikidata::Sparql) -> String {
    if let Some(q) = area.tags.get("wikidata") {
        if let Ok(langs) = wikidata::country_languages(sparql, q) {
            if let Some(l) = langs.into_iter().next() {
                return l;
            }
        }
    }
    if let Some(name) = area.tags.get("name") {
        for (k, v) in &area.tags {
            if let Some(l) = k.strip_prefix("name:") {
                if v == name && l != "en" && l.len() <= 3 {
                    return l.to_string();
                }
            }
        }
    }
    "en".to_string()
}

pub struct AnalyzeOptions {
    pub relation_id: i64,
    /// None: guess from the area.
    pub primary_lang: Option<String>,
}

pub fn analyze(
    pbf_path: &Path,
    index: &pbf::FileIndex,
    cache_dir: &Path,
    opts: &AnalyzeOptions,
    progress: ProgressFn,
) -> Result<matching::Session> {
    let area = pbf::load_area(pbf_path, opts.relation_id, progress)?;
    let features = pbf::extract_features(pbf_path, &area, progress)?;
    let sparql = wikidata::Sparql::new(Some(cache_dir.to_path_buf()))?;
    let lang = opts.primary_lang.clone().unwrap_or_else(|| guess_language(&area, &sparql));
    let mut langs = vec![lang.clone()];
    for l in ["en", "de"] {
        if !langs.iter().any(|x| x == l) {
            langs.push(l.to_string());
        }
    }
    let wd = wikidata::fetch(&sparql, &area, &langs, progress)?;
    report(progress, "Matching", None);
    let settings = matching::Settings { primary_lang: lang, ..Default::default() };
    Ok(matching::build_session(area, features, &wd, index, &settings))
}

// ---------------------------------------------------------------------------
// Decisions the user made, kept across sessions.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    Accepted,
    Rejected,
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
