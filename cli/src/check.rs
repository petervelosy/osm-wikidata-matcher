//! `bme check <file.pbf> [regressions.json]`: runs the test areas the way the
//! app does (fresh answers, OSM edits since the extract, the app's status
//! file) and checks each expectation written down from the anomaly catalogue
//! (docs/BUSINESS-LOGIC.md § 8). A fix that a later change undoes shows up here.
//!
//! An expectation, in `regressions.json`:
//!
//! - `row`: the catalogue row; `area`: the relation (`r1372090`); `note`: what it guards.
//! - `item` with `object` (one id or a list): the item is linked to one of them, or one of them is its best
//!   candidate; with `"suggested": true` it must also be suggested. `status` alone: its status
//!   (`Demolished`, `Ambiguous`, …). `not_object`: never its best candidate. `twin`: flagged as a likely
//!   duplicate of that item (passes once the items are merged and it is gone).
//! - `category` with `object`: the category's objects hold one of them, or one of them now carries the
//!   category or its item (done since); a category made into an item since is checked as that item.
//!   `not_object`: the category's objects do not hold it (also passes when
//!   the category is gone). `existing`: the item offered for it. `created`: analysed as a category the
//!   mapper made into an item, as the app does.
//! - `find_area` with `area`: the area search finds that relation by this name, or a place mapped only as a
//!   node by this name whose smallest administrative boundary around it is that relation.
//! - `open`: a known failure, not fixed yet: reported, not counted; says FIXED when it starts to pass.

use anyhow::{Context, Result};
use matcher_core::matching::Session;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

enum Outcome {
    Pass(String),
    Fail(String),
}

fn strs(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

fn item_check(s: &Session, c: &Value, q: &str) -> Outcome {
    let Some(it) = s.items.iter().find(|i| i.item.qid == q) else {
        if c["twin"].is_string() {
            return Outcome::Pass(format!("{q} is gone: merged since"));
        }
        return Outcome::Fail(format!("{q} is not among the area's items"));
    };
    if let Some(t) = c["twin"].as_str() {
        if !it.twins.iter().any(|w| w.qid == t) {
            return Outcome::Fail(format!("not flagged as a duplicate of {t} (twins {:?})", it.twins.iter().map(|w| &w.qid).collect::<Vec<_>>()));
        }
    }
    let status = format!("{:?}", it.status);
    let best = it.candidates.first().map(|c| c.primary.to_string());
    let linked: Vec<String> = it.linked.iter().map(|r| r.to_string()).collect();
    let seen = format!("{status}, best {}, linked {:?}", best.as_deref().unwrap_or("none"), linked);
    if let Some(want) = c["status"].as_str() {
        if status != want {
            return Outcome::Fail(format!("status {status}, not {want} ({seen})"));
        }
    }
    if let Some(no) = c["not_object"].as_str() {
        if best.as_deref() == Some(no) && status != "Demolished" && status != "Excluded" {
            return Outcome::Fail(format!("{no} is its best candidate ({seen})"));
        }
    }
    let want = strs(&c["object"]);
    if !want.is_empty() {
        if linked.iter().any(|l| want.contains(l)) {
            return Outcome::Pass(format!("linked to {}", linked.join(", ")));
        }
        if !best.as_ref().is_some_and(|b| want.contains(b)) {
            return Outcome::Fail(format!("expected {} ({seen})", want.join(" or ")));
        }
        if c["suggested"].as_bool() == Some(true) && status != "Suggested" {
            return Outcome::Fail(format!("{} is best but not suggested ({seen})", best.unwrap_or_default()));
        }
    }
    Outcome::Pass(seen)
}

fn category_check(s: &Session, c: &Value, title: &str) -> Outcome {
    let n = s.new_items.iter().find(|n| n.category == title);
    let objects: Vec<String> = n.map(|n| n.objects.iter().map(|r| r.to_string()).collect()).unwrap_or_default();
    if let Some(no) = c["not_object"].as_str() {
        if objects.iter().any(|o| o == no) {
            return Outcome::Fail(format!("its objects hold {no}"));
        }
        if n.is_none() {
            return Outcome::Pass("not offered".into());
        }
    }
    let want = strs(&c["object"]);
    if !want.is_empty() {
        if objects.iter().any(|o| want.contains(o)) {
            return Outcome::Pass(format!("objects {}", objects.join(", ")));
        }
        // Done since: the object carries the category, or its item.
        let qids: Vec<String> = n.map(|n| n.existing.iter().map(|e| e.qid.clone()).collect()).unwrap_or_default();
        let done = s.features.iter().find(|(r, f)| {
            want.contains(&r.to_string())
                && (f.tags.get("wikimedia_commons").is_some_and(|v| v == &format!("Category:{title}"))
                    || f.tags.get("wikidata").is_some_and(|q| qids.contains(q)))
        });
        if let Some((r, _)) = done {
            return Outcome::Pass(format!("{r} carries it now"));
        }
        let Some(_) = n else {
            // Made into an item since: the item takes the category's place in matching.
            return match matcher_core::wikimedia::item_of_category(title) {
                Some(q) => match item_check(s, &serde_json::json!({ "object": want }), &q) {
                    Outcome::Pass(m) => Outcome::Pass(format!("its item {q} now: {m}")),
                    Outcome::Fail(m) => Outcome::Fail(format!("its item {q} now: {m}")),
                },
                None => Outcome::Fail("the category is not among the area's categories".into()),
            };
        };
        return Outcome::Fail(format!("expected {}, its objects: {:?}", want.join(" or "), objects));
    }
    if let Some(q) = c["existing"].as_str() {
        let Some(n) = n else {
            // Connected since: to the item expected, or not.
            return match matcher_core::wikimedia::item_of_category(title) {
                Some(have) if have == q => Outcome::Pass(format!("connected to {q} now")),
                Some(have) => Outcome::Fail(format!("connected to {have}, not {q}")),
                None => Outcome::Fail("the category is not among the area's categories".into()),
            };
        };
        let offered: Vec<&str> = n.existing.iter().map(|e| e.qid.as_str()).collect();
        if !offered.contains(&q) {
            return Outcome::Fail(format!("{q} not offered (offered: {offered:?})"));
        }
        return Outcome::Pass(format!("{q} offered"));
    }
    match n {
        Some(_) => Outcome::Pass("offered".into()),
        None => Outcome::Fail("the category is not among the area's categories".into()),
    }
}

/// The app's status file for this extract, else the one beside it.
fn status_file(pbf: &Path) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let name = pbf.file_stem().map(|s| format!("{}.json", s.to_string_lossy().trim_end_matches(".osm").to_owned() + ".status")).unwrap_or_default();
    let app = PathBuf::from(home).join("Library/Application Support/com.basilical.mapenricher/status").join(name);
    if app.exists() {
        app
    } else {
        matcher_core::status::status_path(pbf)
    }
}

pub fn run(pbf: &Path, file: &Path, cache: &Path, progress: matcher_core::model::ProgressFn) -> Result<bool> {
    let text = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let checks: Vec<Value> = serde_json::from_str::<Value>(&text)?["checks"].as_array().cloned().unwrap_or_default();
    let ix = matcher_core::load_index(pbf, cache, progress)?;
    let mut by_area: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for c in &checks {
        by_area.entry(c["area"].as_str().unwrap_or("").to_string()).or_default().push(c);
    }
    let (mut passed, mut failed, mut open, mut fixed) = (0, 0, 0, 0);
    let status = status_file(pbf);
    for (area, list) in &by_area {
        let rel: i64 = area.trim_start_matches('r').parse().with_context(|| format!("area {area}"))?;
        let mut session = None;
        let needs_run = list.iter().any(|c| c["find_area"].is_null());
        if needs_run {
            let created = list.iter().filter(|c| c["created"].as_bool() == Some(true)).filter_map(|c| c["category"].as_str().map(String::from)).collect();
            let opts = matcher_core::AnalyzeOptions { relation_id: rel, radius_m: 1000.0, primary_lang: None, by_name: false, created, fresh: true };
            eprintln!("Analysing {area}…");
            session = Some(matcher_core::analyze(pbf, &ix, &status, cache, &opts, progress)?);
        }
        let name = session.as_ref().map(|s| s.area.name.clone()).unwrap_or_else(|| area.clone());
        for c in list {
            let what;
            let outcome = if let Some(n) = c["find_area"].as_str() {
                what = format!("area \"{n}\"");
                let key = matcher_core::text::normalize(n);
                let hit = ix.boundaries.iter().any(|b| {
                    b.id == rel && std::iter::once(&b.name).chain(&b.other_names).any(|x| matcher_core::text::normalize(x) == key)
                });
                // Or a place mapped only as a node, analysed as the boundary around it.
                let place = || -> Result<Option<String>> {
                    for p in ix.places.iter().filter(|p| std::iter::once(&p.name).chain(&p.other_names).any(|x| matcher_core::text::normalize(x) == key)) {
                        if matcher_core::pbf::boundaries_around(pbf, p.coord, progress)?.first().is_some_and(|b| b.0 == rel) {
                            return Ok(Some(format!("finds n{} in r{rel}", p.id)));
                        }
                    }
                    Ok(None)
                };
                if hit {
                    Outcome::Pass(format!("finds r{rel}"))
                } else if let Some(found) = place()? {
                    Outcome::Pass(found)
                } else {
                    Outcome::Fail(format!("does not find r{rel}"))
                }
            } else if let Some(q) = c["item"].as_str() {
                what = q.to_string();
                item_check(session.as_ref().unwrap(), c, q)
            } else if let Some(t) = c["category"].as_str() {
                what = format!("Category:{t}");
                category_check(session.as_ref().unwrap(), c, t)
            } else {
                what = "?".into();
                Outcome::Fail("no item, category or find_area".into())
            };
            let row = c["row"].as_u64().map(|r| format!("#{r}")).unwrap_or_default();
            let is_open = c["open"].as_bool() == Some(true);
            let (tag, why) = match (&outcome, is_open) {
                (Outcome::Pass(w), false) => {
                    passed += 1;
                    ("PASS ", w)
                }
                (Outcome::Fail(w), false) => {
                    failed += 1;
                    ("FAIL ", w)
                }
                (Outcome::Pass(w), true) => {
                    fixed += 1;
                    ("FIXED", w)
                }
                (Outcome::Fail(w), true) => {
                    open += 1;
                    ("OPEN ", w)
                }
            };
            println!("{tag} {row:>4} {name}: {what}: {why}");
            if failed > 0 && matches!(outcome, Outcome::Fail(_)) && !is_open {
                if let Some(n) = c["note"].as_str() {
                    println!("             guards: {n}");
                }
            }
        }
    }
    println!("{passed} passed, {failed} failed, {open} open, {fixed} open ones now pass");
    Ok(failed == 0)
}
