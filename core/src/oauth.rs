//! Logging in to OSM: OAuth 2 with PKCE, the app registered as a public
//! (non-confidential) client. The redirect is "out of band": OSM shows the
//! code and the user pastes it into the app, which needs no URL scheme or
//! local port, on the Mac as on an iPad.

use anyhow::{bail, Context, Result};
use base64::Engine;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub const REDIRECT_URI: &str = "urn:ietf:wg:oauth:2.0:oob";
const SCOPES: &str = "read_prefs write_api";

pub struct Server {
    /// Settings and keychain key.
    pub key: &'static str,
    pub label: &'static str,
    pub web: &'static str,
    pub api: &'static str,
    /// The app's registration on that server (OAuth 2 applications in the
    /// account's settings); empty until registered.
    pub client_id: &'static str,
    /// The test server has its own database: uploads go there as copies.
    pub test: bool,
}

pub const SERVERS: &[Server] = &[
    Server {
        key: "osm",
        label: "openstreetmap.org",
        web: "https://www.openstreetmap.org",
        api: "https://api.openstreetmap.org/api/0.6",
        client_id: "429XFbHdMjJXkYixUbs-PMelabs9GKTGyPCNXqU5ITA",
        test: false,
    },
    Server {
        key: "dev",
        label: "Test server (copies)",
        web: "https://master.apis.dev.openstreetmap.org",
        api: "https://master.apis.dev.openstreetmap.org/api/0.6",
        client_id: "Skvw31ilKubiu4tx97GN2_MJTGN6Uc6ab3NUz-Kqaxo",
        test: true,
    },
];

pub fn server(key: &str) -> Result<&'static Server> {
    SERVERS.iter().find(|s| s.key == key).with_context(|| format!("unknown server {key}"))
}

fn client_id(s: &Server) -> Result<&'static str> {
    if s.client_id.is_empty() {
        bail!("The app is not registered on {} yet (OAuth 2 applications in the account settings).", s.label);
    }
    Ok(s.client_id)
}

/// The login page to open in the browser, and the PKCE verifier to keep for
/// the code exchange.
pub fn authorize_url(s: &Server) -> Result<(String, String)> {
    let (verifier, challenge) = pkce()?;
    let url = format!(
        "{}/oauth2/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={challenge}&code_challenge_method=S256",
        s.web,
        urlencoding::encode(client_id(s)?),
        urlencoding::encode(REDIRECT_URI),
        urlencoding::encode(SCOPES),
    );
    Ok((url, verifier))
}

/// A PKCE verifier and its S256 challenge.
pub fn pkce() -> Result<(String, String)> {
    let mut raw = [0u8; 32];
    getrandom::getrandom(&mut raw).map_err(|e| anyhow::anyhow!("random: {e}"))?;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let verifier = b64.encode(raw);
    let challenge = b64.encode(Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

pub(crate) fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(crate::wikidata::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()?)
}

/// Trades the pasted code for an access token.
pub fn exchange(s: &Server, code: &str, verifier: &str) -> Result<String> {
    let resp = client()?
        .post(format!("{}/oauth2/token", s.web))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.trim()),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", client_id(s)?),
            ("code_verifier", verifier),
        ])
        .send()?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().unwrap_or_default();
    match body["access_token"].as_str() {
        Some(t) if status.is_success() => Ok(t.to_string()),
        _ => bail!("{} refused the code ({status}): {}", s.label, body["error_description"].as_str().unwrap_or("")),
    }
}

/// The account's display name; also tells whether a saved token still works.
pub fn user_name(s: &Server, token: &str) -> Result<String> {
    let resp = client()?.get(format!("{}/user/details.json", s.api)).bearer_auth(token).send()?;
    if !resp.status().is_success() {
        bail!("{} answered {}", s.label, resp.status());
    }
    let body: serde_json::Value = resp.json()?;
    body["user"]["display_name"].as_str().map(String::from).context("no display name in user details")
}
