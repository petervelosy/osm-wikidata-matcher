//! What changed on OSM since the extract was cut, kept in a status file: next
//! to the .pbf for the CLI ("hungary-latest.osm.pbf" ->
//! "hungary-latest.status.json"), in its data folder for the app, which the
//! sandbox keeps out of the extract's folder.
//!
//! Sources: the extract's replication feed (Geofabrik daily diffs; every
//! mapper's edits, a day behind), then OSM's own hourly and minutely diffs
//! from where the feed ends to now, and the OSM API for the objects exported
//! from this app (immediate).

use crate::model::*;
use crate::pbf::{self, FileIndex};
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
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
    /// Edits newer than the feed, from the planet's diffs and the API. They
    /// override `changes`, and each is dropped once the feed has caught up
    /// with it: the planet's diffs are worldwide, so only the gap is kept.
    #[serde(default)]
    pub recent: BTreeMap<OsmRef, Recent>,
    /// Data time the planet's diffs were read to.
    #[serde(default)]
    pub recent_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    /// The wikidata-related tags, None when deleted.
    pub tags: Option<Tags>,
    /// When the element got this state ("2026-11-21T10:00:00Z").
    pub at: String,
}

impl StatusFile {
    /// Data time of the newest OSM edits taken in.
    pub fn edits_to(&self) -> Option<String> {
        self.data_timestamp.clone().max(self.recent_to.clone())
    }

    /// `changes` with `recent` over them.
    fn merged(&self) -> BTreeMap<&OsmRef, &Option<Tags>> {
        let mut m: BTreeMap<&OsmRef, &Option<Tags>> = self.changes.iter().collect();
        m.extend(self.recent.iter().map(|(r, e)| (r, &e.tags)));
        m
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateReport {
    pub diffs_applied: u64,
    /// Planet diff files read for the time since the feed.
    pub recent_diffs: u64,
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

/// An element in an .osc file.
#[derive(Debug, PartialEq)]
pub(crate) struct OscElement {
    pub(crate) r: OsmRef,
    /// None when deleted.
    pub(crate) tags: Option<Tags>,
    pub(crate) at: Option<String>,
    pub(crate) version: u64,
    /// A node's (lat, lon).
    pub(crate) pos: Option<(f64, f64)>,
    /// A way's nodes.
    pub(crate) nds: Vec<i64>,
    /// A relation's members and their roles.
    pub(crate) members: Vec<(OsmRef, String)>,
}

/// Every element in a gzipped .osc file.
fn parse_osc(bytes: &[u8]) -> Result<Vec<OscElement>> {
    parse_osc_from(BufReader::new(GzDecoder::new(bytes)))
}

/// Every element in an osmChange document (a changeset's download).
pub(crate) fn parse_osc_from(input: impl std::io::BufRead) -> Result<Vec<OscElement>> {
    let mut reader = quick_xml::Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut deleting = false;
    let mut cur: Option<OscElement> = None;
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
                    let (mut id, mut at, mut lat, mut lon, mut version) = (None, None, None, None, 0);
                    for a in e.attributes().flatten() {
                        let v = std::str::from_utf8(&a.value).ok();
                        match a.key.as_ref() {
                            b"id" => id = v.and_then(|v| v.parse::<i64>().ok()),
                            b"version" => version = v.and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
                            b"timestamp" => at = v.map(String::from),
                            b"lat" => lat = v.and_then(|v| v.parse::<f64>().ok()),
                            b"lon" => lon = v.and_then(|v| v.parse::<f64>().ok()),
                            _ => {}
                        }
                    }
                    if let Some(id) = id {
                        let r = match n {
                            b"node" => OsmRef::node(id),
                            b"way" => OsmRef::way(id),
                            _ => OsmRef::relation(id),
                        };
                        let el = OscElement {
                            r,
                            tags: (!deleting).then(Tags::new),
                            at,
                            version,
                            pos: lat.zip(lon),
                            nds: Vec::new(),
                            members: Vec::new(),
                        };
                        if empty {
                            out.push(el);
                        } else {
                            cur = Some(el);
                        }
                    }
                }
                b"nd" => {
                    let r = e.attributes().flatten().find(|a| a.key.as_ref() == b"ref");
                    if let (Some(c), Some(id)) = (cur.as_mut(), r.and_then(|a| std::str::from_utf8(&a.value).ok()?.parse().ok())) {
                        c.nds.push(id);
                    }
                }
                b"member" => {
                    let (mut t, mut id, mut role) = (None, None, String::new());
                    for a in e.attributes().flatten() {
                        let v = std::str::from_utf8(&a.value).ok();
                        match a.key.as_ref() {
                            b"type" => t = v.map(String::from),
                            b"ref" => id = v.and_then(|v| v.parse::<i64>().ok()),
                            b"role" => role = a.unescape_value().map(|c| c.to_string()).unwrap_or_default(),
                            _ => {}
                        }
                    }
                    let r = match (t.as_deref(), id) {
                        (Some("node"), Some(id)) => Some(OsmRef::node(id)),
                        (Some("way"), Some(id)) => Some(OsmRef::way(id)),
                        (Some("relation"), Some(id)) => Some(OsmRef::relation(id)),
                        _ => None,
                    };
                    if let (Some(c), Some(r)) = (cur.as_mut(), r) {
                        c.members.push((r, role));
                    }
                }
                b"tag" => {
                    if let Some(tags) = cur.as_mut().and_then(|c| c.tags.as_mut()) {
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
                if let Some(el) = cur.take() {
                    out.push(el);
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
            for el in parse_osc(&bytes)? {
                let tags = el.tags.map(|t| subset(&t));
                if keep(&el.r, &tags, &st) {
                    st.changes.insert(el.r, tags);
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

    // The feed is a day behind: the planet's diffs cover the rest. What the
    // feed now covers is dropped from them.
    let mut recent_diffs = 0;
    if let Some(feed_to) = st.data_timestamp.clone() {
        st.recent.retain(|_, e| e.at > feed_to);
        let from = st.recent_to.clone().filter(|t| *t > feed_to).unwrap_or(feed_to.clone());
        let bbox = pbf::header_bbox(pbf_path);
        let client = client()?;
        recent_diffs = read_planet(&client, &from, progress, |el| {
            let tags = el.tags.map(|t| subset(&t));
            let outside = match (el.pos, bbox) {
                (Some((lat, lon)), Some((s, w, n, e))) => !(s..=n).contains(&lat) || !(w..=e).contains(&lon),
                _ => false,
            };
            // The first hour starts before the feed's end; the feed has those.
            let at = el.at.unwrap_or_default();
            if at <= feed_to || outside || !keep(&el.r, &tags, &st) || st.recent.get(&el.r).is_some_and(|e| e.at >= at) {
                return;
            }
            st.recent.insert(el.r, Recent { tags, at });
        })
        .map(|(n, to)| {
            st.recent_to = Some(to);
            n
        })?;
    }

    // Ask the API about what was exported from here: current to the second.
    if !check.is_empty() {
        let now = iso(crate::now_secs() as i64);
        for (r, tags) in crate::export::current_tags(check, progress)? {
            st.recent.insert(r, Recent { tags: tags.map(|t| subset(&t)), at: now.clone() });
        }
    }
    st.checked_at = crate::now_secs();
    save(path, &st)?;
    Ok(UpdateReport {
        diffs_applied,
        recent_diffs,
        data_timestamp: st.edits_to(),
        api_checked: check.len(),
        changed_elements: st.merged().len(),
    })
}

const PLANET: &str = "https://planet.openstreetmap.org/replication";
/// Beyond this the feed itself is stuck; hours of worldwide diffs would not help.
const MAX_GAP_HOURS: i64 = 72;

/// Reads the planet's diffs from data time `from` to now: whole hours, then
/// the minutes since the last hour. `each` gets every element; overlaps are
/// left to it. Returns the files read and the data time reached.
fn read_planet(
    client: &reqwest::blocking::Client,
    from: &str,
    progress: ProgressFn,
    mut each: impl FnMut(OscElement),
) -> Result<(u64, String)> {
    let from_s = parse_iso(from).context("feed time")?;
    let (hour, hour_ts) = read_state(client, &format!("{PLANET}/hour/state.txt"))?;
    let (minute, minute_ts) = read_state(client, &format!("{PLANET}/minute/state.txt"))?;
    let hour_s = hour_ts.as_deref().and_then(parse_iso).context("planet hour state without time")?;
    let minute_s = minute_ts.as_deref().and_then(parse_iso).context("planet minute state without time")?;
    if minute_s - from_s > MAX_GAP_HOURS * 3600 {
        bail!("the extract's update feed ends at {from}; download a newer extract");
    }
    // Hour diff h holds (time(h) - 1 h, time(h)]; minute diffs likewise.
    let mut files: Vec<String> = Vec::new();
    if hour_s > from_s {
        let first = hour - ((hour_s - from_s) / 3600) as u64;
        files.extend((first..=hour).map(|h| format!("{PLANET}/hour/{}.osc.gz", diff_path(h))));
    }
    let start = hour_s.max(from_s);
    if minute_s > start {
        let first = minute - ((minute_s - start) / 60) as u64;
        files.extend((first..=minute).map(|m| format!("{PLANET}/minute/{}.osc.gz", diff_path(m))));
    }
    let total = files.len();
    for (i, url) in files.iter().enumerate() {
        report(progress, &format!("Reading today's OSM changes {} of {total}", i + 1), Some(i as f32 / total as f32));
        let bytes = client.get(url).send()?.error_for_status().with_context(|| format!("downloading {url}"))?.bytes()?;
        parse_osc(&bytes)?.into_iter().for_each(&mut each);
    }
    Ok((total as u64, minute_ts.unwrap_or_default()))
}

/// "2026-11-21T10:00:00Z" -> Unix seconds.
pub(crate) fn parse_iso(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let secs = n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?;
    // Days-from-civil (Howard Hinnant), the inverse of pbf::format_unix.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + secs)
}

/// Unix seconds -> "2026-11-21T10:00:00Z".
pub(crate) fn iso(secs: i64) -> String {
    let label = pbf::format_unix(secs); // "2026-11-21 10:00 UTC"
    format!("{}T{}:{:02}Z", &label[..10], &label[11..16], secs.rem_euclid(60))
}

/// Rewrites the index's wikidata links with the changes.
pub fn apply_to_index(index: &mut FileIndex, st: &StatusFile) {
    let merged = st.merged();
    let changed: HashSet<&OsmRef> = merged.keys().copied().collect();
    for refs in index.wikidata.values_mut() {
        refs.retain(|r| !changed.contains(r));
    }
    index.wikidata.retain(|_, v| !v.is_empty());
    for (r, tags) in merged {
        let Some(q) = tags.as_ref().and_then(|t| t.get("wikidata")) else { continue };
        for q in q.split(';').map(str::trim).filter(|q| q.starts_with('Q')) {
            index.wikidata.entry(q.to_string()).or_default().push(*r);
        }
    }
}

/// Replaces the wikidata-related tags of changed features; drops deleted ones.
pub fn apply_to_features(features: &mut Vec<Feature>, st: &StatusFile) {
    let by = st.merged();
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
            places: vec![],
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
    fn recent_edits_override_the_feed() {
        let mut ix = FileIndex {
            path: String::new(),
            size: 0,
            modified: 0,
            boundaries: vec![],
            wikidata: [("Q1".to_string(), vec![OsmRef::node(1)])].into(),
            timestamp: None,
            places: vec![],
        };
        let mut st = StatusFile::default();
        // The feed still has n1 on Q1; today it moved to Q7.
        st.changes.insert(OsmRef::node(1), Some([("wikidata".to_string(), "Q1".to_string())].into()));
        let tags = Some([("wikidata".to_string(), "Q7".to_string())].into());
        st.recent.insert(OsmRef::node(1), Recent { tags, at: "2026-11-21T10:00:00Z".into() });
        apply_to_index(&mut ix, &st);
        assert!(!ix.wikidata.contains_key("Q1"));
        assert_eq!(ix.wikidata["Q7"], vec![OsmRef::node(1)]);
    }

    #[test]
    fn iso_times() {
        for t in ["2026-11-21T10:00:00Z", "2024-02-29T23:59:59Z", "1970-01-01T00:00:00Z"] {
            assert_eq!(iso(parse_iso(t).unwrap()), t);
        }
        assert_eq!(parse_iso("2026-11-20T21:21:21Z").unwrap() - parse_iso("2026-11-20T20:21:21Z").unwrap(), 3600);
    }

    #[test]
    fn parses_osc() {
        let xml = r#"<osmChange version="0.6">
          <modify><node id="1" version="2" timestamp="2026-11-21T10:00:00Z" lat="47.5" lon="19.0"><tag k="wikidata" v="Q5"/><tag k="name" v="A &amp; B"/></node></modify>
          <create><way id="2" version="1"><nd ref="1"/></way></create>
          <delete><relation id="3" version="4"/></delete>
        </osmChange>"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(xml.as_bytes()).unwrap();
        let out = parse_osc(&gz.finish().unwrap()).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].r, OsmRef::node(1));
        assert_eq!(out[0].tags.as_ref().unwrap().get("name").unwrap(), "A & B");
        assert_eq!(out[0].at.as_deref(), Some("2026-11-21T10:00:00Z"));
        assert_eq!(out[0].pos, Some((47.5, 19.0)));
        assert_eq!((out[1].r, out[1].tags.clone()), (OsmRef::way(2), Some(Tags::new())));
        assert_eq!((out[1].nds.clone(), out[0].version), (vec![1], 2));
        assert_eq!((out[2].r, out[2].tags.clone()), (OsmRef::relation(3), None));
    }
}
