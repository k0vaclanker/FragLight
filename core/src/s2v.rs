// Source 2 Viewer CLI (ValveResourceFormat) exports assets from the installed CS2's pak01: weapon
// sounds for the bodycam and models for its install. We ship no Valve assets, everything comes from the game.
// The CLI is downloaded once to %LOCALAPPDATA%\clipforge\s2v\<version>.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// One download or export at a time
pub static BUSY: Mutex<()> = Mutex::new(());

/// pinned: the CLI and its export format change between releases
pub const S2V_VERSION: &str = "20.1";

fn cli_dir() -> PathBuf {
    let b = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    b.join("clipforge").join("s2v").join(S2V_VERSION)
}

pub fn ensure_cli() -> Result<PathBuf, String> {
    let dir = cli_dir();
    let exe = dir.join("Source2Viewer-CLI.exe");
    if exe.is_file() {
        return Ok(exe);
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("cli.zip");
    let url = format!("https://github.com/ValveResourceFormat/ValveResourceFormat/releases/download/{S2V_VERSION}/cli-windows-x64.zip");
    crate::rec::asset_net::download(&url, &zip, &|_, _| {}).map_err(|e| t!("could not download Source 2 Viewer: {e}", e))?;
    let mut cmd = Command::new("tar");
    cmd.arg("-xf").arg(&zip).arg("-C").arg(&dir);
    crate::util::no_window(&mut cmd);
    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    let _ = fs::remove_file(&zip);
    if !ok || !exe.is_file() {
        return Err(t!("could not unpack Source 2 Viewer").into());
    }
    Ok(exe)
}

/// cs2.exe → game\csgo
pub fn csgo_dir(cs2: &str) -> Option<PathBuf> {
    let game = Path::new(cs2).parent()?.parent()?.parent()?;
    let d = game.join("csgo");
    d.is_dir().then_some(d)
}
