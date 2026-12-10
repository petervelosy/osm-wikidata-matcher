//! Saving: the accepted decisions become a plan checked against the live
//! OSM API (plain element reads, not Overpass), which the review shows and
//! which is written as a JOSM .osm file or uploaded as an osmChange.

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
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ApiMember {
    #[serde(rename = "type")]
    pub(crate) t: String,
    #[serde(rename = "ref")]
    pub(crate) r: i64,
    pub(crate) role: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ApiElement {
    #[serde(rename = "type")]
    pub(crate) t: String,
    pub(crate) id: i64,
    pub(crate) version: u64,
    #[serde(default = "yes")]
    pub(crate) visible: bool,
    pub(crate) lat: Option<f64>,
    pub(crate) lon: Option<f64>,
    #[serde(default)]
    pub(crate) tags: Tags,
    #[serde(default)]
    pub(crate) nodes: Vec<i64>,
    #[serde(default)]
    pub(crate) members: Vec<ApiMember>,
}

fn yes() -> bool {
    true
}

impl ApiElement {
    pub(crate) fn osm(&self) -> Option<OsmRef> {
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

    pub(crate) fn get(&self, url: &str) -> Result<Option<Vec<ApiElement>>> {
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

    /// The body of `url`, None when the API has no such thing.
    pub(crate) fn bytes(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let resp = self.client.get(url).send().with_context(|| format!("GET {url}"))?;
        match resp.status().as_u16() {
            200 => Ok(Some(resp.bytes()?.to_vec())),
            404 | 410 => Ok(None),
            s => bail!("OSM API answered {s} for {url}"),
        }
    }

    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    /// Current state of the given elements; deleted or missing ones are left out.
    pub(crate) fn fetch(&self, t: OsmType, ids: &[i64], progress: ProgressFn) -> Result<Vec<ApiElement>> {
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

/// Only links go to OSM, never Wikidata's values (dates, heights, names):
/// Wikidata is CC0, but much of it comes from sources whose terms OSM cannot
/// accept, so OSM does not copy data from it. Also guards decisions saved
/// while start_date was still proposed.
pub fn is_link_key(k: &str) -> bool {
    matches!(k, "wikidata" | "wikipedia" | "wikimedia_commons") || k.ends_with(":wikidata") || k.ends_with(":wikipedia")
}

/// The edits merged and checked against the live OSM data: what the review
/// shows and what both the JOSM file and an upload are made from.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// Tags not added because the element already had another value.
    pub kept: Vec<Skipped>,
    pub skipped: Vec<Skipped>,
    /// Changed elements with their new tags.
    #[serde(skip)]
    elements: BTreeMap<OsmRef, ApiElement>,
    /// Unchanged nodes of changed ways: JOSM needs them to show the way, the
    /// test server to copy it.
    #[serde(skip)]
    way_nodes: BTreeMap<i64, ApiElement>,
}

/// One element as it is on OSM now and as it will be.
#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub osm: OsmRef,
    /// The decisions adding tags here: Q-ids, or tag suggestion ids.
    pub sources: Vec<String>,
    pub version: u64,
    pub before: Tags,
    pub after: Tags,
}

/// What the decisions want on one element.
struct Want {
    id: String,
    sources: Vec<String>,
    item: Option<String>,
    tags: BTreeMap<String, String>,
}

/// Several decisions may add tags to one element (its wikidata match, an
/// operator, a namesake); they merge unless they disagree. Several architects,
/// artists or patron saints, accepted one by one, make one `*:wikidata` list.
fn merge(edits: &[Edit]) -> (BTreeMap<OsmRef, Want>, Vec<Skipped>) {
    let mut wanted: BTreeMap<OsmRef, Want> = BTreeMap::new();
    let mut skipped = Vec::new();
    for e in edits {
        for m in &e.members {
            let w = wanted.entry(*m).or_insert_with(|| Want {
                id: e.qid.clone(),
                sources: vec![],
                item: None,
                tags: BTreeMap::new(),
            });
            if let (Some(a), Some(b)) = (&w.item, &e.item) {
                if a != b {
                    skipped.push(Skipped { qid: e.qid.clone(), osm: *m, reason: format!("also chosen for {a}") });
                    continue;
                }
            }
            if w.item.is_none() {
                w.item = e.item.clone();
            }
            if !w.sources.contains(&e.qid) {
                w.sources.push(e.qid.clone());
            }
            for (k, v) in e.tags.iter().filter(|(k, _)| is_link_key(k)) {
                match w.tags.get_mut(k) {
                    Some(have) if have != v && k.ends_with(":wikidata") => {
                        for q in v.split(';') {
                            if !have.split(';').any(|h| h == q) {
                                have.push(';');
                                have.push_str(q);
                            }
                        }
                    }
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
    (wanted, skipped)
}

/// The element's tags after the decision: what is missing is added, nothing
/// is overwritten (returned: the values kept). An element now linked to
/// another item is left alone (the error), except an item naming what the
/// building houses (an office), which the mapper chose to move to
/// operator:wikidata, empty or holding it already; the building's own item
/// takes its place (Zemlinszky Rezső út 9, Peter, 10 December).
fn new_tags(have: &Tags, w: &Want) -> std::result::Result<(Tags, Vec<String>), String> {
    let other = have.get("wikidata").filter(|h| w.item.as_ref().is_some_and(|q| q != *h));
    let moved = other.filter(|h| {
        w.tags.get("operator:wikidata").is_some_and(|o| o.split(';').any(|x| x == h.as_str()))
            && have.get("operator:wikidata").is_none_or(|o| o == *h)
    });
    if let (Some(h), None) = (other, moved) {
        return Err(format!("now has wikidata={h}"));
    }
    let mut after = have.clone();
    let mut kept = Vec::new();
    for (k, v) in &w.tags {
        match have.get(k) {
            Some(_) if k == "wikidata" && moved.is_some() => {
                after.insert(k.clone(), v.clone());
            }
            None => {
                after.insert(k.clone(), v.clone());
            }
            Some(h) if h != v => kept.push(format!("kept existing {k}={h}")),
            Some(_) => {}
        }
    }
    Ok((after, kept))
}

/// Merges the decisions and reads the elements' current state on OSM.
pub fn prepare(edits: &[Edit], progress: ProgressFn) -> Result<Plan> {
    let api = OsmApi::new()?;
    let (wanted, skipped) = merge(edits);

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

    let mut plan = Plan { skipped, ..Default::default() };
    for (r, w) in &wanted {
        let Some(el) = current.get(r) else {
            plan.skipped.push(Skipped { qid: w.id.clone(), osm: *r, reason: "deleted on OSM since the extract".into() });
            continue;
        };
        let after = match new_tags(&el.tags, w) {
            Ok((after, kept)) => {
                plan.kept.extend(kept.into_iter().map(|reason| Skipped { qid: w.id.clone(), osm: *r, reason }));
                after
            }
            Err(reason) => {
                plan.skipped.push(Skipped { qid: w.id.clone(), osm: *r, reason });
                continue;
            }
        };
        if after == el.tags {
            plan.skipped.push(Skipped { qid: w.id.clone(), osm: *r, reason: "already has every tag".into() });
            continue;
        }
        plan.changes.push(Change {
            osm: *r,
            sources: w.sources.clone(),
            version: el.version,
            before: el.tags.clone(),
            after: after.clone(),
        });
        let mut new = el.clone();
        new.tags = after;
        plan.elements.insert(*r, new);
    }

    let need: BTreeSet<i64> = plan
        .elements
        .values()
        .filter(|e| e.t == "way")
        .flat_map(|e| e.nodes.iter().copied())
        .filter(|n| !plan.elements.contains_key(&OsmRef::node(*n)))
        .collect();
    let mut fetch = Vec::new();
    for n in need {
        match current.get(&OsmRef::node(n)) {
            Some(el) => {
                plan.way_nodes.insert(n, el.clone());
            }
            None => fetch.push(n),
        }
    }
    if !fetch.is_empty() {
        for el in api.fetch(OsmType::Node, &fetch, progress)? {
            plan.way_nodes.insert(el.id, el);
        }
    }
    Ok(plan)
}

/// Writes the plan as a JOSM .osm file; returns the number of changed elements.
pub fn write_josm(plan: &Plan, out: &Path) -> Result<usize> {
    let mut xml = String::from("<?xml version='1.0' encoding='UTF-8'?>\n<osm version='0.6' generator='Basilical Map Enricher'>\n");
    // Nodes first, then ways, then relations, as JOSM and the API expect.
    let changed = |t: OsmType| plan.elements.iter().filter(move |(r, _)| r.t == t).map(|(_, e)| (e, true));
    let all = changed(OsmType::Node)
        .chain(plan.way_nodes.values().map(|e| (e, false)))
        .chain(changed(OsmType::Way))
        .chain(changed(OsmType::Relation));
    for (el, modify) in all {
        let act = if modify { " action='modify'" } else { "" };
        match el.t.as_str() {
            "node" => {
                let _ = write!(
                    xml,
                    "  <node id='{}' version='{}' visible='true'{act} lat='{}' lon='{}'",
                    el.id,
                    el.version,
                    el.lat.unwrap_or(0.0),
                    el.lon.unwrap_or(0.0)
                );
            }
            t => {
                let _ = write!(xml, "  <{t} id='{}' version='{}' visible='true'{act}", el.id, el.version);
            }
        }
        write_body(&mut xml, el, &el.nodes, &el.members, "'");
    }
    xml.push_str("</osm>\n");
    std::fs::write(out, xml).with_context(|| format!("writing {}", out.display()))?;
    Ok(plan.elements.len())
}

/// The element's children and tags, closing its tag; `q` is the attribute quote.
fn write_body(xml: &mut String, el: &ApiElement, nodes: &[i64], members: &[ApiMember], q: &str) {
    if el.tags.is_empty() && nodes.is_empty() && members.is_empty() {
        xml.push_str(" />\n");
        return;
    }
    xml.push_str(">\n");
    for n in nodes {
        let _ = writeln!(xml, "    <nd ref={q}{n}{q} />");
    }
    for m in members {
        let _ = writeln!(xml, "    <member type={q}{}{q} ref={q}{}{q} role={q}{}{q} />", esc(&m.t), m.r, esc(&m.role));
    }
    for (k, v) in &el.tags {
        let _ = writeln!(xml, "    <tag k={q}{}{q} v={q}{}{q} />", esc(k), esc(v));
    }
    let _ = writeln!(xml, "  </{}>", el.t);
}

pub const CREATED_BY: &str = concat!("Basilical Map Enricher ", env!("CARGO_PKG_VERSION"));

/// The changeset as it is opened on the server.
pub fn changeset_xml(comment: &str) -> String {
    format!(
        "<osm>\n  <changeset>\n    <tag k=\"created_by\" v=\"{}\" />\n    <tag k=\"comment\" v=\"{}\" />\n  </changeset>\n</osm>\n",
        esc(CREATED_BY),
        esc(comment)
    )
}

/// The osmChange document uploaded into `changeset`. On the real server every
/// changed element is a `modify` with its full new state. The test server has
/// none of these elements, so there they are created as new copies (ways with
/// copies of their nodes, relations without members).
pub fn osmchange(plan: &Plan, changeset: u64, test: bool) -> String {
    let mut xml = format!("<osmChange version=\"0.6\" generator=\"{}\">\n", esc(CREATED_BY));
    let order = [OsmType::Node, OsmType::Way, OsmType::Relation];
    if !test {
        xml.push_str("<modify>\n");
        for t in order {
            for el in plan.elements.iter().filter(|(r, _)| r.t == t).map(|(_, e)| e) {
                open_tag(&mut xml, el, el.id, Some(el.version), changeset);
                write_body(&mut xml, el, &el.nodes, &el.members, "\"");
            }
        }
        xml.push_str("</modify>\n</osmChange>\n");
        return xml;
    }
    xml.push_str("<create>\n");
    // Placeholder ids, negative, per element type.
    let mut node_ids: BTreeMap<i64, i64> = BTreeMap::new();
    let mut next = -1;
    let node = |id: i64| plan.elements.get(&OsmRef::node(id)).or_else(|| plan.way_nodes.get(&id));
    let way_node_ids: Vec<i64> =
        plan.elements.iter().filter(|(r, _)| r.t == OsmType::Way).flat_map(|(_, e)| e.nodes.iter().copied()).collect();
    let node_list: Vec<i64> = plan
        .elements
        .keys()
        .filter(|r| r.t == OsmType::Node)
        .map(|r| r.id)
        .chain(way_node_ids)
        .collect();
    for id in node_list {
        if node_ids.contains_key(&id) {
            continue;
        }
        let Some(el) = node(id) else { continue };
        node_ids.insert(id, next);
        open_tag(&mut xml, el, next, None, changeset);
        write_body(&mut xml, el, &[], &[], "\"");
        next -= 1;
    }
    for (i, el) in plan.elements.iter().filter(|(r, _)| r.t == OsmType::Way).map(|(_, e)| e).enumerate() {
        let nodes: Vec<i64> = el.nodes.iter().filter_map(|n| node_ids.get(n).copied()).collect();
        open_tag(&mut xml, el, -(i as i64) - 1, None, changeset);
        write_body(&mut xml, el, &nodes, &[], "\"");
    }
    for (i, el) in plan.elements.iter().filter(|(r, _)| r.t == OsmType::Relation).map(|(_, e)| e).enumerate() {
        open_tag(&mut xml, el, -(i as i64) - 1, None, changeset);
        write_body(&mut xml, el, &[], &[], "\"");
    }
    xml.push_str("</create>\n</osmChange>\n");
    xml
}

fn open_tag(xml: &mut String, el: &ApiElement, id: i64, version: Option<u64>, changeset: u64) {
    let _ = write!(xml, "  <{} id=\"{id}\"", el.t);
    if let Some(v) = version {
        let _ = write!(xml, " version=\"{v}\"");
    }
    let _ = write!(xml, " changeset=\"{changeset}\"");
    if el.t == "node" {
        let _ = write!(xml, " lat=\"{}\" lon=\"{}\"", el.lat.unwrap_or(0.0), el.lon.unwrap_or(0.0));
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadResult {
    pub changeset: u64,
    pub url: String,
    pub elements: usize,
    pub test: bool,
}

/// Starts an error message the app recognises: the review is out of date.
pub const CONFLICT: &str = "Changed on OSM since the review";

/// Opens a changeset, uploads the plan's osmChange into it and closes it.
/// On the real server the elements' versions are read again first: if anyone
/// edited one after the review, nothing is uploaded.
pub fn upload(
    plan: &Plan,
    comment: &str,
    server: &crate::oauth::Server,
    token: &str,
    progress: ProgressFn,
) -> Result<UploadResult> {
    if comment.trim().is_empty() {
        bail!("The changeset comment is empty.");
    }
    if plan.elements.is_empty() {
        bail!("Nothing to upload.");
    }
    if !server.test {
        let api = OsmApi::new()?;
        let mut moved = Vec::new();
        for t in [OsmType::Node, OsmType::Way, OsmType::Relation] {
            let ids: Vec<i64> = plan.elements.keys().filter(|r| r.t == t).map(|r| r.id).collect();
            if ids.is_empty() {
                continue;
            }
            let now: HashMap<i64, u64> = api.fetch(t, &ids, progress)?.into_iter().map(|e| (e.id, e.version)).collect();
            for id in ids {
                let was = plan.elements[&OsmRef { t, id }].version;
                match now.get(&id) {
                    Some(v) if *v == was => {}
                    Some(v) => moved.push(format!("{} v{was} → v{v}", OsmRef { t, id })),
                    None => moved.push(format!("{} deleted", OsmRef { t, id })),
                }
            }
        }
        if !moved.is_empty() {
            bail!("{CONFLICT}: {}", moved.join(", "));
        }
    }
    let client = reqwest::blocking::Client::builder()
        .user_agent(crate::wikidata::USER_AGENT)
        .timeout(Duration::from_secs(300))
        .build()?;
    let send = |req: reqwest::blocking::RequestBuilder, what: &str| -> Result<String> {
        let resp = req.bearer_auth(token).header("Content-Type", "text/xml; charset=utf-8").send().with_context(|| what.to_string())?;
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        if !status.is_success() {
            bail!("{what}: OSM answered {status}: {}", body.trim());
        }
        Ok(body)
    };
    report(progress, "Opening the changeset", None);
    let id: u64 = send(client.put(format!("{}/changeset/create", server.api)).body(changeset_xml(comment.trim())), "Opening the changeset")?
        .trim()
        .parse()
        .context("the changeset id")?;
    report(progress, &format!("Uploading {} elements into changeset {id}", plan.elements.len()), None);
    let uploaded = send(
        client.post(format!("{}/changeset/{id}/upload", server.api)).body(osmchange(plan, id, server.test)),
        "Uploading",
    );
    report(progress, "Closing the changeset", None);
    let closed = send(client.put(format!("{}/changeset/{id}/close", server.api)), "Closing the changeset");
    uploaded?;
    closed?;
    Ok(UploadResult { changeset: id, url: format!("{}/changeset/{id}", server.web), elements: plan.elements.len(), test: server.test })
}

/// Prepares and writes a JOSM file in one go (the command line).
pub fn export_josm(edits: &[Edit], out: &Path, progress: ProgressFn) -> Result<ExportReport> {
    let plan = prepare(edits, progress)?;
    let modified = write_josm(&plan, out)?;
    Ok(ExportReport { path: out.display().to_string(), modified, kept: plan.kept, skipped: plan.skipped })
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
    fn several_architects_make_one_list() {
        let w = crate::model::OsmRef::way(1);
        let edit = |id: &str, item: Option<&str>, k: &str, v: &str| super::Edit {
            qid: id.into(),
            item: item.map(String::from),
            members: vec![w],
            tags: [(k.to_string(), v.to_string())].into(),
        };
        let (wanted, skipped) = super::merge(&[
            edit("w1|architect:wikidata|Dajka Péter", None, "architect:wikidata", "Q1"),
            edit("w1|architect:wikidata|Puhl Antal", None, "architect:wikidata", "Q2"),
            edit("Q9", Some("Q9"), "architect:wikidata", "Q2;Q3"),
            edit("Q9", Some("Q9"), "wikidata", "Q9"),
            edit("Q8", None, "wikidata", "Q8"),
        ]);
        assert_eq!(wanted[&w].tags["architect:wikidata"], "Q1;Q2;Q3");
        // One element is one thing: a second wikidata value still conflicts.
        assert_eq!(wanted[&w].tags["wikidata"], "Q9");
        assert_eq!(skipped.len(), 1, "{skipped:?}");
    }

    #[test]
    fn escapes() {
        assert_eq!(super::esc("a'b&<c>\"\n"), "a&apos;b&amp;&lt;c&gt;&quot;&#10;");
    }
    fn el(t: &str, id: i64, version: u64, tags: &[(&str, &str)], nodes: &[i64]) -> super::ApiElement {
        super::ApiElement {
            t: t.into(),
            id,
            version,
            visible: true,
            lat: (t == "node").then_some(47.5),
            lon: (t == "node").then_some(19.0),
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            nodes: nodes.to_vec(),
            members: vec![],
        }
    }

    #[test]
    fn housed_item_moves_to_operator() {
        let t = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<crate::model::Tags>();
        let want = |kv: &[(&str, &str)]| super::Want { id: "Q9".into(), sources: vec![], item: Some("Q9".into()), tags: t(kv) };
        let office = t(&[("building", "yes"), ("wikidata", "Q1")]);
        // Moved: the building's item in wikidata, the office in operator:wikidata.
        let (after, _) = super::new_tags(&office, &want(&[("wikidata", "Q9"), ("operator:wikidata", "Q1")])).unwrap();
        assert_eq!(after.get("wikidata").map(String::as_str), Some("Q9"));
        assert_eq!(after.get("operator:wikidata").map(String::as_str), Some("Q1"));
        // Not chosen: left alone.
        assert!(super::new_tags(&office, &want(&[("wikidata", "Q9")])).is_err());
        // Another operator already there: the office would be lost, left alone.
        let run = t(&[("building", "yes"), ("wikidata", "Q1"), ("operator:wikidata", "Q2")]);
        assert!(super::new_tags(&run, &want(&[("wikidata", "Q9"), ("operator:wikidata", "Q1")])).is_err());
        // Nothing else is overwritten.
        let (after, kept) = super::new_tags(&t(&[("wikipedia", "hu:A")]), &want(&[("wikidata", "Q9"), ("wikipedia", "hu:B")])).unwrap();
        assert_eq!(after.get("wikipedia").map(String::as_str), Some("hu:A"));
        assert_eq!(kept, vec!["kept existing wikipedia=hu:A".to_string()]);
    }

    fn plan() -> super::Plan {
        use crate::model::OsmRef;
        let mut p = super::Plan::default();
        p.elements.insert(OsmRef::way(7), el("way", 7, 3, &[("building", "church"), ("wikidata", "Q1")], &[1, 2, 1]));
        p.elements.insert(OsmRef::node(2), el("node", 2, 5, &[("wikidata", "Q2")], &[]));
        p.way_nodes.insert(1, el("node", 1, 1, &[], &[]));
        p
    }

    #[test]
    fn osmchange_modifies_with_versions() {
        let x = super::osmchange(&plan(), 99, false);
        assert!(x.contains("<modify>"), "{x}");
        assert!(x.contains(r#"<node id="2" version="5" changeset="99" lat="47.5" lon="19""#), "{x}");
        assert!(x.contains(r#"<way id="7" version="3" changeset="99">"#), "{x}");
        assert!(x.contains(r#"<tag k="wikidata" v="Q1" />"#), "{x}");
        // Unchanged way nodes are not sent.
        assert!(!x.contains(r#"id="1""#), "{x}");
        assert!(x.find("<node").unwrap() < x.find("<way").unwrap());
    }

    #[test]
    fn test_server_gets_copies() {
        let x = super::osmchange(&plan(), 5, true);
        assert!(!x[x.find("<create>").unwrap()..].contains("version="), "{x}");
        // Node 2 (changed) is -1, node 1 (way only) is -2; the closed way keeps its shape.
        assert!(x.contains(r#"<node id="-1" changeset="5""#) && x.contains(r#"<node id="-2" changeset="5""#), "{x}");
        assert!(x.contains("<nd ref=\"-2\" />\n    <nd ref=\"-1\" />\n    <nd ref=\"-2\" />"), "{x}");
    }

    #[test]
    fn only_links_are_exported() {
        for k in ["wikidata", "wikipedia", "wikimedia_commons", "operator:wikidata", "operator:wikipedia", "name:etymology:wikidata"] {
            assert!(super::is_link_key(k), "{k}");
        }
        for k in ["start_date", "height", "name", "heritage"] {
            assert!(!super::is_link_key(k), "{k}");
        }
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
