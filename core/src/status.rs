//! What changed on OSM since the extract was cut, kept in a status file: next
//! to the .pbf for the CLI ("hungary-latest.osm.pbf" ->
//! "hungary-latest.status.json"), in its data folder for the app, which the
//! sandbox keeps out of the extract's folder.
//!
//! Sources: the extract's replication feed (Geofabrik daily diffs; every
//! mapper's edits, a day behind) and the OSM API for the objects exported
//! from this app (immediate).

use crate::model::*;
use crate::pbf::{self, FileIndex};
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StatusFile {
    /// The extract these changes are relative to (`extract_id`). A newer
    /// download under the same name ("-latest") must not take them over.
    #[serde(default)]
    pub extract: Option<String>,
    pub replication_url: Option<String>,
    /// Last diff applied.
    pub sequence: Option<u64>,
    /// Data time of that diff.
    pub data_timestamp: Option<String>,
    /// When the status was last updated (Unix seconds).
    pub checked_at: u64,
    /// Elements changed since the extract: their wikidata-related tags now,
    /// or None when deleted. Elements are listed when they now carry such
    /// tags or carried a wikidata tag in the extract.
    pub changes: BTreeMap<OsmRef, Option<Tags>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateReport {
    pub diffs_applied: u64,
    pub data_timestamp: Option<String>,
    pub api_checked: usize,
    pub changed_elements: usize,
}

/// "hungary-latest.osm.pbf" -> "hungary-latest.status.json"
pub fn status_name(pbf: &Path) -> String {
    let name = pbf.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let base = name.strip_suffix(".osm.pbf").or_else(|| name.strip_suffix(".pbf")).unwrap_or(&name);
    format!("{base}.status.json")
}

/// "a/b/hungary-latest.osm.pbf" -> "a/b/hungary-latest.status.json"
pub fn status_path(pbf: &Path) -> PathBuf {
    pbf.with_file_name(status_name(pbf))
}

fn load(path: &Path) -> Option<StatusFile> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Which extract a file is: its position in the update feed, else its
/// timestamp, else its size.
pub fn extract_id(pbf: &Path) -> String {
    if let Some((url, seq)) = pbf::header_replication(pbf) {
        return format!("{url}#{seq}");
    }
    if let Some(ts) = pbf::header_timestamp(pbf) {
        return format!("timestamp {ts}");
    }
    format!("size {}", std::fs::metadata(pbf).map(|m| m.len()).unwrap_or(0))
}

/// The status file at `path` if it belongs to this extract. One from an
/// older extract with the same name, or written before extracts were
/// recorded, would put older tags over newer data.
pub fn load_for(pbf: &Path, path: &Path) -> Option<StatusFile> {
    load(path).filter(|st| st.extract.as_deref() == Some(extract_id(pbf).as_str()))
}

fn save(p: &Path, st: &StatusFile) -> Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(st)?)?;
    std::fs::rename(tmp, &p).with_context(|| format!("writing {}", p.display()))?;
    Ok(())
}

/// Keys the matcher reads: wikidata, wikipedia, wikimedia_commons, *:wikidata.
pub fn relevant(k: &str) -> bool {
    matches!(k, "wikidata" | "wikipedia" | "wikimedia_commons") || k.ends_with(":wikidata")
}

fn subset(tags: &Tags) -> Tags {
    tags.iter().filter(|(k, _)| relevant(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(crate::wikidata::USER_AGENT)
        .timeout(Duration::from_secs(300))
        .build()?)
}

fn read_state(client: &reqwest::blocking::Client, url: &str) -> Result<(u64, Option<String>)> {
    let text = client.get(url).send()?.error_for_status()?.text()?;
    let mut seq = None;
    let mut ts = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("sequenceNumber=") {
            seq = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("timestamp=") {
            ts = Some(v.trim().replace('\\', ""));
        }
    }
    Ok((seq.context("state.txt without sequenceNumber")?, ts))
}

fn diff_path(seq: u64) -> String {
    format!("{:03}/{:03}/{:03}", seq / 1_000_000, (seq / 1000) % 1000, seq % 1000)
}

/// Every element in an .osc file: (ref, tags) or (ref, None) when deleted.
fn parse_osc(bytes: &[u8]) -> Result<Vec<(OsmRef, Option<Tags>)>> {
    let mut reader = quick_xml::Reader::from_reader(BufReader::new(GzDecoder::new(bytes)));
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut deleting = false;
    let mut cur: Option<(OsmRef, Tags)> = None;
    loop {
        let ev = reader.read_event_into(&mut buf)?;
        let (start, empty) = match &ev {
            Event::Start(e) => (Some(e.clone()), false),
            Event::Empty(e) => (Some(e.clone()), true),
            _ => (None, false),
        };
        if let Some(e) = start {
            match e.name().as_ref() {
                b"delete" => deleting = true,
                b"create" | b"modify" => deleting = false,
                n @ (b"node" | b"way" | b"relation") => {
                    let id = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"id")
                        .and_then(|a| std::str::from_utf8(&a.value).ok()?.parse::<i64>().ok());
                    if let Some(id) = id {
                        let r = match n {
                            b"node" => OsmRef::node(id),
                            b"way" => OsmRef::way(id),
                            _ => OsmRef::relation(id),
                        };
                        if empty {
                            out.push((r, if deleting { None } else { Some(Tags::new()) }));
                        } else {
                            cur = Some((r, Tags::new()));
                        }
                    }
                }
                b"tag" => {
                    if let Some((_, tags)) = cur.as_mut() {
                        let (mut k, mut v) = (None, None);
                        for a in e.attributes().flatten() {
                            let val = a.unescape_value().map(|c| c.to_string()).ok();
                            match a.key.as_ref() {
                                b"k" => k = val,
                                b"v" => v = val,
                                _ => {}
                            }
                        }
                        if let (Some(k), Some(v)) = (k, v) {
                            tags.insert(k, v);
                        }
                    }
                }
                _ => {}
            }
        }
        match ev {
            Event::End(e) if matches!(e.name().as_ref(), b"node" | b"way" | b"relation") => {
                if let Some((r, tags)) = cur.take() {
                    out.push((r, if deleting { None } else { Some(tags) }));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

/// Brings the status file `path` up to date: new replication diffs, then the
/// OSM API for `check` (objects exported from this app).
pub fn update(
    pbf_path: &Path,
    path: &Path,
    index: &FileIndex,
    check: &[OsmRef],
    progress: ProgressFn,
) -> Result<UpdateReport> {
    let mut st = load_for(pbf_path, path).unwrap_or_default();
    st.extract = Some(extract_id(pbf_path));
    let header = pbf::header_replication(pbf_path);
    if st.replication_url.is_none() {
        if let Some((url, seq)) = &header {
            st.replication_url = Some(url.clone());
            st.sequence = Some(*seq);
        }
    }
    // Elements that had a wikidata tag in the extract: losing it matters too.
    let had: HashSet<OsmRef> = index.wikidata.values().flatten().copied().collect();
    let keep = |r: &OsmRef, tags: &Option<Tags>, st: &StatusFile| {
        match tags {
            None => had.contains(r) || st.changes.contains_key(r),
            Some(t) => !t.is_empty() || had.contains(r) || st.changes.contains_key(r),
        }
    };

    let mut diffs_applied = 0;
    if let (Some(url), Some(from)) = (st.replication_url.clone(), st.sequence) {
        let client = client()?;
        report(progress, "Checking the extract's update feed", None);
        let (latest, latest_ts) = read_state(&client, &format!("{url}/state.txt"))?;
        let total = latest.saturating_sub(from);
        for seq in from + 1..=latest {
            report(
                progress,
                &format!("Reading OSM changes {} of {total}", seq - from),
                Some((seq - from) as f32 / total.max(1) as f32),
            );
            let bytes = client
                .get(format!("{url}/{}.osc.gz", diff_path(seq)))
                .send()?
                .error_for_status()
                .with_context(|| format!("downloading diff {seq}"))?
                .bytes()?;
            for (r, tags) in parse_osc(&bytes)? {
                let tags = tags.map(|t| subset(&t));
                if keep(&r, &tags, &st) {
                    st.changes.insert(r, tags);
                }
            }
            st.sequence = Some(seq);
            diffs_applied += 1;
        }
        if diffs_applied > 0 || st.data_timestamp.is_none() {
            let (_, ts) = read_state(&client, &format!("{url}/{}.state.txt", diff_path(latest)))
                .unwrap_or((latest, latest_ts.clone()));
            st.data_timestamp = ts.or(latest_ts);
        }
    } else if check.is_empty() {
        bail!("this extract has no update feed in its header; only exported objects can be checked");
    }

    // The feed is a day behind; ask the API about what was exported from here.
    if !check.is_empty() {
        for (r, tags) in crate::export::current_tags(check, progress)? {
            st.changes.insert(r, tags.map(|t| subset(&t)));
        }
    }
    st.checked_at = crate::now_secs();
    save(path, &st)?;
    Ok(UpdateReport {
        diffs_applied,
        data_timestamp: st.data_timestamp.clone(),
        api_checked: check.len(),
        changed_elements: st.changes.len(),
    })
}

/// Rewrites the index's wikidata links with the changes.
pub fn apply_to_index(index: &mut FileIndex, st: &StatusFile) {
    let changed: HashSet<&OsmRef> = st.changes.keys().collect();
    for refs in index.wikidata.values_mut() {
        refs.retain(|r| !changed.contains(r));
    }
    index.wikidata.retain(|_, v| !v.is_empty());
    for (r, tags) in &st.changes {
        let Some(q) = tags.as_ref().and_then(|t| t.get("wikidata")) else { continue };
        for q in q.split(';').map(str::trim).filter(|q| q.starts_with('Q')) {
            index.wikidata.entry(q.to_string()).or_default().push(*r);
        }
    }
}

/// Replaces the wikidata-related tags of changed features; drops deleted ones.
pub fn apply_to_features(features: &mut Vec<Feature>, st: &StatusFile) {
    let by: HashMap<&OsmRef, &Option<Tags>> = st.changes.iter().collect();
    features.retain(|f| !matches!(by.get(&f.osm), Some(None)));
    for f in features.iter_mut() {
        if let Some(Some(tags)) = by.get(&f.osm) {
            f.tags.retain(|k, _| !relevant(k));
            f.tags.extend(tags.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn status_of_another_extract() {
        let dir = std::env::temp_dir().join(format!("bme-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (pbf, path) = (dir.join("x-latest.osm.pbf"), dir.join("x-latest.status.json"));
        std::fs::write(&pbf, b"old extract").unwrap();
        let st = super::StatusFile { extract: Some(super::extract_id(&pbf)), ..Default::default() };
        super::save(&path, &st).unwrap();
        assert!(super::load_for(&pbf, &path).is_some(), "its own extract");
        std::fs::write(&pbf, b"newer extract, same name").unwrap();
        assert!(super::load_for(&pbf, &path).is_none(), "a newer download");
        super::save(&path, &super::StatusFile::default()).unwrap();
        assert!(super::load_for(&pbf, &path).is_none(), "written before extracts were recorded");
        std::fs::remove_dir_all(dir).unwrap();
    }

    use super::*;
    use std::io::Write;

    #[test]
    fn paths() {
        assert_eq!(status_path(Path::new("/d/hungary-latest.osm.pbf")), PathBuf::from("/d/hungary-latest.status.json"));
        assert_eq!(diff_path(4964), "000/004/964");
    }

    #[test]
    fn applies_changes() {
        let mut ix = FileIndex {
            path: String::new(),
            size: 0,
            modified: 0,
            boundaries: vec![],
            wikidata: [("Q1".to_string(), vec![OsmRef::node(1)]), ("Q2".to_string(), vec![OsmRef::node(2)])].into(),
            timestamp: None,
        };
        let mut st = StatusFile::default();
        // n1 lost its tag, n3 was linked to Q2 since the extract, n2 deleted.
        st.changes.insert(OsmRef::node(1), Some(Tags::new()));
        st.changes.insert(OsmRef::node(3), Some([("wikidata".to_string(), "Q2".to_string())].into()));
        st.changes.insert(OsmRef::node(2), None);
        apply_to_index(&mut ix, &st);
        assert!(!ix.wikidata.contains_key("Q1"));
        assert_eq!(ix.wikidata["Q2"], vec![OsmRef::node(3)]);
    }

    #[test]
    fn parses_osc() {
        let xml = r#"<osmChange version="0.6">
          <modify><node id="1" version="2" lat="0" lon="0"><tag k="wikidata" v="Q5"/><tag k="name" v="A &amp; B"/></node></modify>
          <create><way id="2" version="1"><nd ref="1"/></way></create>
          <delete><relation id="3" version="4"/></delete>
        </osmChange>"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(xml.as_bytes()).unwrap();
        let out = parse_osc(&gz.finish().unwrap()).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, OsmRef::node(1));
        assert_eq!(out[0].1.as_ref().unwrap().get("name").unwrap(), "A & B");
        assert_eq!(out[1], (OsmRef::way(2), Some(Tags::new())));
        assert_eq!(out[2], (OsmRef::relation(3), None));
    }
}
