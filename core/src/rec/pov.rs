// "As in game": the player's HUD instead of the spectator one (mirv_pov command).
// Official HLAE for CS2 doesn't have it, so our AfxHookSource2.dll is built from HLAE sources (MIT)
// with mirv_pov (pov/README.md). The user's HLAE folder stays untouched: we build a copy in
// %LOCALAPPDATA%\clipforge\hlae-pov with our hook in x64 and junctions to the real HLAE for resources
// and ffmpeg. The hook treats the folder above its x64 as the HLAE dir, so shaders, scripts and
// ffmpeg are picked up from there.
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::rec::render::no_window;

#[derive(Debug, Clone, Serialize)]
pub struct PovStatus {
    pub available: bool,
    pub path: Option<String>,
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

/// Whether a mirv_pov-capable HLAE hook is available locally (no download).
pub fn available() -> bool {
    bundled_dll().is_file()
}

/// Local status of the bundled patched hook (exe-adjacent `pov/` or dev `res/pov`). Never downloads.
pub fn status() -> PovStatus {
    let dll = bundled_dll();
    let available = dll.is_file();
    PovStatus {
        available,
        path: available.then(|| dll.to_string_lossy().into_owned()),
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
    let ours = bundled_dll();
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
