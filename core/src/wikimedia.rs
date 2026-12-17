//! Editing Wikidata as the mapper, instead of handing a batch to
//! QuickStatements: QuickStatements gives up when Wikidata answers "maxlag",
//! and the mapper then had to check whether the item was made.
//!
//! Login is OAuth 2 with PKCE on meta.wikimedia.org, the app registered as a
//! public (non-confidential) client: no secret ships with it. The redirect is
//! left out of the requests, so the server uses the one registered. Access
//! tokens last hours; the refresh token renews them.
//!
//! An item is made in one `wbeditentity` call (labels, descriptions,
//! statements, the Commons sitelink): it is there whole or not at all. The
//! edits carry no maxlag: each is one edit the mapper clicked for and waits on,
//! which Wikidata's maxlag rules leave to interactive tools (Manual:Maxlag
//! parameter), and with maxlag=5 a lagging query service (21 minutes on 7
//! December) turned every edit away. A busy Wikidata (429, 5xx) is waited for
//! as it asks (Retry-After, at least 5 s) instead of failing.

use crate::oauth::{client, pkce};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// The app's OAuth 2 registration on meta.wikimedia.org
/// (Special:OAuthConsumerRegistration/propose/oauth2): public client, grants
/// "Edit existing pages" and "Create, edit, and move pages". Empty until
/// registered.
pub const CLIENT_ID: &str = "ee703f3ddf446acbc0c05e7c605c156d";
const OAUTH: &str = "https://meta.wikimedia.org/w/rest.php/oauth2";
pub const API: &str = "https://www.wikidata.org/w/api.php";
/// How long to wait for a busy Wikidata (429, 5xx) before giving up.
const MAX_BUSY_WAIT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: Option<String>,
    /// Seconds since the epoch.
    pub expires_at: u64,
}

impl Tokens {
    /// Expired, or about to be.
    pub fn stale(&self) -> bool {
        crate::now_secs() + 60 >= self.expires_at
    }
}

fn client_id() -> Result<&'static str> {
    if CLIENT_ID.is_empty() {
        bail!("The app is not registered with Wikimedia yet (OAuth 2 consumer on meta.wikimedia.org).");
    }
    Ok(CLIENT_ID)
}

/// The login page to open in the browser, and the PKCE verifier to keep for
/// the code exchange.
pub fn authorize_url() -> Result<(String, String)> {
    let (verifier, challenge) = pkce()?;
    let url = format!(
        "{OAUTH}/authorize?response_type=code&client_id={}&code_challenge={challenge}&code_challenge_method=S256",
        urlencoding::encode(client_id()?),
    );
    Ok((url, verifier))
}

fn token_request(form: &[(&str, &str)]) -> Result<Tokens> {
    let resp = client()?.post(format!("{OAUTH}/access_token")).form(form).send()?;
    let status = resp.status();
    let body: Value = resp.json().unwrap_or_default();
    let Some(access) = body["access_token"].as_str().filter(|_| status.is_success()) else {
        bail!(
            "Wikimedia refused the login ({status}): {}",
            body["error_description"].as_str().or(body["message"].as_str()).unwrap_or("")
        );
    };
    Ok(Tokens {
        access: access.to_string(),
        refresh: body["refresh_token"].as_str().map(String::from),
        expires_at: crate::now_secs() + body["expires_in"].as_u64().unwrap_or(3600),
    })
}

/// Trades the code from the login page for tokens.
pub fn exchange(code: &str, verifier: &str) -> Result<Tokens> {
    token_request(&[
        ("grant_type", "authorization_code"),
        ("code", code.trim()),
        ("client_id", client_id()?),
        ("code_verifier", verifier),
    ])
}

/// New tokens for stale ones; an error means logging in again.
pub fn refresh(t: &Tokens) -> Result<Tokens> {
    let r = t.refresh.as_deref().context("The Wikidata login has expired: log in again.")?;
    let mut new = token_request(&[("grant_type", "refresh_token"), ("refresh_token", r), ("client_id", client_id()?)])?;
    // A server that does not rotate refresh tokens keeps the old one valid.
    new.refresh = new.refresh.or_else(|| t.refresh.clone());
    Ok(new)
}

/// The account's name on Wikidata; also tells whether the token works there.
pub fn user_name(access: &str) -> Result<String> {
    let r: Value = client()?
        .get(API)
        .query(&[("action", "query"), ("meta", "userinfo"), ("format", "json"), ("formatversion", "2")])
        .bearer_auth(access)
        .send()?
        .json()?;
    let u = &r["query"]["userinfo"];
    if u["anon"].as_bool() == Some(true) || u["id"].as_u64() == Some(0) {
        bail!("Wikidata does not accept the login.");
    }
    u["name"].as_str().map(String::from).context("no user name from Wikidata")
}

/// What the mapper set for a Commons category's new item.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewItem {
    /// Language code to text; empty ones are left out.
    pub labels: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    /// Instance of (P31).
    pub class: String,
    /// Where the object is, from Commons' object locations: [lon, lat].
    pub coord: Option<[f64; 2]>,
    /// Located in (P131): the area's item.
    pub area: Option<String>,
    /// Street address (P6375): (language, text).
    pub address: Option<(String, String)>,
    /// Without "Category:".
    pub category: String,
}

fn item_value(q: &str) -> Result<Value> {
    let n: u64 = q.strip_prefix('Q').and_then(|n| n.parse().ok()).with_context(|| format!("not an item: {q}"))?;
    Ok(json!({ "value": { "entity-type": "item", "numeric-id": n, "id": q }, "type": "wikibase-entityid" }))
}

fn statement(p: &str, datavalue: Value) -> Value {
    json!({ "mainsnak": { "snaktype": "value", "property": p, "datavalue": datavalue }, "type": "statement", "rank": "normal" })
}

fn terms(m: &BTreeMap<String, String>) -> Value {
    m.iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(l, v)| (l.clone(), json!({ "language": l, "value": v.trim() })))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn commons_sitelink(category: &str) -> Value {
    json!({ "commonswiki": { "site": "commonswiki", "title": format!("Category:{category}") } })
}

/// The whole new item, for wbeditentity: the same content the QuickStatements
/// batch had, and the area's country (P17), which Wikidata's constraints want
/// beside every P131.
pub fn item_data(n: &NewItem, country: Option<&str>) -> Result<Value> {
    if n.labels.values().all(|l| l.trim().is_empty()) {
        bail!("The item needs a label.");
    }
    let mut claims = vec![statement("P31", item_value(&n.class)?)];
    if let Some([lon, lat]) = n.coord {
        let round = |x: f64| (x * 1e6).round() / 1e6;
        let mut s = statement(
            "P625",
            json!({ "value": { "latitude": round(lat), "longitude": round(lon), "altitude": null, "precision": 0.000001,
                    "globe": "http://www.wikidata.org/entity/Q2" }, "type": "globecoordinate" }),
        );
        // Imported from Wikimedia Commons.
        s["references"] = json!([{ "snaks": { "P143": [{ "snaktype": "value", "property": "P143", "datavalue": item_value("Q565")? }] },
                                    "snaks-order": ["P143"] }]);
        claims.push(s);
    }
    if let Some(a) = n.area.as_deref().filter(|a| a.starts_with('Q')) {
        claims.push(statement("P131", item_value(a)?));
    }
    if let Some(c) = country.filter(|c| c.starts_with('Q')) {
        claims.push(statement("P17", item_value(c)?));
    }
    if let Some((lang, text)) = &n.address {
        claims.push(statement("P6375", json!({ "value": { "text": text, "language": lang }, "type": "monolingualtext" })));
    }
    claims.push(statement("P373", json!({ "value": n.category, "type": "string" })));
    Ok(json!({
        "labels": terms(&n.labels),
        "descriptions": terms(&n.descriptions),
        "claims": claims,
        "sitelinks": commons_sitelink(&n.category),
    }))
}

/// Says what is happening while Wikidata is waited for.
pub type Note<'a> = &'a (dyn Fn(String) + Sync);

/// The error of an API answer, if any: (code, text).
fn api_error(r: &Value) -> Option<(String, String)> {
    let e = r.get("error")?;
    Some((e["code"].as_str().unwrap_or("").to_string(), e["info"].as_str().unwrap_or("").to_string()))
}

fn csrf(access: &str) -> Result<String> {
    let r: Value = client()?
        .get(API)
        .query(&[("action", "query"), ("meta", "tokens"), ("type", "csrf"), ("format", "json"), ("formatversion", "2")])
        .bearer_auth(access)
        .send()?
        .json()?;
    match r["query"]["tokens"]["csrftoken"].as_str() {
        Some(t) if t != "+\\" => Ok(t.to_string()),
        _ => bail!("Wikidata does not accept the login: log in again."),
    }
}

/// One wbeditentity call, waited through a busy Wikidata. `already` says whether an
/// edit that may have reached Wikidata before the connection failed is
/// there, so it is never made twice.
fn edit(access: &str, params: &[(&str, &str)], note: Note, already: &dyn Fn() -> Option<Value>) -> Result<Value> {
    let http = client()?;
    let mut token = csrf(access)?;
    let started = std::time::Instant::now();
    let mut lost = 0;
    let mut bad_token = false;
    loop {
        let mut form: Vec<(&str, &str)> =
            vec![("action", "wbeditentity"), ("format", "json"), ("formatversion", "2"), ("assert", "user")];
        form.extend_from_slice(params);
        form.push(("token", &token));
        let sent = http.post(API).bearer_auth(access).form(&form).send();
        let resp = match sent {
            Ok(r) => r,
            Err(e) => {
                // The edit may have been saved before the answer was lost.
                if let Some(v) = already() {
                    return Ok(v);
                }
                lost += 1;
                if lost >= 3 {
                    return Err(e).context("contacting Wikidata");
                }
                note("No answer from Wikidata; trying again…".into());
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        let status = resp.status();
        let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let text = resp.text().unwrap_or_default();
        let r: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        match api_error(&r) {
            None if status.is_success() && r["success"].as_i64() == Some(1) => return Ok(r),
            Some((code, _)) if code == "badtoken" && !bad_token => {
                bad_token = true;
                token = csrf(access)?;
            }
            Some((code, info)) => bail!("Wikidata refused the edit ({code}): {info}"),
            None if matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) && started.elapsed() < MAX_BUSY_WAIT => {
                if let Some(v) = already() {
                    return Ok(v);
                }
                let wait = retry_after.unwrap_or(10).clamp(5, 60);
                note(format!("Wikidata answered {status}. Trying again in {wait} s…"));
                std::thread::sleep(Duration::from_secs(wait));
            }
            None => bail!("Wikidata answered {status}: {}", text.chars().take(300).collect::<String>()),
        }
    }
}

/// The item that has this category as its Commons sitelink, if any.
pub fn item_of_category(category: &str) -> Option<String> {
    let title = format!("Category:{category}");
    let r: Value = client()
        .ok()?
        .get(API)
        .query(&[("action", "wbgetentities"), ("sites", "commonswiki"), ("titles", &title), ("props", "info"), ("format", "json"), ("formatversion", "2")])
        .send()
        .ok()?
        .json()
        .ok()?;
    r["entities"].as_object()?.keys().find(|q| q.starts_with('Q')).cloned()
}

/// The country (P17) of an item: its preferred statement, else its first
/// normal one; deprecated ones never.
pub fn country_of(qid: &str) -> Result<Option<String>> {
    let r: Value = client()?
        .get(API)
        .query(&[("action", "wbgetclaims"), ("entity", qid), ("property", "P17"), ("format", "json"), ("formatversion", "2")])
        .send()?
        .json()?;
    if let Some((code, info)) = api_error(&r) {
        bail!("Wikidata did not give {qid}'s country ({code}): {info}");
    }
    let claims = r["claims"]["P17"].as_array().cloned().unwrap_or_default();
    let of_rank = |rank: &str| {
        claims.iter().filter(|s| s["rank"] == rank).find_map(|s| s["mainsnak"]["datavalue"]["value"]["id"].as_str().map(String::from))
    };
    Ok(of_rank("preferred").or_else(|| of_rank("normal")))
}

/// Creates the item; returns its Q-id.
pub fn create_item(access: &str, n: &NewItem, note: Note) -> Result<String> {
    let country = match n.area.as_deref().filter(|a| a.starts_with('Q')) {
        Some(a) => country_of(a)?,
        None => None,
    };
    let data = serde_json::to_string(&item_data(n, country.as_deref())?)?;
    let summary = format!("New item for [[c:Category:{}]], made with Basilical Map Enricher", n.category);
    note("Creating the item on Wikidata…".into());
    let r = edit(access, &[("new", "item"), ("data", &data), ("summary", &summary)], note, &|| {
        item_of_category(&n.category).map(|q| json!({ "entity": { "id": q } }))
    })?;
    r["entity"]["id"].as_str().map(String::from).context("Wikidata did not say which item it made")
}

/// Puts the category on an existing item: the Commons sitelink, and P373
/// unless the item has that value already.
pub fn connect_category(access: &str, qid: &str, category: &str, note: Note) -> Result<()> {
    let r: Value = client()?
        .get(API)
        .query(&[("action", "wbgetentities"), ("ids", qid), ("props", "claims"), ("format", "json"), ("formatversion", "2")])
        .send()?
        .json()?;
    let has_p373 = r["entities"][qid]["claims"]["P373"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|s| s["mainsnak"]["datavalue"]["value"].as_str() == Some(category));
    let mut data = json!({ "sitelinks": commons_sitelink(category) });
    if !has_p373 {
        data["claims"] = json!([statement("P373", json!({ "value": category, "type": "string" }))]);
    }
    let data = serde_json::to_string(&data)?;
    let summary = format!("Commons category [[c:Category:{category}]], linked with Basilical Map Enricher");
    note("Connecting the category on Wikidata…".into());
    edit(access, &[("id", qid), ("data", &data), ("summary", &summary)], note, &|| {
        (item_of_category(category).as_deref() == Some(qid)).then(|| json!({}))
    })?;
    Ok(())
}

/// Adds statements read from text (facts::statements) to an item, in one
/// edit. Returns how many were added.
pub fn add_statements(access: &str, qid: &str, claims: Vec<Value>, summary: &str, note: Note) -> Result<usize> {
    let n = claims.len();
    if n == 0 {
        bail!("Nothing ticked.");
    }
    // Whether the edit got through although its answer was lost: the first
    // statement's reference URL is on the item.
    let url = claims[0]["references"][0]["snaks"]["P4656"][0]["datavalue"]["value"].as_str().unwrap_or("").to_string();
    let first = claims[0]["mainsnak"]["property"].as_str().unwrap_or("").to_string();
    let data = serde_json::to_string(&json!({ "claims": claims }))?;
    note(format!("Adding {n} statement{} to {qid}…", if n == 1 { "" } else { "s" }));
    edit(access, &[("id", qid), ("data", &data), ("summary", summary)], note, &|| {
        let r: Value = client()
            .ok()?
            .get(API)
            .query(&[("action", "wbgetclaims"), ("entity", qid), ("property", first.as_str()), ("format", "json"), ("formatversion", "2")])
            .send()
            .ok()?
            .json()
            .ok()?;
        r["claims"][first.as_str()]
            .as_array()?
            .iter()
            .flat_map(|s| s["references"].as_array().into_iter().flatten())
            .any(|r| r["snaks"]["P4656"][0]["datavalue"]["value"].as_str() == Some(url.as_str()))
            .then(|| json!({}))
    })?;
    Ok(n)
}

/// Creates the item for a thing found in an area's article (§ 4.11); returns its Q-id.
pub fn create_found(access: &str, n: &crate::finds::NewFound, sources: &[crate::facts::Source], model: &str, note: Note) -> Result<String> {
    let country = match n.area.as_deref().filter(|a| a.starts_with('Q')) {
        Some(a) => country_of(a)?,
        None => None,
    };
    let data = serde_json::to_string(&crate::finds::item_data(n, country.as_deref(), sources, crate::facts::today())?)?;
    let page = match n.source.site.as_str() {
        "commonswiki" => format!("[[c:{}]]", n.source.title),
        _ => format!("[[:{}:{}]]", n.source.lang, n.source.title),
    };
    let summary: String = format!(
        "New item for a thing named in {page}, proposed by an AI model ({model}) and checked by the mapper, with Basilical Map Enricher"
    )
    .chars()
    .take(480)
    .collect();
    let (lang, label) = n.labels.iter().find(|(_, l)| !l.trim().is_empty()).map(|(a, b)| (a.clone(), b.trim().to_string())).unwrap_or_default();
    let url = n.source.url.clone();
    note("Creating the item on Wikidata…".into());
    let r = edit(access, &[("new", "item"), ("data", &data), ("summary", &summary)], note, &|| {
        // Made before the answer was lost: an item of that label whose class cites this revision.
        let http = client().ok()?;
        let found: Value = http
            .get(API)
            .query(&[("action", "wbsearchentities"), ("search", label.as_str()), ("language", lang.as_str()), ("type", "item"), ("limit", "5"), ("format", "json")])
            .send()
            .ok()?
            .json()
            .ok()?;
        for e in found["search"].as_array()? {
            let q = e["id"].as_str()?;
            let c: Value = http
                .get(API)
                .query(&[("action", "wbgetclaims"), ("entity", q), ("property", "P31"), ("format", "json")])
                .send()
                .ok()?
                .json()
                .ok()?;
            let cites = c["claims"]["P31"].as_array().into_iter().flatten().flat_map(|s| s["references"].as_array().into_iter().flatten()).any(|r| {
                r["snaks"]["P4656"][0]["datavalue"]["value"].as_str() == Some(url.as_str())
            });
            if cites {
                return Some(json!({ "entity": { "id": q } }));
            }
        }
        None
    })?;
    r["entity"]["id"].as_str().map(String::from).context("Wikidata did not say which item it made")
}

/// What the mapper set for a house or vehicle type's new item (§ 4.12).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewType {
    pub labels: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    /// Instance of (P31).
    pub class: String,
    /// Subclass of (P279).
    pub parent: Option<String>,
    /// Its OSM tag (P1282): "building:design=Á.K.III.".
    pub tag: Option<String>,
    /// Located in (P131): for a house type, the area it was built in.
    pub area: Option<String>,
}

/// The type's item for wbeditentity: class, subclass, OSM tag, place.
pub fn type_data(n: &NewType, country: Option<&str>) -> Result<Value> {
    if n.labels.values().all(|l| l.trim().is_empty()) {
        bail!("The item needs a label.");
    }
    let mut claims = vec![statement("P31", item_value(&n.class)?)];
    if let Some(p) = n.parent.as_deref().filter(|p| p.starts_with('Q')) {
        claims.push(statement("P279", item_value(p)?));
    }
    if let Some(t) = n.tag.as_deref().filter(|t| t.contains('=')) {
        claims.push(statement("P1282", json!({ "value": t, "type": "string" })));
    }
    if let Some(a) = n.area.as_deref().filter(|a| a.starts_with('Q')) {
        claims.push(statement("P131", item_value(a)?));
    }
    if let Some(c) = country.filter(|c| c.starts_with('Q')) {
        claims.push(statement("P17", item_value(c)?));
    }
    Ok(json!({ "labels": terms(&n.labels), "descriptions": terms(&n.descriptions), "claims": claims }))
}

/// Creates a house or vehicle type's item; returns its Q-id.
pub fn create_type(access: &str, n: &NewType, value: &str, note: Note) -> Result<String> {
    let country = match n.area.as_deref().filter(|a| a.starts_with('Q')) {
        Some(a) => country_of(a)?,
        None => None,
    };
    let data = serde_json::to_string(&type_data(n, country.as_deref())?)?;
    let what = n.tag.clone().unwrap_or_else(|| format!("model={value}"));
    let summary = format!("New item for the type tagged {what} on OpenStreetMap, made with Basilical Map Enricher");
    let (lang, label) = n.labels.iter().find(|(_, l)| !l.trim().is_empty()).map(|(a, b)| (a.clone(), b.trim().to_string())).unwrap_or_default();
    let class = n.class.clone();
    note("Creating the item on Wikidata…".into());
    let r = edit(access, &[("new", "item"), ("data", &data), ("summary", &summary)], note, &|| {
        // Made before the answer was lost: an item of exactly that label and class.
        let http = client().ok()?;
        let found: Value = http
            .get(API)
            .query(&[("action", "wbsearchentities"), ("search", label.as_str()), ("language", lang.as_str()), ("type", "item"), ("limit", "5"), ("format", "json")])
            .send()
            .ok()?
            .json()
            .ok()?;
        for e in found["search"].as_array()? {
            let q = e["id"].as_str()?;
            if e["label"].as_str() != Some(label.as_str()) {
                continue;
            }
            let c: Value = http
                .get(API)
                .query(&[("action", "wbgetclaims"), ("entity", q), ("property", "P31"), ("format", "json")])
                .send()
                .ok()?
                .json()
                .ok()?;
            if c["claims"]["P31"].as_array().into_iter().flatten().any(|s| s["mainsnak"]["datavalue"]["value"]["id"].as_str() == Some(class.as_str())) {
                return Some(json!({ "entity": { "id": q } }));
            }
        }
        None
    })?;
    r["entity"]["id"].as_str().map(String::from).context("Wikidata did not say which item it made")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_item_has_everything_the_batch_had() {
        let n = NewItem {
            labels: [("en".to_string(), "Lenck Villa ".to_string()), ("hu".to_string(), " ".to_string())].into(),
            descriptions: [("hu".to_string(), "villa Sopronban".to_string())].into(),
            class: "Q811979".into(),
            coord: Some([16.5871234, 47.6801239]),
            area: Some("Q134303".into()),
            address: Some(("hu".into(), "Erzsébet utca 2".into())),
            category: "Lenck Villa (Sopron)".into(),
        };
        let d = item_data(&n, Some("Q28")).unwrap();
        // Empty and padded labels: trimmed, the empty one left out.
        assert_eq!(d["labels"], json!({ "en": { "language": "en", "value": "Lenck Villa" } }));
        assert_eq!(d["descriptions"]["hu"]["value"], "villa Sopronban");
        let props: Vec<&str> = d["claims"].as_array().unwrap().iter().map(|c| c["mainsnak"]["property"].as_str().unwrap()).collect();
        assert_eq!(props, ["P31", "P625", "P131", "P17", "P6375", "P373"]);
        assert_eq!(d["claims"][0]["mainsnak"]["datavalue"]["value"]["numeric-id"], 811979);
        let c = &d["claims"][1];
        assert_eq!(c["mainsnak"]["datavalue"]["value"]["latitude"], 47.680124);
        assert_eq!(c["mainsnak"]["datavalue"]["value"]["longitude"], 16.587123);
        assert_eq!(c["references"][0]["snaks"]["P143"][0]["datavalue"]["value"]["id"], "Q565");
        assert_eq!(d["claims"][3]["mainsnak"]["datavalue"]["value"]["id"], "Q28");
        assert_eq!(d["claims"][4]["mainsnak"]["datavalue"]["value"], json!({ "text": "Erzsébet utca 2", "language": "hu" }));
        assert_eq!(d["sitelinks"]["commonswiki"]["title"], "Category:Lenck Villa (Sopron)");
    }

    /// Asks Wikidata: `cargo test -p matcher-core -- --ignored country`.
    #[test]
    #[ignore]
    fn country_of_test_areas() {
        // Sopron (preferred Hungary, normal Austria-Hungary), Budapest VIII. kerülete.
        for q in ["Q168648", "Q597182"] {
            assert_eq!(country_of(q).unwrap().as_deref(), Some("Q28"), "{q}");
        }
    }

    #[test]
    fn a_house_type_is_a_type_of_building_with_its_tag() {
        let n = NewType {
            labels: [("en".to_string(), "Á.K.III. house type".to_string())].into(),
            class: "Q811102".into(),
            parent: Some("Q41176".into()),
            tag: Some("building:design=Á.K.III.".into()),
            area: Some("Q646473".into()),
            ..Default::default()
        };
        let d = type_data(&n, Some("Q28")).unwrap();
        let props: Vec<&str> = d["claims"].as_array().unwrap().iter().map(|c| c["mainsnak"]["property"].as_str().unwrap()).collect();
        assert_eq!(props, ["P31", "P279", "P1282", "P131", "P17"]);
        assert_eq!(d["claims"][0]["mainsnak"]["datavalue"]["value"]["id"], "Q811102");
        assert_eq!(d["claims"][2]["mainsnak"]["datavalue"]["value"], "building:design=Á.K.III.");
        // A vehicle model: its class only.
        let m = NewType { labels: [("en".to_string(), "Ikarus 55".to_string())].into(), class: "Q3231690".into(), ..Default::default() };
        let props: Vec<String> = type_data(&m, None).unwrap()["claims"].as_array().unwrap().iter().map(|c| c["mainsnak"]["property"].as_str().unwrap().to_string()).collect();
        assert_eq!(props, ["P31"]);
    }

    #[test]
    fn no_label_no_item() {
        let n = NewItem { class: "Q811979".into(), category: "X".into(), ..Default::default() };
        assert!(item_data(&n, None).is_err());
    }
}
