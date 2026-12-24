// "As in game": the player's HUD instead of the spectator one (mirv_pov command).
// Official HLAE for CS2 doesn't have it, so our AfxHookSource2.dll is built from HLAE sources (MIT)
// with mirv_pov (pov/README.md). The user's HLAE folder stays untouched: we build a copy in
// %LOCALAPPDATA%\clipforge\hlae-pov with our hook in x64 and junctions to the real HLAE for resources
// and ffmpeg. The hook treats the folder above its x64 as the HLAE dir, so shaders, scripts and
// ffmpeg are picked up from there.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::rec::render::no_window;

const PINS_JSON: &str = include_str!("../../../assets/PINS.json");

#[derive(Debug, Clone, Serialize)]
pub struct PovStatus {
    pub available: bool,
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

static POV_DIR: OnceLock<PathBuf> = OnceLock::new();

// pov folder next to the installed exe; without it, res/pov from source
pub fn set_pov_dir(dir: PathBuf) {
    let _ = POV_DIR.set(dir);
}

fn bundled_dll() -> PathBuf {
    POV_DIR.get().filter(|d| d.exists()).cloned()
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../res/pov"))
        .join("AfxHookSource2.dll")
}

fn pinned_pov_sha256() -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(PINS_JSON)
        .map_err(|e| format!("embedded assets/PINS.json is invalid: {e}"))?;
    let sha = value
        .get("pov")
        .and_then(|p| p.get("sha256"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| "assets/PINS.json has no valid pov.sha256".to_string())?;
    Ok(sha)
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verifies a local POV hook file against the SHA-256 pinned in `assets/PINS.json`. Never network.
pub fn verify_hook_file(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!(
            "the patched HLAE hook with mirv_pov is missing: {}",
            path.display()
        ));
    }
    let expected = pinned_pov_sha256()?;
    let got = sha256_file(path)?;
    if !got.eq_ignore_ascii_case(&expected) {
        return Err(format!(
            "the patched HLAE hook hash doesn't match assets/PINS.json (expected {expected}, got {got}): {}",
            path.display()
        ));
    }
    Ok(())
}

/// Availability of the bundled hook (local-only, runtime SHA-256 verified against the pin).
pub fn availability() -> Result<PathBuf, String> {
    let dll = bundled_dll();
    verify_hook_file(&dll)?;
    Ok(dll)
}

/// Whether a mirv_pov-capable HLAE hook is available locally with a matching pinned SHA-256.
pub fn available() -> bool {
    availability().is_ok()
}

/// Local status of the bundled patched hook (exe-adjacent `pov/` or dev `res/pov`). Never uses the network.
/// A present-but-mismatched hook is reported unavailable with a warning instead of being used.
pub fn status() -> PovStatus {
    status_at(&bundled_dll())
}

/// Status for an explicit hook path (used by tests and by `status()`).
pub fn status_at(dll: &Path) -> PovStatus {
    match verify_hook_file(dll) {
        Ok(()) => PovStatus {
            available: true,
            path: Some(dll.to_string_lossy().into_owned()),
            warning: None,
        },
        Err(e) => PovStatus {
            available: false,
            path: None,
            warning: dll.is_file().then_some(e),
        },
    }
}

fn own_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("clipforge").join("hlae-pov")
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok() == y.modified().ok(),
        _ => false,
    }
}

fn copy_if_changed(from: &Path, to: &Path) -> Result<(), String> {
    if same_file(from, to) { return Ok(()); }
    fs::copy(from, to).map_err(|e| format!("{}: {e}", to.display()))?;
        // same mtime as the original, that's how we tell next time that the copy is fresh
    if let Ok(t) = fs::metadata(from).and_then(|m| m.modified()) {
        let _ = fs::File::options().write(true).open(to).and_then(|f| f.set_modified(t));
    }
    Ok(())
}

// junction to the HLAE folder: no admin rights needed, takes no space
fn link_dir(link: &Path, target: &Path) -> Result<(), String> {
    if !target.exists() { return Ok(()); }
    if link.exists() || fs::symlink_metadata(link).is_ok() {
    // already points to the same folder: nothing to do; to another one (HLAE moved): recreate
        if fs::canonicalize(link).ok() == fs::canonicalize(target).ok() { return Ok(()); }
        let _ = fs::remove_dir(link);
    }
    let mut cmd = Command::new("cmd");
    cmd.arg("/c").arg("mklink").arg("/J").arg(link).arg(target);
    no_window(&mut cmd);
    let ok = cmd.output().map(|o| o.status.success()).unwrap_or(false);
    if ok { Ok(()) } else { Err(t!("couldn't create link {link}", link = link.display())) }
}

// Prepares the HLAE copy with mirv_pov and returns its hook path (for -hookDllPath)
pub fn prepare(hlae_dir: &Path) -> Result<PathBuf, String> {
    let ours = availability()?;
    if !ours.exists() { return Err(t!("the app is missing the HLAE hook with mirv_pov (pov\\AfxHookSource2.dll)").into()); }
    let src_x64 = hlae_dir.join("x64");
    if !src_x64.is_dir() { return Err(t!("HLAE has no x64 folder: {dir}", dir = hlae_dir.display())); }
    let dir = own_dir();
    let x64 = dir.join("x64");
    fs::create_dir_all(&x64).map_err(|e| e.to_string())?;
        // libraries the hook loads from its own folder (OpenEXR, MSVC runtime etc.)
    for e in fs::read_dir(&src_x64).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        if !p.is_file() { continue; }
        let name = e.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case("AfxHookSource2.dll") { continue; }
        copy_if_changed(&p, &x64.join(&name))?;
    }
    copy_if_changed(&ours, &x64.join("AfxHookSource2.dll"))?;
    for sub in ["resources", "ffmpeg"] {
        link_dir(&dir.join(sub), &hlae_dir.join(sub))?;
    }
    Ok(x64.join("AfxHookSource2.dll"))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_hook_hash_check_rejects_tampered_copy() {
        // The shipped res/pov hook matches the embedded pin.
        assert!(verify_hook_file(&bundled_dll()).is_ok());

        let root = std::env::temp_dir().join(format!("fl_pov_hash_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let good = root.join("good.dll");
        fs::copy(bundled_dll(), &good).unwrap();
        assert!(verify_hook_file(&good).is_ok());
        let st = status_at(&good);
        assert!(st.available && st.path.is_some() && st.warning.is_none());

        let bad = root.join("bad.dll");
        fs::write(&bad, b"tampered hook").unwrap();
        let err = verify_hook_file(&bad).unwrap_err();
        assert!(err.contains("doesn't match assets/PINS.json"), "{err}");
        let st = status_at(&bad);
        assert!(!st.available);
        assert!(st.path.is_none());
        assert!(st.warning.is_some_and(|w| w.contains("doesn't match")));
        let missing = status_at(&root.join("missing.dll"));
        assert!(!missing.available && missing.warning.is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
