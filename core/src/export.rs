//! Writes a JOSM .osm file. The element versions and tags come from the live
//! OSM API (plain element reads, not Overpass), so uploads do not conflict
//! with edits made after the extract was cut.

use crate::model::*;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

pub const OSM_API: &str = "https://api.openstreetmap.org/api/0.6";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edit {
    /// The decision this comes from: a Q-id, or a secondary tag suggestion id.
    pub qid: String,
    /// The Wikidata item the elements are (or become) linked to. An element
    /// linked to another item is left alone; None for secondary tags found
    /// from OSM names, which do not depend on the element's own item.
    #[serde(default)]
    pub item: Option<String>,
    pub members: Vec<OsmRef>,
    /// Tags to add; existing values on the element are never overwritten.
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skipped {
    pub qid: String,
    pub osm: OsmRef,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportReport {
    pub path: String,
    pub modified: usize,
    /// Tags not added because the element already had another value.
    pub kept: Vec<Skipped>,
    pub skipped: Vec<Skipped>,
    pub changeset_comment: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiMember {
    #[serde(rename = "type")]
    t: String,
    #[serde(rename = "ref")]
    r: i64,
    role: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiElement {
    #[serde(rename = "type")]
    t: String,
    id: i64,
    version: u64,
    #[serde(default = "yes")]
    visible: bool,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    tags: Tags,
    #[serde(default)]
    nodes: Vec<i64>,
    #[serde(default)]
    members: Vec<ApiMember>,
}

fn yes() -> bool {
    true
}

impl ApiElement {
    fn osm(&self) -> Option<OsmRef> {
        Some(match self.t.as_str() {
            "node" => OsmRef::node(self.id),
            "way" => OsmRef::way(self.id),
            "relation" => OsmRef::relation(self.id),
            _ => return None,
        })
    }
}

pub struct OsmApi {
    client: reqwest::blocking::Client,
    base: String,
}

impl OsmApi {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(crate::wikidata::USER_AGENT)
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(OsmApi { client, base: OSM_API.to_string() })
    }

    fn get(&self, url: &str) -> Result<Option<Vec<ApiElement>>> {
        #[derive(Deserialize)]
        struct Resp {
            elements: Vec<ApiElement>,
        }
        let resp = self.client.get(url).send().with_context(|| format!("GET {url}"))?;
        match resp.status().as_u16() {
            200 => Ok(Some(resp.json::<Resp>()?.elements)),
            404 | 410 => Ok(None),
            s => bail!("OSM API answered {s} for {url}"),
        }
    }

    /// Current state of the given elements; deleted or missing ones are left out.
    fn fetch(&self, t: OsmType, ids: &[i64], progress: ProgressFn) -> Result<Vec<ApiElement>> {
        let plural = format!("{}s", t.name());
        let mut out = Vec::new();
        let chunks: Vec<&[i64]> = ids.chunks(150).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            report(progress, &format!("Fetching current {plural} from the OSM API"), Some(i as f32 / chunks.len() as f32));
            let list = chunk.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            match self.get(&format!("{}/{plural}.json?{plural}={list}", self.base))? {
                Some(els) => out.extend(els),
                // One missing id fails the whole batch; fetch one by one.
                None => {
                    for id in chunk.iter() {
                        if let Some(els) = self.get(&format!("{}/{}/{id}.json", self.base, t.name()))? {
                            out.extend(els);
                        }
                    }
                }
            }
        }
        out.retain(|e| e.visible);
        Ok(out)
    }
}

pub fn export_josm(edits: &[Edit], out: &Path, area_name: &str, progress: ProgressFn) -> Result<ExportReport> {
    let api = OsmApi::new()?;
    // Several decisions may add tags to one element (its wikidata match, an
    // operator, a namesake); they merge unless they disagree.
    struct Want {
        id: String,
        item: Option<String>,
        tags: BTreeMap<String, String>,
    }
    let mut wanted: BTreeMap<OsmRef, Want> = BTreeMap::new();
    let mut skipped = Vec::new();
    for e in edits {
        for m in &e.members {
            let w = wanted.entry(*m).or_insert_with(|| Want { id: e.qid.clone(), item: None, tags: BTreeMap::new() });
            if let (Some(a), Some(b)) = (&w.item, &e.item) {
                if a != b {
                    skipped.push(Skipped { qid: e.qid.clone(), osm: *m, reason: format!("also chosen for {a}") });
                    continue;
                }
            }
            if w.item.is_none() {
                w.item = e.item.clone();
            }
            for (k, v) in &e.tags {
                match w.tags.get(k) {
                    Some(have) if have != v => skipped.push(Skipped {
                        qid: e.qid.clone(),
                        osm: *m,
                        reason: format!("{k}={v} conflicts with {k}={have} from {}", w.id),
                    }),
                    _ => {
                        w.tags.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }

    let mut current: HashMap<OsmRef, ApiElement> = HashMap::new();
    for t in [OsmType::Node, OsmType::Way, OsmType::Relation] {
        let ids: Vec<i64> = wanted.keys().filter(|r| r.t == t).map(|r| r.id).collect();
        if ids.is_empty() {
            continue;
        }
        for el in api.fetch(t, &ids, progress)? {
            if let Some(r) = el.osm() {
                current.insert(r, el);
            }
        }
    }

    let mut kept = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut modified: BTreeSet<OsmRef> = BTreeSet::new();
    for (r, w) in &wanted {
        let (qid, tags) = (&w.id, &w.tags);
        let Some(el) = current.get_mut(r) else {
            skipped.push(Skipped { qid: qid.clone(), osm: *r, reason: "deleted on OSM since the extract".into() });
            continue;
        };
        // Same item: only add what is missing (secondary tags on linked objects).
        if let Some(have) = el.tags.get("wikidata").filter(|h| w.item.as_ref().is_some_and(|q| q != *h)) {
            skipped.push(Skipped { qid: qid.clone(), osm: *r, reason: format!("now has wikidata={have}") });
            continue;
        }
        let mut changed = false;
        for (k, v) in tags {
            match el.tags.get(k) {
                None => {
                    el.tags.insert(k.clone(), v.clone());
                    added.push(k.clone());
                    changed = true;
                }
                Some(have) if have != v => kept.push(Skipped {
                    qid: qid.clone(),
                    osm: *r,
                    reason: format!("kept existing {k}={have}"),
                }),
                Some(_) => {}
            }
        }
        if changed {
            modified.insert(*r);
        } else {
            skipped.push(Skipped { qid: qid.clone(), osm: *r, reason: "already has every tag".into() });
        }
    }

    // JOSM needs a way's nodes to show and validate it.
    let mut have_nodes: BTreeSet<i64> = current.keys().filter(|r| r.t == OsmType::Node).map(|r| r.id).collect();
    let need: Vec<i64> = modified
        .iter()
        .filter(|r| r.t == OsmType::Way)
        .flat_map(|r| current[r].nodes.iter().copied())
        .filter(|n| !have_nodes.contains(n))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut extra_nodes = Vec::new();
    if !need.is_empty() {
        for el in api.fetch(OsmType::Node, &need, progress)? {
            have_nodes.insert(el.id);
            extra_nodes.push(el);
        }
    }

    let mut xml = String::from("<?xml version='1.0' encoding='UTF-8'?>\n<osm version='0.6' generator='Basilical OSM Wikidata Matcher'>\n");
    let mut written: BTreeSet<OsmRef> = BTreeSet::new();
    let mut emit = |el: &ApiElement, action: bool, xml: &mut String| {
        let Some(r) = el.osm() else { return };
        if !written.insert(r) {
            return;
        }
        let act = if action { " action='modify'" } else { "" };
        match r.t {
            OsmType::Node => {
                let _ = write!(
                    xml,
                    "  <node id='{}' version='{}' visible='true'{act} lat='{}' lon='{}'",
                    el.id,
                    el.version,
                    el.lat.unwrap_or(0.0),
                    el.lon.unwrap_or(0.0)
                );
            }
            _ => {
                let _ = write!(xml, "  <{} id='{}' version='{}' visible='true'{act}", r.t.name(), el.id, el.version);
            }
        }
        let empty = el.tags.is_empty() && el.nodes.is_empty() && el.members.is_empty();
        if empty {
            xml.push_str(" />\n");
            return;
        }
        xml.push_str(">\n");
        for n in &el.nodes {
            let _ = writeln!(xml, "    <nd ref='{n}' />");
        }
        for m in &el.members {
            let _ = writeln!(xml, "    <member type='{}' ref='{}' role='{}' />", esc(&m.t), m.r, esc(&m.role));
        }
        for (k, v) in &el.tags {
            let _ = writeln!(xml, "    <tag k='{}' v='{}' />", esc(k), esc(v));
        }
        let _ = writeln!(xml, "  </{}>", r.t.name());
    };
    // Nodes first, then ways, then relations, as JOSM and the API expect.
    let mut ordered: Vec<(&ApiElement, bool)> = Vec::new();
    for r in &modified {
        if r.t == OsmType::Node {
            ordered.push((&current[r], true));
        }
    }
    for el in &extra_nodes {
        ordered.push((el, false));
    }
    for r in modified.iter().filter(|r| r.t == OsmType::Way) {
        for n in &current[r].nodes {
            if let Some(el) = current.get(&OsmRef::node(*n)) {
                if !modified.contains(&OsmRef::node(*n)) {
                    ordered.push((el, false));
                }
            }
        }
    }
    for t in [OsmType::Way, OsmType::Relation] {
        for r in modified.iter().filter(|r| r.t == t) {
            ordered.push((&current[r], true));
        }
    }
    for (el, action) in ordered {
        emit(el, action, &mut xml);
    }
    xml.push_str("</osm>\n");
    std::fs::write(out, xml).with_context(|| format!("writing {}", out.display()))?;

    let items: BTreeSet<&String> = modified.iter().map(|r| &wanted[r].id).collect();
    let keys: BTreeSet<&String> = added.iter().collect();
    let changeset_comment = format!(
        "Add {} tags to {} objects in {area_name}, matched with Wikidata and checked one by one",
        keys.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "),
        items.len()
    );
    Ok(ExportReport {
        path: out.display().to_string(),
        modified: modified.len(),
        kept,
        skipped,
        changeset_comment,
    })
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '\'' => o.push_str("&apos;"),
            '"' => o.push_str("&quot;"),
            '\n' => o.push_str("&#10;"),
            '\r' => o.push_str("&#13;"),
            '\t' => o.push_str("&#9;"),
            c => o.push(c),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn escapes() {
        assert_eq!(super::esc("a'b&<c>\"\n"), "a&apos;b&amp;&lt;c&gt;&quot;&#10;");
    }
}

/// Sends a JOSM remote-control command (JOSM must run with remote control on).
pub fn josm_remote(command: &str, params: &[(&str, String)]) -> Result<()> {
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let resp = client
        .get(format!("http://127.0.0.1:8111/{command}"))
        .query(params)
        .send()
        .context("JOSM is not reachable on port 8111; start it and enable Remote Control in its preferences")?;
    if !resp.status().is_success() {
        bail!("JOSM answered {}: {}", resp.status(), resp.text().unwrap_or_default());
    }
    Ok(())
}

/// Current tags of the given elements from the OSM API; None when deleted.
pub fn current_tags(refs: &[OsmRef], progress: ProgressFn) -> Result<HashMap<OsmRef, Option<Tags>>> {
    let api = OsmApi::new()?;
    let mut out: HashMap<OsmRef, Option<Tags>> = refs.iter().map(|r| (*r, None)).collect();
    for t in [OsmType::Node, OsmType::Way, OsmType::Relation] {
        let ids: Vec<i64> = refs.iter().filter(|r| r.t == t).map(|r| r.id).collect();
        if ids.is_empty() {
            continue;
        }
        for el in api.fetch(t, &ids, progress)? {
            if let Some(r) = el.osm() {
                out.insert(r, Some(el.tags));
            }
        }
    }
    Ok(out)
}
