//! Per-player preferences that survive restarts. Browser: localStorage.
//! Native: one file per key under `$XDG_CONFIG_HOME/rexsilvae`.

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(target_arch = "wasm32")]
pub fn load(key: &str) -> Option<String> {
    storage()?.get_item(&format!("rex.{key}")).ok()?
}

#[cfg(target_arch = "wasm32")]
pub fn save(key: &str, value: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(&format!("rex.{key}"), value);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("rexsilvae"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load(key: &str) -> Option<String> {
    std::fs::read_to_string(dir()?.join(key)).ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save(key: &str, value: &str) {
    let Some(dir) = dir() else { return };
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(key), value)) {
        bevy::log::warn!("could not save preference {key}: {e}");
    }
}
