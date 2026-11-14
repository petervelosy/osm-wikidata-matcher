use matcher_core::export::{Edit, ExportReport};
use matcher_core::matching::Session;
use matcher_core::model::{BoundaryInfo, OsmRef, Progress};
use matcher_core::pbf::FileIndex;
use matcher_core::{Decision, DecisionKind, Decisions};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Default)]
struct AppState {
    pbf: Option<PathBuf>,
    index: Option<Arc<FileIndex>>,
    decisions: Decisions,
    data_dir: PathBuf,
    cache_dir: PathBuf,
}

type Shared = Mutex<AppState>;

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    last_pbf: Option<String>,
    last_relation: Option<i64>,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

fn load_settings(data_dir: &Path) -> Settings {
    std::fs::read(settings_path(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_settings(data_dir: &Path, f: impl FnOnce(&mut Settings)) {
    let mut s = load_settings(data_dir);
    f(&mut s);
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(settings_path(data_dir), serde_json::to_vec_pretty(&s).unwrap_or_default());
}

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn emitter(app: &AppHandle) -> impl Fn(Progress) + Sync + Send + 'static {
    let app = app.clone();
    move |p: Progress| {
        let _ = app.emit("progress", p);
    }
}

#[derive(Serialize)]
struct StartInfo {
    last_pbf: Option<String>,
    last_relation: Option<i64>,
    decisions: std::collections::BTreeMap<String, Decision>,
    /// OWM_AUTORUN=1 re-runs the last area on start (for testing);
    /// OWM_AUTORUN=nocoords also shows only items without coordinates.
    autorun: Option<String>,
}

#[tauri::command]
fn start_info(state: State<Shared>) -> StartInfo {
    let s = state.lock().unwrap();
    let st = load_settings(&s.data_dir);
    StartInfo {
        last_pbf: st.last_pbf,
        last_relation: st.last_relation,
        decisions: s.decisions.items.clone(),
        autorun: std::env::var("OWM_AUTORUN").ok(),
    }
}

#[derive(Serialize)]
struct OpenedFile {
    path: String,
    boundaries: Vec<BoundaryInfo>,
    timestamp: Option<String>,
    /// Data time of the last update from OSM (status file), if any.
    status_timestamp: Option<String>,
    linked_items: usize,
}

#[tauri::command]
async fn open_pbf(app: AppHandle, path: String) -> Result<OpenedFile, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    let p = PathBuf::from(&path);
    let progress = emitter(&app);
    let index = tauri::async_runtime::spawn_blocking(move || matcher_core::load_index(&p, &cache_dir, &progress))
        .await
        .map_err(err)?
        .map_err(err)?;
    let out = OpenedFile {
        path: path.clone(),
        boundaries: index.boundaries.clone(),
        timestamp: index.timestamp.clone(),
        status_timestamp: matcher_core::status::load(Path::new(&path)).and_then(|s| s.data_timestamp),
        linked_items: index.wikidata.len(),
    };
    let state = app.state::<Shared>();
    let mut s = state.lock().unwrap();
    s.pbf = Some(PathBuf::from(&path));
    s.index = Some(Arc::new(index));
    save_settings(&s.data_dir, |st| st.last_pbf = Some(path));
    Ok(out)
}

#[tauri::command]
async fn analyze(app: AppHandle, relation_id: i64, lang: Option<String>, by_name: bool) -> Result<Session, String> {
    let (pbf, index, cache_dir) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let none = || "open an extract first".to_string();
        (s.pbf.clone().ok_or_else(none)?, s.index.clone().ok_or_else(none)?, s.cache_dir.clone())
    };
    let progress = emitter(&app);
    let opts = matcher_core::AnalyzeOptions { relation_id, primary_lang: lang.filter(|l| !l.is_empty()), by_name };
    let session = tauri::async_runtime::spawn_blocking(move || {
        matcher_core::analyze(&pbf, &index, &cache_dir, &opts, &progress)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    save_settings(&data_dir, |st| st.last_relation = Some(relation_id));
    Ok(session)
}

/// Records (or with `decision: null`, clears) the user's verdict on an item.
#[tauri::command]
fn set_decision(state: State<Shared>, qid: String, decision: Option<Decision>) -> Result<(), String> {
    let mut s = state.lock().unwrap();
    match decision {
        Some(mut d) => {
            d.at = matcher_core::now_secs();
            s.decisions.items.insert(qid, d);
        }
        None => {
            s.decisions.items.remove(&qid);
        }
    }
    let dir = s.data_dir.clone();
    s.decisions.save(&dir).map_err(err)
}

#[tauri::command]
async fn export(app: AppHandle, path: String, area_name: String) -> Result<ExportReport, String> {
    let edits: Vec<Edit> = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        s.decisions
            .items
            .iter()
            .filter(|(_, d)| d.kind == DecisionKind::Accepted)
            // Item decisions are keyed by Q-id; secondary tag suggestions by "key|tag|text".
            .map(|(q, d)| Edit {
                qid: q.clone(),
                // A company goes in operator:wikidata, onto buildings that may
                // have an item of their own: only a wikidata tag names the item.
                item: (q.starts_with('Q') && d.tags.contains_key("wikidata")).then(|| q.clone()),
                members: d.members.clone(),
                tags: d.tags.clone(),
            })
            .collect()
    };
    if edits.is_empty() {
        return Err("Nothing is accepted yet.".into());
    }
    let progress = emitter(&app);
    let out = PathBuf::from(&path);
    let report = tauri::async_runtime::spawn_blocking(move || {
        matcher_core::export::export_josm(&edits, &out, &area_name, &progress)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    // Everything that went into the file (or was found already done) is no longer pending.
    let state = app.state::<Shared>();
    let mut s = state.lock().unwrap();
    for d in s.decisions.items.values_mut() {
        if d.kind == DecisionKind::Accepted {
            d.kind = DecisionKind::Exported;
            d.at = matcher_core::now_secs();
        }
    }
    let dir = s.data_dir.clone();
    s.decisions.save(&dir).map_err(err)?;
    Ok(report)
}

/// Reads OSM changes since the extract into the status file next to it and
/// checks the objects exported from here on the OSM API.
#[tauri::command]
async fn update_status(app: AppHandle) -> Result<matcher_core::status::UpdateReport, String> {
    let (pbf, index, check) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let none = || "open an extract first".to_string();
        let check: Vec<OsmRef> = s
            .decisions
            .items
            .values()
            .filter(|d| d.kind == DecisionKind::Exported)
            .flat_map(|d| d.members.iter().copied())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        (s.pbf.clone().ok_or_else(none)?, s.index.clone().ok_or_else(none)?, check)
    };
    let progress = emitter(&app);
    tauri::async_runtime::spawn_blocking(move || matcher_core::status::update(&pbf, &index, &check, &progress))
        .await
        .map_err(err)?
        .map_err(err)
}

/// The Commons categories of an item's image, asked when the item is opened.
#[tauri::command]
async fn image_categories(app: AppHandle, file: String) -> Result<Vec<String>, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::commons::image_categories(&sparql, &file)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
async fn josm_open_file(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || matcher_core::export::josm_remote("open_file", &[("filename", path)]))
        .await
        .map_err(err)?
        .map_err(err)
}

#[tauri::command]
async fn josm_load(objects: Vec<OsmRef>) -> Result<(), String> {
    let list = objects.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(",");
    tauri::async_runtime::spawn_blocking(move || {
        matcher_core::export::josm_remote(
            "load_object",
            &[("objects", list), ("relation_members", "true".into()), ("new_layer", "false".into())],
        )
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let decisions = Decisions::load(&data_dir);
            app.manage(Mutex::new(AppState { data_dir, cache_dir, decisions, ..Default::default() }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_info,
            open_pbf,
            analyze,
            set_decision,
            export,
            update_status,
            image_categories,
            josm_open_file,
            josm_load
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
