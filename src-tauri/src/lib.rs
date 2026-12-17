use matcher_core::export::{Edit, ExportReport};
use matcher_core::matching::Session;
use matcher_core::model::{BoundaryInfo, OsmRef, Progress};
use matcher_core::pbf::FileIndex;
use matcher_core::{Decision, DecisionKind, Decisions};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

mod bookmark;
mod token;

#[derive(Default)]
struct AppState {
    pbf: Option<PathBuf>,
    index: Option<Arc<FileIndex>>,
    decisions: Decisions,
    decisions_set_aside: Option<PathBuf>,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    /// The reviewed changes, saved or uploaded as shown.
    plan: Option<Arc<matcher_core::export::Plan>>,
    /// PKCE verifier of the login in progress, by server.
    login: Option<(String, String)>,
    /// PKCE verifier of the Wikidata login in progress.
    wd_login: Option<String>,
    /// The analysed area's named OSM objects, for things found in its articles.
    named: Option<Arc<Vec<matcher_core::model::Feature>>>,
}

type Shared = Mutex<AppState>;

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    last_pbf: Option<String>,
    /// Security-scoped bookmark of last_pbf, for the sandboxed build.
    #[serde(default)]
    last_pbf_bookmark: Option<String>,
    last_relation: Option<i64>,
    /// Where uploads go: "osm" or "dev" (the test server).
    #[serde(default)]
    upload_server: Option<String>,
    /// The OpenAI model that reads articles for facts (§ 4.10); the key is in the Keychain.
    #[serde(default)]
    openai_model: Option<String>,
}

/// The app's status file for an extract. The sandbox lets the app read only
/// the picked .pbf, not write next to it, so it lives in the data folder; a
/// file left next to the extract by the CLI or an older build is taken over.
fn status_file(data_dir: &Path, pbf: &Path) -> PathBuf {
    let p = data_dir.join("status").join(matcher_core::status::status_name(pbf));
    if !p.exists() {
        let old = matcher_core::status::status_path(pbf);
        if old.exists() && std::fs::create_dir_all(data_dir.join("status")).is_ok() {
            let _ = std::fs::copy(old, &p);
        }
    }
    p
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
    let _ = matcher_core::write_atomic(&settings_path(data_dir), &serde_json::to_vec_pretty(&s).unwrap_or_default());
}

fn drafts_path(data_dir: &Path) -> PathBuf {
    data_dir.join("drafts.json")
}

/// Work not yet turned into a decision (ticked tags, the item being created,
/// the changeset comment), so iOS closing the app in the background loses
/// nothing. The page owns its shape.
#[tauri::command]
fn load_drafts(state: State<Shared>) -> serde_json::Value {
    let p = drafts_path(&state.lock().unwrap().data_dir);
    let Ok(bytes) = std::fs::read(&p) else { return serde_json::Value::Null };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        matcher_core::set_aside(&p);
        serde_json::Value::Null
    })
}

#[tauri::command]
fn save_drafts(state: State<Shared>, drafts: serde_json::Value) -> Result<(), String> {
    let p = drafts_path(&state.lock().unwrap().data_dir);
    matcher_core::write_atomic(&p, &serde_json::to_vec(&drafts).map_err(err)?).map_err(err)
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
    /// BME_AUTORUN=1 re-runs the last area on start (for testing);
    /// BME_AUTORUN=nocoords also shows only items without coordinates;
    /// BME_AUTORUN=review accepts the first three suggestions and opens the review;
    /// BME_AUTORUN=tags opens the first tag row with sibling names on its object;
    /// BME_AUTORUN=about only opens the About box; BME_AUTORUN=rules only the Rules table
    /// (=names: at its languages).
    autorun: Option<String>,
    /// iPhone and iPad: no save dialog, JOSM files go to the app's folder in Files.
    mobile: bool,
    /// The decisions file could not be read and was moved here.
    decisions_set_aside: Option<String>,
}

#[tauri::command]
fn start_info(state: State<Shared>) -> StartInfo {
    let s = state.lock().unwrap();
    let st = load_settings(&s.data_dir);
    StartInfo {
        // A bookmark follows the file into the Trash: deleted means gone.
        last_pbf: st
            .last_pbf_bookmark
            .as_deref()
            .and_then(bookmark::open)
            .or(st.last_pbf)
            .filter(|p| !p.contains("/.Trash/") && Path::new(p).exists()),
        last_relation: st.last_relation,
        decisions: s.decisions.items.clone(),
        decisions_set_aside: s.decisions_set_aside.as_ref().map(|p| p.display().to_string()),
        autorun: std::env::var("BME_AUTORUN").ok(),
        mobile: cfg!(mobile),
    }
}

#[derive(Serialize)]
struct AboutInfo {
    version: String,
    /// The App Store build number (CFBundleVersion); none outside Xcode builds.
    build: Option<String>,
    /// The icon as the system draws it (on the Mac with its glass rim), as a
    /// PNG data URL; none on iOS, where the page shows its own.
    icon: Option<String>,
}

#[tauri::command]
fn about_info(app: AppHandle) -> AboutInfo {
    AboutInfo { version: app.package_info().version.to_string(), build: bundle_build(), icon: app_icon() }
}

#[cfg(target_os = "macos")]
fn app_icon() -> Option<String> {
    use base64::Engine;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
    use objc2_foundation::{NSBundle, NSDictionary, NSSize};
    let img = NSWorkspace::sharedWorkspace().iconForFile(&NSBundle::mainBundle().bundlePath());
    img.setSize(NSSize::new(192.0, 192.0));
    let tiff = img.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.to_vec())))
}

#[cfg(not(target_os = "macos"))]
fn app_icon() -> Option<String> {
    None
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn bundle_build() -> Option<String> {
    use objc2_foundation::{NSBundle, NSString};
    let v = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str("CFBundleVersion"))?;
    Some(v.downcast::<NSString>().ok()?.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn bundle_build() -> Option<String> {
    None
}

#[derive(Serialize)]
struct OpenedFile {
    path: String,
    boundaries: Vec<BoundaryInfo>,
    /// Settlements and districts mapped only as a node.
    places: Vec<matcher_core::model::PlaceInfo>,
    timestamp: Option<String>,
    /// Data time of the last update from OSM (status file), if any.
    status_timestamp: Option<String>,
    linked_items: usize,
}

#[tauri::command]
async fn open_pbf(app: AppHandle, path: String) -> Result<OpenedFile, String> {
    let (cache_dir, data_dir) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.cache_dir.clone(), s.data_dir.clone())
    };
    // iOS's picker hands over a file URL whose access must be opened.
    let path = match path.strip_prefix("file://") {
        Some(p) => urlencoding::decode(p).map_err(err)?.into_owned(),
        None => path,
    };
    let mark = bookmark::create(&path);
    let path = mark.as_deref().and_then(bookmark::open).unwrap_or(path);
    let p = PathBuf::from(&path);
    // The index may come from the cache without reading the file, and the
    // sandboxed build may read only files picked in it: fail here, not in
    // the analysis.
    std::fs::File::open(&p).map_err(|e| format!("{path}: {e}. Pick it with Open."))?;
    let progress = emitter(&app);
    let index = tauri::async_runtime::spawn_blocking(move || matcher_core::load_index(&p, &cache_dir, &progress))
        .await
        .map_err(err)?
        .map_err(err)?;
    let out = OpenedFile {
        path: path.clone(),
        boundaries: index.boundaries.clone(),
        places: index.places.clone(),
        timestamp: index.timestamp.clone(),
        status_timestamp: matcher_core::status::load_for(Path::new(&path), &status_file(&data_dir, Path::new(&path))).and_then(|s| s.edits_to()),
        linked_items: index.wikidata.len(),
    };
    let state = app.state::<Shared>();
    let mut s = state.lock().unwrap();
    s.pbf = Some(PathBuf::from(&path));
    s.index = Some(Arc::new(index));
    save_settings(&s.data_dir, |st| {
        st.last_pbf = Some(path);
        st.last_pbf_bookmark = mark;
    });
    Ok(out)
}

/// The area analysed for a place mapped only as a node: the smallest
/// administrative boundary around it (Keflavík: Reykjanesbær).
#[tauri::command]
async fn place_area(app: AppHandle, id: i64) -> Result<BoundaryInfo, String> {
    let (pbf, index) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let none = || "open an extract first".to_string();
        (s.pbf.clone().ok_or_else(none)?, s.index.clone().ok_or_else(none)?)
    };
    let place = index.places.iter().find(|p| p.id == id).ok_or("no such place in the extract")?.clone();
    let progress = emitter(&app);
    let around = tauri::async_runtime::spawn_blocking(move || matcher_core::pbf::boundaries_around(&pbf, place.coord, &progress))
        .await
        .map_err(err)?
        .map_err(err)?;
    around
        .iter()
        .find_map(|(r, _)| index.boundaries.iter().find(|b| b.id == *r).cloned())
        .ok_or_else(|| "no administrative boundary around it in this extract".to_string())
}

#[tauri::command]
async fn analyze(app: AppHandle, relation_id: i64, radius_m: Option<f64>, lang: Option<String>, by_name: bool) -> Result<Session, String> {
    let (status, pbf, index, cache_dir, created) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let none = || "open an extract first".to_string();
        let pbf = s.pbf.clone().ok_or_else(none)?;
        let created: Vec<String> = s
            .decisions
            .items
            .iter()
            .filter(|(_, d)| d.kind == matcher_core::DecisionKind::Created)
            .filter_map(|(k, _)| k.strip_prefix("Category:").map(String::from))
            .collect();
        (status_file(&s.data_dir, &pbf), pbf, s.index.clone().ok_or_else(none)?, s.cache_dir.clone(), created)
    };
    let progress = emitter(&app);
    let opts = matcher_core::AnalyzeOptions {
        relation_id,
        radius_m: radius_m.unwrap_or(1000.0),
        primary_lang: lang.filter(|l| !l.is_empty()),
        by_name,
        created,
        fresh: true,
    };
    let mut session = tauri::async_runtime::spawn_blocking(move || {
        matcher_core::analyze(&pbf, &index, &status, &cache_dir, &opts, &progress)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let named = std::mem::take(&mut session.named);
    let data_dir = {
        let state = app.state::<Shared>();
        let mut s = state.lock().unwrap();
        s.named = Some(Arc::new(named));
        s.data_dir.clone()
    };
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

#[derive(Serialize)]
struct ServerInfo {
    key: &'static str,
    label: &'static str,
    test: bool,
}

#[derive(Serialize)]
struct Review {
    #[serde(flatten)]
    plan: matcher_core::export::Plan,
    servers: Vec<ServerInfo>,
    server: String,
}

/// The accepted decisions checked against OSM, for the review before saving.
#[tauri::command]
async fn prepare_save(app: AppHandle) -> Result<Review, String> {
    let (edits, data_dir): (Vec<Edit>, PathBuf) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let edits = s
            .decisions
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
            .collect();
        (edits, s.data_dir.clone())
    };
    if edits.is_empty() {
        return Err("Nothing is accepted yet.".into());
    }
    let progress = emitter(&app);
    let plan = tauri::async_runtime::spawn_blocking(move || matcher_core::export::prepare(&edits, &progress))
        .await
        .map_err(err)?
        .map_err(err)?;
    app.state::<Shared>().lock().unwrap().plan = Some(Arc::new(plan.clone()));
    let server = load_settings(&data_dir).upload_server.unwrap_or_else(|| "osm".into());
    Ok(Review {
        plan,
        servers: matcher_core::oauth::SERVERS.iter().map(|s| ServerInfo { key: s.key, label: s.label, test: s.test }).collect(),
        server,
    })
}

fn current_plan(state: &State<Shared>) -> Result<Arc<matcher_core::export::Plan>, String> {
    state.lock().unwrap().plan.clone().ok_or_else(|| "Review the changes first.".to_string())
}

#[derive(Serialize)]
struct UploadXml {
    changeset: String,
    osmchange: String,
}

/// Exactly what an upload sends (the changeset number is known only once it is open).
#[tauri::command]
fn upload_xml(state: State<Shared>, comment: String, server: String) -> Result<UploadXml, String> {
    let plan = current_plan(&state)?;
    let srv = matcher_core::oauth::server(&server).map_err(err)?;
    Ok(UploadXml {
        changeset: matcher_core::export::changeset_xml(comment.trim()),
        osmchange: matcher_core::export::osmchange(&plan, 0, srv.test),
    })
}

/// The reviewed decisions are done: Accepted becomes Exported.
fn mark_exported(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Shared>();
    let mut s = state.lock().unwrap();
    for d in s.decisions.items.values_mut() {
        if d.kind == DecisionKind::Accepted {
            d.kind = DecisionKind::Exported;
            d.at = matcher_core::now_secs();
        }
    }
    s.plan = None;
    let dir = s.data_dir.clone();
    s.decisions.save(&dir).map_err(err)
}

#[tauri::command]
fn save_josm(app: AppHandle, path: String) -> Result<ExportReport, String> {
    let plan = current_plan(&app.state::<Shared>())?;
    let modified = matcher_core::export::write_josm(&plan, Path::new(&path)).map_err(err)?;
    mark_exported(&app)?;
    Ok(ExportReport { path, modified, kept: plan.kept.clone(), skipped: plan.skipped.clone() })
}

#[derive(Serialize)]
struct JosmShare {
    xml: String,
    report: ExportReport,
}

/// iPhone and iPad have no JOSM: the file goes to the Share sheet (AirDrop to
/// a Mac, iCloud Drive). Marked saved only once shared (`josm_shared`).
#[tauri::command]
fn josm_share(app: AppHandle, name: String) -> Result<JosmShare, String> {
    let plan = current_plan(&app.state::<Shared>())?;
    let tmp = app.state::<Shared>().lock().unwrap().cache_dir.join("share.osm");
    let modified = matcher_core::export::write_josm(&plan, &tmp).map_err(err)?;
    let xml = std::fs::read_to_string(&tmp).map_err(err)?;
    let _ = std::fs::remove_file(&tmp);
    Ok(JosmShare { xml, report: ExportReport { path: name, modified, kept: plan.kept.clone(), skipped: plan.skipped.clone() } })
}

#[tauri::command]
fn josm_shared(app: AppHandle) -> Result<(), String> {
    mark_exported(&app)
}

#[tauri::command]
async fn upload(app: AppHandle, comment: String, server: String) -> Result<matcher_core::export::UploadResult, String> {
    let plan = current_plan(&app.state::<Shared>())?;
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let srv = matcher_core::oauth::server(&server).map_err(err)?;
    let token = token::get(&data_dir, srv.key).ok_or_else(|| format!("Log in to {} first.", srv.label))?;
    let progress = emitter(&app);
    let result = tauri::async_runtime::spawn_blocking(move || {
        matcher_core::export::upload(&plan, &comment, srv, &token, &progress)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    // A test upload changes nothing on the real map: the decisions stay pending.
    if !result.test {
        mark_exported(&app)?;
    }
    Ok(result)
}

#[tauri::command]
fn set_upload_server(state: State<Shared>, server: String) {
    let dir = state.lock().unwrap().data_dir.clone();
    save_settings(&dir, |st| st.upload_server = Some(server));
}

/// The login page to open in the browser; the code it shows goes to osm_login_code.
#[tauri::command]
fn osm_login_url(state: State<Shared>, server: String) -> Result<String, String> {
    let srv = matcher_core::oauth::server(&server).map_err(err)?;
    let (url, verifier) = matcher_core::oauth::authorize_url(srv).map_err(err)?;
    state.lock().unwrap().login = Some((server, verifier));
    Ok(url)
}

#[tauri::command]
async fn osm_login_code(app: AppHandle, server: String, code: String) -> Result<String, String> {
    let (verifier, data_dir) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        let v = match &s.login {
            Some((k, v)) if *k == server => v.clone(),
            _ => return Err("Start the login again.".into()),
        };
        (v, s.data_dir.clone())
    };
    let srv = matcher_core::oauth::server(&server).map_err(err)?;
    let (token, name) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<(String, String)> {
        let t = matcher_core::oauth::exchange(srv, &code, &verifier)?;
        let n = matcher_core::oauth::user_name(srv, &t)?;
        Ok((t, n))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    token::set(&data_dir, srv.key, Some(&token)).map_err(err)?;
    app.state::<Shared>().lock().unwrap().login = None;
    Ok(name)
}

/// The logged-in account on that server, if its saved token still works.
#[tauri::command]
async fn osm_user(app: AppHandle, server: String) -> Result<Option<String>, String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let srv = matcher_core::oauth::server(&server).map_err(err)?;
    let Some(token) = token::get(&data_dir, srv.key) else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || matcher_core::oauth::user_name(srv, &token).ok())
        .await
        .map_err(err)
}

#[tauri::command]
fn osm_logout(state: State<Shared>, server: String) -> Result<(), String> {
    let dir = state.lock().unwrap().data_dir.clone();
    token::set(&dir, &server, None).map_err(err)
}

// ---------------------------------------------------------------------------
// Wikidata: the mapper's own account makes the items (see core wikimedia.rs).

const WD_TOKEN: &str = "wikidata";

/// A working access token: refreshed and saved again when stale.
fn wd_access(data_dir: &Path) -> anyhow::Result<String> {
    use matcher_core::wikimedia;
    let saved = token::get(data_dir, WD_TOKEN).ok_or_else(|| anyhow::anyhow!("Log in to Wikidata first."))?;
    let mut t: wikimedia::Tokens = serde_json::from_str(&saved)?;
    if t.stale() {
        t = wikimedia::refresh(&t)?;
        token::set(data_dir, WD_TOKEN, Some(&serde_json::to_string(&t)?))?;
    }
    Ok(t.access)
}

#[tauri::command]
fn wikidata_login_url(state: State<Shared>) -> Result<String, String> {
    let (url, verifier) = matcher_core::wikimedia::authorize_url().map_err(err)?;
    state.lock().unwrap().wd_login = Some(verifier);
    Ok(url)
}

/// The pasted code, or the whole address the login ended on.
#[tauri::command]
async fn wikidata_login_code(app: AppHandle, code: String) -> Result<String, String> {
    let (verifier, data_dir) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.wd_login.clone().ok_or("Start the login again.")?, s.data_dir.clone())
    };
    let code = code
        .trim()
        .split(['?', '&', '#'])
        .find_map(|p| p.strip_prefix("code="))
        .map(|c| urlencoding::decode(c).map(|c| c.into_owned()).unwrap_or_else(|_| c.to_string()))
        .unwrap_or_else(|| code.trim().to_string());
    let (tokens, name) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let t = matcher_core::wikimedia::exchange(&code, &verifier)?;
        let n = matcher_core::wikimedia::user_name(&t.access)?;
        Ok((t, n))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    token::set(&data_dir, WD_TOKEN, Some(&serde_json::to_string(&tokens).map_err(err)?)).map_err(err)?;
    app.state::<Shared>().lock().unwrap().wd_login = None;
    Ok(name)
}

/// The logged-in Wikidata account, if the saved login still works.
#[tauri::command]
async fn wikidata_user(app: AppHandle) -> Result<Option<String>, String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    if token::get(&data_dir, WD_TOKEN).is_none() {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || wd_access(&data_dir).and_then(|t| matcher_core::wikimedia::user_name(&t)).ok())
        .await
        .map_err(err)
}

#[tauri::command]
fn wikidata_logout(state: State<Shared>) -> Result<(), String> {
    let dir = state.lock().unwrap().data_dir.clone();
    token::set(&dir, WD_TOKEN, None).map_err(err)
}

fn wd_noter(app: &AppHandle) -> impl Fn(String) + Sync + Send + 'static {
    let app = app.clone();
    move |m: String| {
        let _ = app.emit("wikidata-note", m);
    }
}

/// Makes the Commons category's item; returns its Q-id.
#[tauri::command]
async fn wikidata_create(app: AppHandle, item: matcher_core::wikimedia::NewItem) -> Result<String, String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let note = wd_noter(&app);
    tauri::async_runtime::spawn_blocking(move || matcher_core::wikimedia::create_item(&wd_access(&data_dir)?, &item, &note))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Puts the Commons category on an existing item.
#[tauri::command]
async fn wikidata_connect(app: AppHandle, qid: String, category: String) -> Result<(), String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let note = wd_noter(&app);
    tauri::async_runtime::spawn_blocking(move || {
        matcher_core::wikimedia::connect_category(&wd_access(&data_dir)?, &qid, &category, &note)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The mapper's OpenAI key, in the Keychain (a file elsewhere) like the logins.
const OPENAI_KEY: &str = "openai";

#[derive(Serialize)]
struct OpenAiInfo {
    key: bool,
    model: String,
    default_model: &'static str,
}

fn openai_model(data_dir: &Path) -> String {
    load_settings(data_dir)
        .openai_model
        .filter(|m| !m.trim().is_empty() && !matcher_core::facts::OLD_DEFAULTS.contains(&m.trim()))
        .unwrap_or_else(|| matcher_core::facts::DEFAULT_MODEL.into())
}

#[tauri::command]
fn openai_info(state: State<Shared>) -> OpenAiInfo {
    let dir = state.lock().unwrap().data_dir.clone();
    OpenAiInfo { key: token::get(&dir, OPENAI_KEY).is_some(), model: openai_model(&dir), default_model: matcher_core::facts::DEFAULT_MODEL }
}

/// The models the kept key may use, for the dialog to offer: the chat ones.
#[tauri::command]
async fn openai_models(state: State<'_, Shared>) -> Result<Vec<String>, String> {
    let dir = state.lock().unwrap().data_dir.clone();
    let key = token::get(&dir, OPENAI_KEY).ok_or("Enter an OpenAI key first.")?;
    let all = tauri::async_runtime::spawn_blocking(move || matcher_core::facts::openai_models(&key)).await.map_err(err)?.map_err(err)?;
    const NOT_CHAT: &[&str] = &["tts", "transcribe", "audio", "realtime", "image", "search", "embedding", "healthcare", "codex", "moderation", "instruct"];
    Ok(all.into_iter().filter(|m| (m.starts_with("gpt-") || m.starts_with('o')) && !NOT_CHAT.iter().any(|x| m.contains(x)) && !m.chars().rev().take(10).all(|c| c.is_ascii_digit() || c == '-')).collect())
}

/// Saves the key (None keeps it, "" removes it) and the model.
#[tauri::command]
fn openai_set(state: State<Shared>, key: Option<String>, model: String) -> Result<(), String> {
    let dir = state.lock().unwrap().data_dir.clone();
    if let Some(k) = key {
        let k = k.trim();
        token::set(&dir, OPENAI_KEY, (!k.is_empty()).then_some(k)).map_err(err)?;
    }
    let model = model.trim().to_string();
    save_settings(&dir, |s| s.openai_model = (!model.is_empty()).then_some(model));
    Ok(())
}

/// Reads an item's articles and Commons descriptions with the OpenAI model
/// and checks the facts it proposes.
#[tauri::command]
async fn read_facts(app: AppHandle, req: matcher_core::facts::Request) -> Result<matcher_core::facts::Found, String> {
    let (data_dir, cache_dir) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.data_dir.clone(), s.cache_dir.clone())
    };
    let key = token::get(&data_dir, OPENAI_KEY).ok_or("Enter an OpenAI key first.")?;
    let model = openai_model(&data_dir);
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::facts::read(&sparql, &key, &model, &req, &|m| {
            let _ = app2.emit("facts-note", m);
        })
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// What the item has on Wikidata now, to look at before reading.
#[tauri::command]
async fn fact_current(app: AppHandle, qid: String, lang: String) -> Result<matcher_core::facts::ItemNow, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::facts::item_now(&sparql, &qid, &lang)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The texts the model would read for an item, to look at before reading.
#[tauri::command]
async fn fact_texts(app: AppHandle, req: matcher_core::facts::Request) -> Result<Vec<matcher_core::facts::SourceText>, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::facts::texts(&sparql, &req)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Adds the ticked facts to the item, each referenced as imported from its
/// Wikimedia project.
#[tauri::command]
async fn add_facts(
    app: AppHandle,
    qid: String,
    chosen: Vec<matcher_core::facts::Chosen>,
    sources: Vec<matcher_core::facts::Source>,
    model: String,
) -> Result<usize, String> {
    use matcher_core::facts;
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let note = wd_noter(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let claims = facts::statements(&chosen, &sources, facts::today())?;
        let summary = facts::summary(&chosen, &sources, &model);
        matcher_core::wikimedia::add_statements(&wd_access(&data_dir)?, &qid, claims, &summary, &note)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

// Task 3: mappable things from the area's articles (§ 4.11), kept per area.

fn finds_path(data_dir: &Path, relation: i64) -> PathBuf {
    data_dir.join("finds").join(format!("r{relation}.json"))
}

fn load_finds_file(data_dir: &Path, relation: i64) -> matcher_core::finds::Finds {
    std::fs::read(finds_path(data_dir, relation)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// What was found in this area's articles before.
#[tauri::command]
fn load_finds(state: State<Shared>, relation: i64) -> matcher_core::finds::Finds {
    load_finds_file(&state.lock().unwrap().data_dir, relation)
}

/// Finds read before this version of the checks, checked again against Wikidata
/// and the area's OSM objects (no model is asked), and kept.
#[tauri::command]
async fn recheck_finds(app: AppHandle, relation: i64, known: matcher_core::finds::Known) -> Result<matcher_core::finds::Finds, String> {
    let (data_dir, cache_dir, named) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.data_dir.clone(), s.cache_dir.clone(), s.named.clone().unwrap_or_default())
    };
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        let kept = load_finds_file(&data_dir, relation);
        let finds = matcher_core::finds::recheck(&sparql, kept, &known, &named, &|m| {
            let _ = app2.emit("facts-note", m);
        });
        let p = finds_path(&data_dir, relation);
        std::fs::create_dir_all(p.parent().unwrap())?;
        matcher_core::write_atomic(&p, &serde_json::to_vec(&finds)?)?;
        Ok::<_, anyhow::Error>(finds)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The articles that can be read for the area.
#[tauri::command]
async fn find_articles(app: AppHandle, area_q: String, lang: String) -> Result<Vec<matcher_core::finds::ArticleRef>, String> {
    let (cache_dir, named) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.cache_dir.clone(), s.named.clone().unwrap_or_default())
    };
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::finds::area_articles(&sparql, &area_q, &lang, &named)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Reads the articles with the OpenAI model and checks what they name; adds
/// to what was found before and keeps it.
#[tauri::command]
async fn read_finds(
    app: AppHandle,
    relation: i64,
    articles: Vec<matcher_core::finds::ArticleRef>,
    known: matcher_core::finds::Known,
) -> Result<matcher_core::finds::Finds, String> {
    let (data_dir, cache_dir, named) = {
        let state = app.state::<Shared>();
        let s = state.lock().unwrap();
        (s.data_dir.clone(), s.cache_dir.clone(), s.named.clone().unwrap_or_default())
    };
    let key = token::get(&data_dir, OPENAI_KEY).ok_or("Enter an OpenAI key first.")?;
    let model = openai_model(&data_dir);
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        let kept = load_finds_file(&data_dir, relation);
        let finds = matcher_core::finds::read(&sparql, &key, &model, &articles, &known, &named, kept, &|m| {
            let _ = app2.emit("facts-note", m);
        })?;
        let p = finds_path(&data_dir, relation);
        std::fs::create_dir_all(p.parent().unwrap())?;
        matcher_core::write_atomic(&p, &serde_json::to_vec(&finds)?)?;
        Ok::<_, anyhow::Error>(finds)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Creates the item for a find; returns its Q-id.
#[tauri::command]
async fn create_found(
    app: AppHandle,
    item: matcher_core::finds::NewFound,
    sources: Vec<matcher_core::facts::Source>,
    model: String,
) -> Result<String, String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let note = wd_noter(&app);
    tauri::async_runtime::spawn_blocking(move || {
        matcher_core::wikimedia::create_found(&wd_access(&data_dir)?, &item, &sources, &model, &note)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Creates the item of a house or vehicle type (§ 4.12); returns its Q-id.
#[tauri::command]
async fn create_type(app: AppHandle, item: matcher_core::wikimedia::NewType, value: String) -> Result<String, String> {
    let data_dir = app.state::<Shared>().lock().unwrap().data_dir.clone();
    let note = wd_noter(&app);
    tauri::async_runtime::spawn_blocking(move || matcher_core::wikimedia::create_type(&wd_access(&data_dir)?, &item, &value, &note))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Reads OSM changes since the extract into its status file and
/// checks the objects exported from here on the OSM API.
#[tauri::command]
async fn update_status(app: AppHandle) -> Result<matcher_core::status::UpdateReport, String> {
    let (status, pbf, index, check) = {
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
        let pbf = s.pbf.clone().ok_or_else(none)?;
        (status_file(&s.data_dir, &pbf), pbf, s.index.clone().ok_or_else(none)?, check)
    };
    let progress = emitter(&app);
    tauri::async_runtime::spawn_blocking(move || matcher_core::status::update(&pbf, &status, &index, &check, &progress))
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

/// A Commons category's page (HTML), asked when the mapper opens it.
#[tauri::command]
async fn category_description(app: AppHandle, category: String) -> Result<String, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::commons::category_description(&sparql, &category)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The Wikidata items Commons now knows for these categories: after the
/// mapper created them on Wikidata.
#[tauri::command]
async fn category_items(app: AppHandle, categories: Vec<String>) -> Result<std::collections::BTreeMap<String, String>, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::commons::category_items(&sparql, &categories)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Wikidata items for a search text: the class for "instance of".
#[tauri::command]
async fn search_items(app: AppHandle, text: String, lang: String) -> Result<Vec<(String, String, String)>, String> {
    let cache_dir = app.state::<Shared>().lock().unwrap().cache_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let sparql = matcher_core::wikidata::Sparql::new(Some(cache_dir))?;
        matcher_core::commons::search_items(&sparql, &text, &lang)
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

/// The current state of any OSM object, for linking an item to an object the
/// matcher did not offer.
#[tauri::command]
async fn osm_object(osm: OsmRef) -> Result<Option<matcher_core::model::Feature>, String> {
    tauri::async_runtime::spawn_blocking(move || matcher_core::live::object(osm, &[])).await.map_err(err)?.map_err(err)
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
            let (decisions, decisions_set_aside) = Decisions::load(&data_dir);
            app.manage(Mutex::new(AppState { data_dir, cache_dir, decisions, decisions_set_aside, ..Default::default() }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_info,
            about_info,
            open_pbf,
            place_area,
            analyze,
            set_decision,
            prepare_save,
            upload_xml,
            save_josm,
            josm_share,
            josm_shared,
            osm_object,
            upload,
            set_upload_server,
            osm_login_url,
            osm_login_code,
            osm_user,
            osm_logout,
            update_status,
            image_categories,
            category_description,
            category_items,
            search_items,
            josm_open_file,
            josm_load,
            load_drafts,
            save_drafts,
            wikidata_login_url,
            wikidata_login_code,
            wikidata_user,
            wikidata_logout,
            wikidata_create,
            wikidata_connect,
            openai_info,
            openai_set,
            read_facts,
            openai_models,
            fact_texts,
            fact_current,
            add_facts,
            load_finds,
            recheck_finds,
            find_articles,
            read_finds,
            create_found,
            create_type
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
