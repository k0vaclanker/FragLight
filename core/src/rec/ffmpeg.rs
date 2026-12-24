// Where to get ffmpeg. HLAE records through ffmpeg but doesn't ship it: the HLAE installer puts it
// elsewhere (path in HLAE\ffmpeg\ffmpeg.ini) or into HLAE\ffmpeg\bin, and the zip version has none.
// Order: path from ffmpeg.ini → HLAE\ffmpeg\bin → our own copy in %LOCALAPPDATA%\clipforge\ffmpeg
// (installed explicitly via assets.update; no automatic network retrieval in the fork).
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rec::render::no_window;

fn hlae_dir(hlae: &str) -> Option<PathBuf> {
    Path::new(hlae).parent().map(Path::to_path_buf)
}

// path from HLAE\ffmpeg\ffmpeg.ini ([Ffmpeg] Path=...)
fn from_ini(dir: &Path) -> Option<PathBuf> {
    let ini = fs::read_to_string(dir.join("ffmpeg").join("ffmpeg.ini")).ok()?;
    let p = ini.lines().find_map(|l| l.trim().strip_prefix("Path=").map(|v| PathBuf::from(v.trim())))?;
    p.exists().then_some(p)
}

// ffmpeg that HLAE finds without help
fn hlae_bin(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("ffmpeg").join("bin").join("ffmpeg.exe");
    p.exists().then_some(p)
}

// same folder regardless of letter case and slash direction (settings may keep a differently written path)
fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

pub const VERSION_FILE: &str = "clipforge_version.txt";

fn own_dir() -> PathBuf {
    crate::rec::assets::default_assets_root().join("ffmpeg")
}

fn own() -> Option<PathBuf> {
    let dir = own_dir();
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    [dir.join("bin").join(exe), dir.join(exe)]
        .into_iter()
        .find(|p| p.is_file())
}

// Sidecar/headless mode supplies an explicit ffmpeg path; it always wins over discovery and never
// triggers network access. GUI builds leave this unset.
static EXPLICIT: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub fn set_explicit_path(path: Option<PathBuf>) {
    if let Ok(mut g) = EXPLICIT.lock() {
        *g = path;
    }
}

fn explicit() -> Option<PathBuf> {
    EXPLICIT.lock().ok().and_then(|g| g.clone()).filter(|p| p.exists())
}

pub fn find(hlae: &str) -> Option<PathBuf> {
    if let Some(p) = explicit() { return Some(p); }
    let dir = hlae_dir(hlae);
    dir.as_deref().and_then(hlae_bin).or_else(|| dir.as_deref().and_then(from_ini)).or_else(own).or_else(installed)
}

// ffmpeg from an installed HLAE: we moved to our own HLAE copy (its zip has no ffmpeg),
// but an older install already has one, so don't copy it twice
fn installed() -> Option<PathBuf> {
    [r"C:\Program Files (x86)\HLAE", r"C:\Program Files\HLAE"].iter().find_map(|d| hlae_bin(Path::new(d)))
}

// ffmpeg that has to be passed to HLAE explicitly (not in HLAE\ffmpeg\bin), or None if HLAE finds its own
pub fn for_hlae(hlae: &str) -> Option<PathBuf> {
    if let Some(p) = explicit() { return Some(p); }
    let dir = hlae_dir(hlae)?;
    if hlae_bin(&dir).is_some() { return None; }
    from_ini(&dir).or_else(own).or_else(installed)
}

// cfg lines for HLAE recording setting `name` with output params `out` (like mirv_streams settings
// add ffmpeg). With an explicit ffmpeg it's ffmpegEx: path and input are set in full, in pieces
// (options, options+) because the game console limits command length.
pub fn hlae_setting(name: &str, out: &str, exe: Option<&Path>) -> String {
    match exe {
        None => format!("mirv_streams settings add ffmpeg {name} \"{out}\"\n"),
        Some(exe) => format!(
            "mirv_streams settings add ffmpegEx {name} \"\"\n\
             mirv_streams settings edit {name} options \"{{QUOTE}}{}{{QUOTE}} -f rawvideo -pixel_format {{PIXEL_FORMAT}}\"\n\
             mirv_streams settings edit {name} options+ \" -framerate {{FRAMERATE}} -video_size {{WIDTH}}x{{HEIGHT}} -i pipe:0 \"\n\
             mirv_streams settings edit {name} options+ \"{out}\"\n",
            exe.display()
        ),
    }
}

#[derive(Serialize)]
pub struct FfmpegStatus {
    pub path: Option<String>,
    // "hlae": next to HLAE, "ini": path from HLAE's ffmpeg.ini, "own": our copy, null: none
    pub source: Option<String>,
}

pub fn ffmpeg_status(hlae: String) -> FfmpegStatus {
    let dir = hlae_dir(&hlae);
    let (path, source) = if let Some(p) = dir.as_deref().and_then(hlae_bin) { (Some(p), Some("hlae")) }
        else if let Some(p) = dir.as_deref().and_then(from_ini) { (Some(p), Some("ini")) }
        else if let Some(p) = own() { (Some(p), Some("own")) }
        else { (None, None) };
    FfmpegStatus { path: path.map(|p| p.to_string_lossy().into_owned()), source: source.map(String::from) }
}

// ffmpeg that actually starts: the file existing isn't enough (a broken file, an antivirus
// that blanked it, a blocked file); that was how "CreateProcessW" in the game came about
pub fn works(p: &Path) -> bool {
    let mut cmd = Command::new(p);
    cmd.arg("-version");
    no_window(&mut cmd);
    cmd.output().map(|o| o.status.success() && o.stdout.starts_with(b"ffmpeg")).unwrap_or(false)
}

// Resolves an existing usable ffmpeg without any network access (automatic unpinned retrieval
// are disabled in this fork; explicit updates go through the sidecar `assets.update` path).
pub fn resolve_ffmpeg(hlae: String) -> Result<String, String> {
    let hdir = hlae_dir(&hlae);
    let own_hlae = hdir.clone().filter(|d| same_dir(d, &crate::rec::hlae::own_dir()));
    let candidates = [
        hdir.as_deref().and_then(hlae_bin), hdir.as_deref().and_then(from_ini), own(), installed(),
    ];
    // Our own HLAE finds ffmpeg only in its ffmpeg\bin. An ffmpeg from somewhere else (an old HLAE in
    // Program Files, ffmpeg.ini) used to be passed to the game by full path, and the game failed to start
    // it ("CreateProcessW"): copy a working one next to our HLAE instead
    if let Some(src) = candidates.iter().flatten().find(|p| works(p)) {
        let Some(d) = &own_hlae else { return Ok(src.to_string_lossy().into_owned()) };
        let dst = d.join("ffmpeg").join("bin").join("ffmpeg.exe");
        if *src == dst { return Ok(dst.to_string_lossy().into_owned()); }
        if let Some(dst_dir) = dst.parent()
            && fs::create_dir_all(dst_dir).is_ok()
        {
            let mut copied = fs::copy(src, &dst).is_ok();
            // shared FFmpeg-Builds archives need their DLLs next to ffmpeg.exe
            if copied && let Some(parent) = src.parent()
                && let Ok(entries) = fs::read_dir(parent)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.as_path() == src.as_path() || !p.is_file() { continue; }
                    let is_dll = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"));
                    if is_dll && let Some(name) = p.file_name()
                        && fs::copy(&p, dst_dir.join(name)).is_err()
                    {
                        copied = false;
                        break;
                    }
                }
            }
            if copied && works(&dst) {
                return Ok(dst.to_string_lossy().into_owned());
            }
        }
        return Ok(src.to_string_lossy().into_owned());
    }
    Err(format!(
        "no usable ffmpeg found next to HLAE or in the managed root (automatic retrieval is disabled; use assets.update in the sidecar or place ffmpeg manually): {hlae}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_tells_broken_from_real() {
        let dir = std::env::temp_dir().join("fl_ffmpeg_test");
        let _ = fs::create_dir_all(&dir);
        let fake = dir.join("ffmpeg.exe");
        fs::write(&fake, b"not an exe").unwrap();
        assert!(!works(&fake));
        assert!(!works(&dir.join("missing.exe")));
        let _ = fs::remove_dir_all(&dir);
        // a real one, if this PC has it
        let real = own_dir().parent().unwrap().join("hlae").join("ffmpeg").join("bin").join("ffmpeg.exe");
        if real.exists() { assert!(works(&real)); }
        let managed = own();
        if let Some(p) = managed {
            assert!(p.exists());
        }
    }
}
