//! OSM access tokens, one per server: the Keychain on Apple systems, a file
//! in the app's data folder elsewhere.

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn entry(server: &str) -> Option<keyring::Entry> {
    keyring::Entry::new("com.basilical.mapenricher", &format!("osm-token-{server}")).ok()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn get(_data_dir: &std::path::Path, server: &str) -> Option<String> {
    entry(server)?.get_password().ok()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn set(_data_dir: &std::path::Path, server: &str, token: Option<&str>) -> anyhow::Result<()> {
    let e = entry(server).ok_or_else(|| anyhow::anyhow!("no keychain"))?;
    match token {
        Some(t) => e.set_password(t)?,
        None => {
            let _ = e.delete_credential();
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn path(data_dir: &std::path::Path, server: &str) -> std::path::PathBuf {
    data_dir.join(format!("osm-token-{server}"))
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn get(data_dir: &std::path::Path, server: &str) -> Option<String> {
    std::fs::read_to_string(path(data_dir, server)).ok().map(|s| s.trim().to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn set(data_dir: &std::path::Path, server: &str, token: Option<&str>) -> anyhow::Result<()> {
    match token {
        Some(t) => std::fs::write(path(data_dir, server), t)?,
        None => {
            let _ = std::fs::remove_file(path(data_dir, server));
        }
    }
    Ok(())
}
