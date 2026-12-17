pub mod commons;
pub mod designs;
pub mod oauth;
pub mod export;
pub mod facts;
pub mod finds;
pub mod geom;
pub mod live;
pub mod matching;
pub mod model;
pub mod models;
pub mod names;
pub mod pbf;
pub mod secondary;
pub mod status;
pub mod text;
pub mod wikidata;
pub mod wikimedia;

use anyhow::Result;
use model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const INDEX_VERSION: u32 = 4;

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
    /// Commons categories the mapper made items for (titles without
    /// "Category:"): looked at even after Commons and Wikidata know the new
    /// item, so its link to OSM stays a task until it is done.
    pub created: Vec<String>,
    /// Ask Wikidata, PetScan and Wikipedia afresh instead of reusing answers
    /// up to a day old: the mapper opening an area expects today's items
    /// (Peter, 10 December). Commons' photo locations stay kept.
    pub fresh: bool,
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
    // The area's own edits since the extract, whole: new objects, names and
    // tags, which the status file does not follow. OSM is a third-party
    // service here too; the analysis goes on with the extract without it.
    if opts.fresh {
        if let Some(since) = pbf::header_secs(pbf_path) {
            match live::area_edits(&area, since, &features, progress) {
                Ok(edits) => {
                    edits.apply(&mut features);
                    edits.apply_to_index(&mut index);
                    report(progress, &format!("{} OSM edits since the extract taken in", edits.edited.len()), None);
                }
                Err(e) => report(progress, &format!("OSM edits since the extract skipped ({e})"), None),
            }
        }
    }
    let index = &index;
    let mut sparql = wikidata::Sparql::new(Some(cache_dir.to_path_buf()))?;
    if opts.fresh {
        sparql.max_age = std::time::Duration::ZERO;
    }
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
    let models = models::find(&features, &sparql, &langs)?;
    // House and vehicle types: links for those with an item, the others to create.
    report(progress, "Looking up house and vehicle types", None);
    let (type_links, type_items) = designs::find(&features, &sparql, &models, &lang);
    tag_suggestions.extend(models);
    tag_suggestions.extend(type_links);
    // Commons is a third-party service here; the analysis goes on without it.
    // Buildings whose item is what they house (an office): open to the building's own item and category.
    let housed = commons::housed_buildings(&sparql, &features);
    let commons = commons::category_links(&features, &area, &wd.items, &lang, &opts.created, &housed, &sparql, progress).unwrap_or_else(|e| {
        report(progress, &format!("Commons categories skipped ({e})"), None);
        Default::default()
    });
    tag_suggestions.extend(commons.links);
    let keep = tag_suggestions
        .iter()
        .flat_map(|t| t.members.iter().copied())
        .chain(type_items.iter().flat_map(|t| t.objects.iter().copied()))
        .collect();
    let named: Vec<model::Feature> = features.iter().filter(|f| f.tags.contains_key("name")).cloned().collect();
    let settings = matching::Settings { primary_lang: lang, housed, ..Default::default() };
    let mut session = matching::build_session(area, features, &wd, index, &settings, &keep);
    session.tag_suggestions = tag_suggestions;
    session.new_items = commons.new_items;
    session.type_items = type_items;
    session.named = named;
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
    /// The saved decisions. A file that cannot be read is never overwritten:
    /// it is moved aside (the second value names where) and the app starts
    /// empty, so the next decision cannot destroy the mapper's work.
    pub fn load(data_dir: &Path) -> (Decisions, Option<PathBuf>) {
        let p = Self::path(data_dir);
        let Ok(bytes) = std::fs::read(&p) else { return (Decisions::default(), None) };
        match serde_json::from_slice(&bytes) {
            Ok(d) => (d, None),
            Err(_) => (Decisions::default(), Some(set_aside(&p))),
        }
    }
    pub fn save(&self, data_dir: &Path) -> Result<()> {
        write_atomic(&Self::path(data_dir), &serde_json::to_vec_pretty(self)?)
    }
}

/// Writes the whole file or nothing: a crash, a kill in the background or a
/// power cut leaves the old file, never a half-written one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Renames an unreadable file to `<name>.unreadable-<time>` and returns the new path.
pub fn set_aside(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = path.with_file_name(format!("{name}.unreadable-{}", now_secs()));
    let _ = std::fs::rename(path, &aside);
    aside
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod decisions_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bme-{tag}-{}-{}", std::process::id(), now_secs()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn decisions_survive_a_round_trip() {
        let dir = temp_dir("roundtrip");
        let mut d = Decisions::default();
        d.items.insert("Q1".into(), Decision { kind: DecisionKind::Rejected, members: vec![], tags: BTreeMap::new(), at: 7 });
        d.save(&dir).unwrap();
        let (back, aside) = Decisions::load(&dir);
        assert!(aside.is_none());
        assert_eq!(back.items["Q1"].at, 7);
        assert!(!dir.join("decisions.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_file_is_set_aside_not_overwritten() {
        let dir = temp_dir("unreadable");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Decisions::path(&dir), b"{\"items\": {\"Q1\": tru").unwrap();
        let (d, aside) = Decisions::load(&dir);
        assert!(d.items.is_empty());
        let aside = aside.expect("set aside");
        assert_eq!(std::fs::read(&aside).unwrap(), b"{\"items\": {\"Q1\": tru");
        // The next decision writes a new file beside the old one.
        d.save(&dir).unwrap();
        assert!(aside.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
