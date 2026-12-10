//! Command-line front end over the same core the app uses.
//!
//!   bme boundaries <file.pbf> [name filter]
//!   bme status <file.pbf>
//!   bme features <file.pbf> <relation id> key=value
//!   bme commons <file name>
//!   bme match <file.pbf> <relation id> [--lang hu] [--by-name] [--tags] [--json out.json] [--radius 1000]
//!   (a route relation instead of a boundary: the strip --radius metres either side)
//!   bme export <file.pbf> <relation id> <out.osm> [--min-score 0.85] [--limit N] [--enrich | --secondary]
//!   bme check <file.pbf> [regressions.json]   (the anomaly catalogue's expectations on the test areas)

mod check;

use anyhow::{bail, Context, Result};
use matcher_core::matching::ItemStatus;
use matcher_core::model::Progress;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn cache_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Caches/com.basilical.mapenricher")
}

fn progress(p: Progress) {
    match p.fraction {
        Some(f) if f > 0.0 && f < 1.0 => {}
        Some(f) => eprintln!("  {} {:.0}%", p.stage, f * 100.0),
        None => eprintln!("  {}", p.stage),
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

/// For a route relation: metres either side of it (--radius, default 1000).
fn radius(args: &[String]) -> Result<f64> {
    Ok(flag(args, "--radius").map(|s| s.parse()).transpose()?.unwrap_or(1000.0))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    let t0 = Instant::now();
    match cmd {
        "check" => {
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let file = PathBuf::from(args.get(2).map(String::as_str).unwrap_or("regressions.json"));
            let ok = check::run(pbf, &file, &cache_dir(), &progress)?;
            eprintln!("({:.0}s)", t0.elapsed().as_secs_f32());
            if !ok {
                std::process::exit(1);
            }
        }
        "boundaries" => {
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let ix = matcher_core::load_index(pbf, &cache_dir(), &progress)?;
            let filter = args.get(2).map(|s| matcher_core::text::normalize(s));
            for b in &ix.boundaries {
                if let Some(f) = &filter {
                    if !std::iter::once(&b.name).chain(&b.other_names).any(|n| matcher_core::text::normalize(n).contains(f.as_str())) {
                        continue;
                    }
                }
                println!(
                    "r{}\t{}\t{}\t{}",
                    b.id,
                    b.name,
                    match &b.route {
                        Some(r) => format!("route={r}"),
                        None => format!("admin_level={}", b.admin_level.as_deref().unwrap_or("-")),
                    },
                    b.wikidata.as_deref().unwrap_or("-")
                );
            }
            eprintln!(
                "{} boundaries, {} wikidata tags in file, extract {}",
                ix.boundaries.len(),
                ix.wikidata.len(),
                ix.timestamp.as_deref().unwrap_or("?")
            );
        }
        "status" => {
            // bme status <pbf> : fetch OSM changes since the extract into <name>.status.json
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let ix = matcher_core::load_index(pbf, &cache_dir(), &progress)?;
            let r = matcher_core::status::update(pbf, &matcher_core::status::status_path(pbf), &ix, &[], &progress)?;
            eprintln!(
                "{} feed and {} planet diffs applied, data up to {}, {} changed elements tracked in {}",
                r.diffs_applied,
                r.recent_diffs,
                r.data_timestamp.as_deref().unwrap_or("?"),
                r.changed_elements,
                matcher_core::status::status_path(pbf).display()
            );
        }
        "streets" => {
            // bme streets <pbf> <relation> : street relations and how their ways are tagged
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let rel: i64 = args.get(2).context("missing relation id")?.trim_start_matches('r').parse()?;
            let area = matcher_core::pbf::load_area(pbf, rel, radius(&args)?, &progress)?;
            let fs = matcher_core::pbf::extract_features(pbf, &area, &progress)?;
            let by: std::collections::HashMap<_, _> = fs.iter().map(|f| (f.osm, f)).collect();
            for f in fs.iter().filter(|f| f.is_street_relation()) {
                let ways: Vec<_> = f.street_ways.iter().filter_map(|w| by.get(&matcher_core::model::OsmRef::way(*w))).collect();
                let count = |k: &str| ways.iter().filter(|w| w.tags.contains_key(k)).count();
                let t = |k: &str| f.tags.get(k).map(|s| s.as_str()).unwrap_or("-");
                println!(
                    "{}	{}	wikidata={}	etym={}	ways={}	ways_wikidata={}	ways_etym={}",
                    f.osm, t("name"), t("wikidata"), t("name:etymology:wikidata"),
                    ways.len(), count("wikidata"), count("name:etymology:wikidata")
                );
            }
        }
        "commons" => {
            // bme commons <file name> : the image's visible Commons categories
            let file = args.get(1).context("missing file name")?;
            let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir()))?;
            for c in matcher_core::commons::image_categories(&sparql, file)? {
                println!("Category:{c}");
            }
        }
        "articles" => {
            // bme articles <pbf> <relation> [--lang hu] : Wikipedia articles in the area without a Wikidata item
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let rel: i64 = args.get(2).context("missing relation id")?.trim_start_matches('r').parse()?;
            let lang = flag(&args, "--lang").unwrap_or_else(|| "hu".into());
            let area = matcher_core::pbf::load_area(pbf, rel, radius(&args)?, &progress)?;
            let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir()))?;
            let all = matcher_core::wikidata::area_article_count(&sparql, &lang, &area, &progress)?;
            let none = matcher_core::wikidata::unconnected_articles(&sparql, &lang, &area, &progress)?;
            eprintln!("{}: {lang}wiki, {all} articles with a point in the area, {} without an item", area.name, none.len());
            for (t, c) in none {
                println!("{t}\t{:.5},{:.5}", c[1], c[0]);
            }
        }
        "features" => {
            // bme features <pbf> <relation> key=value : objects in the area with that tag
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let rel: i64 = args.get(2).context("missing relation id")?.trim_start_matches('r').parse()?;
            let (k, v) = args.get(3).context("missing key=value")?.split_once('=').context("expected key=value")?;
            let area = matcher_core::pbf::load_area(pbf, rel, radius(&args)?, &progress)?;
            for f in matcher_core::pbf::extract_features(pbf, &area, &progress)? {
                if f.tags.get(k).is_some_and(|x| v == "*" || x == v) {
                    let t = |key: &str| f.tags.get(key).map(|s| s.as_str()).unwrap_or("-");
                    println!("{}\tref={}\tname={}\twikidata={}", f.osm, t("ref"), t("name"), t("wikidata"));
                }
            }
        }
        "match" | "export" => {
            let pbf = Path::new(args.get(1).context("missing pbf path")?);
            let rel: i64 = args.get(2).context("missing relation id")?.trim_start_matches('r').parse()?;
            let ix = matcher_core::load_index(pbf, &cache_dir(), &progress)?;
            let opts = matcher_core::AnalyzeOptions { relation_id: rel, radius_m: radius(&args)?, primary_lang: flag(&args, "--lang"),
                by_name: args.iter().any(|a| a == "--by-name"),
                // --decisions <dir>: the app's data folder, for the categories made into items there.
                created: flag(&args, "--decisions")
                    .map(|d| {
                        matcher_core::Decisions::load(Path::new(&d))
                            .0
                            .items
                            .into_iter()
                            .filter(|(_, d)| d.kind == matcher_core::DecisionKind::Created)
                            .filter_map(|(k, _)| k.strip_prefix("Category:").map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                // As the app does; without it, answers up to a day old are reused.
                fresh: args.iter().any(|a| a == "--fresh"),
            };
            let s = matcher_core::analyze(pbf, &ix, &matcher_core::status::status_path(pbf), &cache_dir(), &opts, &progress)?;
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for it in &s.items {
                *counts.entry(format!("{:?}", it.status)).or_default() += 1;
            }
            eprintln!(
                "{}: {} OSM features, {} Wikidata items, language {}: {:?} ({:.1}s)",
                s.area.name,
                s.feature_count,
                s.items.len(),
                s.primary_lang,
                counts,
                t0.elapsed().as_secs_f32()
            );
            if let Some(out) = flag(&args, "--json") {
                std::fs::write(&out, serde_json::to_vec_pretty(&s)?)?;
            }
            if args.iter().any(|a| a == "--tags") {
                // Secondary tags found from OSM names and text tags.
                for t in &s.tag_suggestions {
                    let c = &t.candidates[0];
                    let name = s.features.get(&t.primary).and_then(|f| f.name()).unwrap_or("");
                    println!(
                        "{}\t{}\t{}\t{:?}:{}\t{} {} ({:.2})\t+{} more\t{}",
                        t.primary,
                        if t.confident { "sure" } else { "unsure" },
                        t.key,
                        t.source,
                        t.text,
                        c.qid,
                        c.label,
                        c.score,
                        t.candidates.len() - 1,
                        name
                    );
                }
                return Ok(());
            }
            if cmd == "match" {
                for it in &s.items {
                    let best = it.candidates.first();
                    println!(
                        "{}\t{:?}\t{}\t{}\t{}\t{}\t{}",
                        it.item.qid,
                        it.status,
                        if it.item.coords.is_empty() { "nocoord" } else { "coord" },
                        it.item.label.as_deref().unwrap_or("?"),
                        it.class_labels.join(", "),
                        best.map(|c| format!("{} {:.2}", c.primary, c.score)).unwrap_or_default(),
                        best.and_then(|c| s.features.get(&c.primary))
                            .and_then(|f| f.name())
                            .unwrap_or("")
                    );
                }
            } else {
                let out = PathBuf::from(args.get(3).context("missing output path")?);
                let min: f64 = flag(&args, "--min-score").map(|s| s.parse()).transpose()?.unwrap_or(0.85);
                let limit: usize = flag(&args, "--limit").map(|s| s.parse()).transpose()?.unwrap_or(usize::MAX);
                let enrich = args.iter().any(|a| a == "--enrich");
                let secondary = args.iter().any(|a| a == "--secondary");
                let edits: Vec<_> = if secondary {
                    // Confident secondary tags found from OSM names and text tags.
                    s.tag_suggestions
                        .iter()
                        .filter(|t| t.confident)
                        .take(limit)
                        .map(|t| matcher_core::export::Edit {
                            qid: t.id.clone(),
                            item: None,
                            members: t.members.clone(),
                            tags: [(t.key.clone(), t.candidates[0].qid.clone())].into(),
                        })
                        .collect()
                } else if enrich {
                    // Missing tags on objects that already carry the item's wikidata.
                    s.items
                        .iter()
                        .filter(|i| i.status == ItemStatus::Linked && !i.missing.is_empty())
                        .map(|i| matcher_core::export::Edit {
                            qid: i.item.qid.clone(),
                            item: (i.kind != matcher_core::matching::ItemKind::Company).then(|| i.item.qid.clone()),
                            members: i.targets.clone(),
                            tags: i
                                .proposed
                                .iter()
                                .filter(|p| p.default_on && i.missing.contains(&p.key))
                                .map(|p| (p.key.clone(), p.value.clone()))
                                .collect(),
                        })
                        .filter(|e| !e.tags.is_empty())
                        .take(limit)
                        .collect()
                } else {
                    s.items
                        .iter()
                        .filter(|i| i.status == ItemStatus::Suggested && i.candidates[0].score >= min)
                        .take(limit)
                        .map(|i| matcher_core::export::Edit {
                            qid: i.item.qid.clone(),
                            item: (i.kind != matcher_core::matching::ItemKind::Company).then(|| i.item.qid.clone()),
                            members: i.candidates[0].members.clone(),
                            tags: i.proposed.iter().filter(|p| p.default_on).map(|p| (p.key.clone(), p.value.clone())).collect(),
                        })
                        .collect()
                };
                if edits.is_empty() {
                    bail!("no suggestion reaches score {min}");
                }
                let r = matcher_core::export::export_josm(&edits, &out, &progress)?;
                eprintln!("wrote {} modified elements to {}", r.modified, r.path);
                for k in &r.kept {
                    eprintln!("  kept: {} {} {}", k.qid, k.osm, k.reason);
                }
                for k in &r.skipped {
                    eprintln!("  skipped: {} {} {}", k.qid, k.osm, k.reason);
                }
            }
        }
        _ => bail!("usage: bme boundaries <pbf> [filter] | bme match <pbf> <relation> [--decisions <app data dir>] [--fresh] | bme check <pbf> [regressions.json] | bme export <pbf> <relation> <out.osm> | bme articles <pbf> <relation> [--lang xx]"),
    }
    Ok(())
}
