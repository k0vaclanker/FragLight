//! Explicit recording-asset management (Slice 5 binary ownership).
//!
//! Local status is filesystem-only; explicit check/update may use the network (official
//! advancedfx/advancedfx HLAE releases and the pinned FFmpeg-Builds manifest in `assets/PINS.json`).
//! The recording/render path never calls these network functions; the sidecar only invokes them
//! from the explicit `assets.*` protocol methods.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rec::asset_net;
use crate::rec::ffmpeg;
use crate::rec::hlae;
use crate::rec::pov;
use crate::rec::render::no_window;

const PINS_JSON: &str = include_str!("../../../assets/PINS.json");

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct Pins {
    hlae: HlaePins,
    ffmpeg: FfmpegPins,
    #[serde(default)]
    pov: Option<PovPin>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct HlaePins {
    source: Option<String>,
    release_api: Option<String>,
    releases: HashMap<String, HlaePin>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct HlaePin {
    asset: Option<String>,
    url: String,
    size: Option<u64>,
    sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct FfmpegPins {
    source: Option<String>,
    version: String,
    license: Option<String>,
    assets: HashMap<String, FfmpegPin>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct FfmpegPin {
    archive: String,
    url: String,
    size: u64,
    sha256: String,
    root: Option<String>,
    executable: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct PovPin {
    version: Option<String>,
    file: Option<String>,
    sha256: String,
    license: Option<String>,
    note: Option<String>,
}

fn pins() -> Pins {
    serde_json::from_str(PINS_JSON).expect("embedded assets/PINS.json is valid")
}

pub fn normalize_version(v: &str) -> String {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .to_ascii_lowercase()
}

pub fn default_assets_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("clipforge")
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone)]
pub struct AssetPaths {
    pub root: PathBuf,
    pub managed_hlae_dir: PathBuf,
    pub managed_ffmpeg_dir: PathBuf,
    pub inspect_hlae_dir: PathBuf,
    pub hlae_overridden: bool,
    pub inspect_ffmpeg_path: Option<PathBuf>,
    pub ffmpeg_overridden: bool,
}

pub fn resolve_paths(
    assets_dir: Option<&str>,
    hlae_dir: Option<&str>,
    ffmpeg_path: Option<&str>,
) -> AssetPaths {
    let root = non_empty(assets_dir)
        .map(PathBuf::from)
        .unwrap_or_else(default_assets_root);
    let managed_hlae_dir = root.join("hlae");
    let managed_ffmpeg_dir = root.join("ffmpeg");
    let (inspect_hlae_dir, hlae_overridden) = match non_empty(hlae_dir) {
        Some(d) => (PathBuf::from(d), true),
        None => (managed_hlae_dir.clone(), false),
    };
    let inspect_ffmpeg_path = non_empty(ffmpeg_path).map(PathBuf::from);
    let ffmpeg_overridden = inspect_ffmpeg_path.is_some();
    AssetPaths {
        root,
        managed_hlae_dir,
        managed_ffmpeg_dir,
        inspect_hlae_dir,
        hlae_overridden,
        inspect_ffmpeg_path,
        ffmpeg_overridden,
    }
}

fn managed_paths(paths: &AssetPaths) -> AssetPaths {
    AssetPaths {
        root: paths.root.clone(),
        managed_hlae_dir: paths.managed_hlae_dir.clone(),
        managed_ffmpeg_dir: paths.managed_ffmpeg_dir.clone(),
        inspect_hlae_dir: paths.managed_hlae_dir.clone(),
        hlae_overridden: false,
        inspect_ffmpeg_path: None,
        ffmpeg_overridden: false,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(x), Ok(y)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return x == y;
    }
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HlaeStatus {
    pub dir: String,
    pub path: Option<String>,
    pub installed: bool,
    pub version: Option<String>,
    pub source: String,
    pub usable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub path: Option<String>,
    pub installed: bool,
    pub version: Option<String>,
    pub source: String,
    pub usable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetsStatus {
    pub assets_dir: String,
    pub hlae: HlaeStatus,
    pub ffmpeg: FfmpegStatus,
    pub pov: pov::PovStatus,
}

fn hlae_status(paths: &AssetPaths) -> HlaeStatus {
    let dir = &paths.inspect_hlae_dir;
    let exe = hlae::find_hlae(dir);
    let installed = exe.is_some();
    let hook_ok = exe
        .as_ref()
        .and_then(|e| e.parent())
        .map(|base| hlae::hook_present(base))
        .unwrap_or(false)
        || hlae::hook_present(dir);
    let usable = installed && hook_ok;
    let version = if installed {
        hlae::version(dir).or_else(|| {
            exe.as_ref()
                .and_then(|e| e.parent())
                .and_then(hlae::version)
        })
    } else {
        None
    };
    let source = if !installed {
        "unknown".to_string()
    } else if paths.hlae_overridden && !same_path(dir, &paths.managed_hlae_dir) {
        "custom".to_string()
    } else {
        "managed".to_string()
    };
    HlaeStatus {
        dir: dir.to_string_lossy().into_owned(),
        path: exe.map(|p| p.to_string_lossy().into_owned()),
        installed,
        version,
        source,
        usable,
    }
}

fn ffmpeg_exe_name() -> &'static str {
    if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }
}

fn managed_ffmpeg_candidates(dir: &Path) -> Vec<PathBuf> {
    let exe = ffmpeg_exe_name();
    vec![dir.join("bin").join(exe), dir.join(exe)]
}

fn ffmpeg_version_near(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let mut dirs = vec![parent.to_path_buf()];
    if let Some(grand) = parent.parent() {
        dirs.push(grand.to_path_buf());
    }
    for dir in dirs {
        if let Ok(s) = fs::read_to_string(dir.join(ffmpeg::VERSION_FILE)) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn ffmpeg_status(paths: &AssetPaths) -> FfmpegStatus {
    let (path, installed, source) = if let Some(over) = &paths.inspect_ffmpeg_path {
        let installed = over.is_file();
        let source = if !installed {
            "unknown"
        } else if managed_ffmpeg_candidates(&paths.managed_ffmpeg_dir)
            .iter()
            .any(|p| same_path(p, over))
        {
            "managed"
        } else {
            "custom"
        };
        (Some(over.clone()), installed, source.to_string())
    } else {
        managed_ffmpeg_candidates(&paths.managed_ffmpeg_dir)
            .into_iter()
            .find(|p| p.is_file())
            .map(|found| (Some(found), true, "managed".to_string()))
            .unwrap_or((None, false, "unknown".to_string()))
    };
    let version = path
        .as_deref()
        .filter(|p| p.is_file())
        .and_then(ffmpeg_version_near);
    FfmpegStatus {
        path: path.map(|p| p.to_string_lossy().into_owned()),
        installed,
        version,
        source,
        usable: installed,
    }
}

fn status_for_paths(paths: &AssetPaths) -> AssetsStatus {
    AssetsStatus {
        assets_dir: paths.root.to_string_lossy().into_owned(),
        hlae: hlae_status(paths),
        ffmpeg: ffmpeg_status(paths),
        pov: pov::status(),
    }
}

/// Local-only structured status (no network). Overrides are inspection targets for this call.
pub fn status(
    assets_dir: Option<&str>,
    hlae_dir: Option<&str>,
    ffmpeg_path: Option<&str>,
) -> AssetsStatus {
    let paths = resolve_paths(assets_dir, hlae_dir, ffmpeg_path);
    status_for_paths(&paths)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCheck {
    pub current: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetsCheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hlae: Option<AssetCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg: Option<AssetCheck>,
}

fn pinned_hlae_release<'a>(pins: &'a Pins, tag: &str) -> Option<&'a HlaePin> {
    pins.hlae
        .releases
        .get(tag)
        .or_else(|| {
            pins.hlae
                .releases
                .iter()
                .find(|(k, _)| normalize_version(k) == normalize_version(tag))
                .map(|(_, v)| v)
        })
}

fn evaluate_hlae_release(current: Option<String>, rel: &asset_net::ReleaseInfo, pins: &Pins) -> AssetCheck {
    let pinned = pinned_hlae_release(pins, &rel.tag);
    let (sha256, size, verified_by) = if let Some(sha) = rel.sha256.clone() {
        (
            Some(sha),
            rel.size,
            Some("github_digest".to_string()),
        )
    } else if let Some(pin) = pinned {
        (
            Some(pin.sha256.clone()),
            pin.size.or(rel.size),
            Some("pinned_manifest".to_string()),
        )
    } else {
        (None, rel.size, None)
    };
    let same = current
        .as_deref()
        .map(normalize_version)
        .is_some_and(|v| v == normalize_version(&rel.tag));
    let verifiable = sha256.is_some();
    let update_available = verifiable && !same;
    let error = if !verifiable && !same {
        Some(format!(
            "no verifiable SHA-256 digest for HLAE release {} (neither GitHub asset digest nor pinned manifest entry); update disabled",
            rel.tag
        ))
    } else {
        None
    };
    AssetCheck {
        current,
        latest: Some(rel.tag.clone()),
        update_available,
        url: Some(rel.url.clone()),
        sha256,
        size,
        verified_by,
        error,
    }
}

fn check_hlae(paths: &AssetPaths) -> AssetCheck {
    let current = hlae_status(paths).version;
    let rel = match asset_net::latest_release_info() {
        Ok(r) => r,
        Err(e) => {
            return AssetCheck {
                current,
                latest: None,
                update_available: false,
                url: None,
                sha256: None,
                size: None,
                verified_by: None,
                error: Some(format!("couldn't get the latest HLAE version: {e}")),
            };
        }
    };
    evaluate_hlae_release(current, &rel, &pins())
}

fn ffmpeg_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

fn check_ffmpeg(paths: &AssetPaths) -> AssetCheck {
    let current = ffmpeg_status(paths).version;
    let pins = pins();
    let platform = ffmpeg_platform();
    let Some(asset) = pins.ffmpeg.assets.get(platform) else {
        return AssetCheck {
            current,
            latest: Some(pins.ffmpeg.version.clone()),
            update_available: false,
            url: None,
            sha256: None,
            size: None,
            verified_by: Some("pinned_manifest".to_string()),
            error: Some(format!(
                "no pinned FFmpeg manifest entry for platform {platform}"
            )),
        };
    };
    let same = current
        .as_deref()
        .map(normalize_version)
        .is_some_and(|v| v == normalize_version(&pins.ffmpeg.version));
    AssetCheck {
        current,
        latest: Some(pins.ffmpeg.version.clone()),
        update_available: !same,
        url: Some(asset.url.clone()),
        sha256: Some(asset.sha256.clone()),
        size: Some(asset.size),
        verified_by: Some("pinned_manifest".to_string()),
        error: None,
    }
}

/// Explicit check: HLAE queries the official GitHub latest release; FFmpeg reports the pinned
/// manifest entry (no network). Per-asset failures are returned in the asset entry, not as Err.
pub fn check(
    asset: &str,
    assets_dir: Option<&str>,
    hlae_dir: Option<&str>,
    ffmpeg_path: Option<&str>,
) -> Result<AssetsCheck, String> {
    let paths = resolve_paths(assets_dir, hlae_dir, ffmpeg_path);
    let want_hlae = matches!(asset, "all" | "hlae");
    let want_ffmpeg = matches!(asset, "all" | "ffmpeg");
    if !want_hlae && !want_ffmpeg {
        return Err(format!("unsupported asset: {asset}"));
    }
    Ok(AssetsCheck {
        hlae: want_hlae.then(|| check_hlae(&paths)),
        ffmpeg: want_ffmpeg.then(|| check_ffmpeg(&paths)),
    })
}

#[derive(Debug, Clone)]
pub struct AssetProgress {
    pub asset: &'static str,
    pub step: &'static str,
    pub done: f64,
    pub total: f64,
    pub progress: f64,
}

impl AssetProgress {
    pub fn new(asset: &'static str, step: &'static str, done: f64, total: f64) -> Self {
        let done = if done.is_finite() && done >= 0.0 { done } else { 0.0 };
        let total = if total.is_finite() && total > 0.0 { total } else { 0.0 };
        let progress = if total > 0.0 {
            (done / total).clamp(0.0, 1.0)
        } else if done > 0.0 {
            1.0
        } else {
            0.0
        };
        AssetProgress {
            asset,
            step,
            done,
            total,
            progress,
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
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

fn verify_archive_file(
    path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
    asset: &'static str,
    on: &dyn Fn(AssetProgress),
) -> Result<(), String> {
    on(AssetProgress::new(asset, "verify", 0.0, 1.0));
    let meta = fs::metadata(path).map_err(|e| format!("downloaded archive missing: {e}"))?;
    if let Some(size) = expected_size
        && size > 0
        && meta.len() != size
    {
        return Err(format!(
            "downloaded archive size {} doesn't match expected {size}",
            meta.len()
        ));
    }
    let got = sha256_file(path)?;
    if !got.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "downloaded archive checksum mismatch (expected {expected_sha256}, got {got})"
        ));
    }
    on(AssetProgress::new(asset, "verify", 1.0, 1.0));
    Ok(())
}

fn extract_archive(archive: &Path, dest: &Path, label: &str) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let mut cmd = Command::new("tar");
    cmd.arg("-xf").arg(archive).arg("-C").arg(dest);
    no_window(&mut cmd);
    if !crate::rec::quiet_status(&mut cmd).map(|s| s.success()).unwrap_or(false) {
        return Err(format!("could not unpack {label} archive"));
    }
    Ok(())
}

fn collect_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf()];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p.clone());
                stack.push(p);
            }
        }
    }
    dirs
}

fn locate_ffmpeg_root(unpack: &Path, asset: &FfmpegPin) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Some(root) = &asset.root {
        let preferred = unpack.join(root);
        if preferred.is_dir() {
            candidates.push(preferred);
        }
    }
    candidates.extend(collect_dirs(unpack));
    for dir in candidates {
        let has_files = asset.files.iter().all(|f| dir.join(f).is_file());
        let has_exe = !asset.executable.is_empty() && dir.join(&asset.executable).is_file();
        if has_files && has_exe {
            return Ok(dir);
        }
    }
    Err(format!(
        "FFmpeg archive is missing required files ({})",
        asset.files.join(", ")
    ))
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

fn preserve_from_old(old: &Path, target: &Path, rel: &str) -> bool {
    let src = old.join(rel);
    let dst = target.join(rel);
    if !src.exists() || dst.exists() {
        return true;
    }
    if let Some(parent) = dst.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    if fs::rename(&src, &dst).is_ok() {
        return true;
    }
    if src.is_dir() {
        copy_dir_all(&src, &dst).is_ok()
    } else {
        fs::copy(&src, &dst).is_ok()
    }
}

// Atomic directory swap: move the old copy aside, rename the fresh copy in, restore the old copy
// if the second rename fails, carry over selected relative paths, then remove the old copy.
pub fn swap_dir_preserve(
    new_dir: &Path,
    target_dir: &Path,
    preserve: &[&str],
) -> Result<(), String> {
    let parent = match target_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let name = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset");
    let old = parent.join(format!("{name}.old"));
    let _ = fs::remove_dir_all(&old);
    let had_old = target_dir.exists();
    if had_old {
        fs::rename(target_dir, &old).map_err(|e| {
            format!(
                "{} is busy right now (close CS2): {e}",
                target_dir.display()
            )
        })?;
    }
    if let Err(e) = fs::rename(new_dir, target_dir) {
        if had_old {
            let _ = fs::rename(&old, target_dir);
        }
        return Err(format!(
            "cannot install new copy into {}: {e}",
            target_dir.display()
        ));
    }
    if had_old {
        let mut preserved = true;
        for rel in preserve {
            if !preserve_from_old(&old, target_dir, rel) {
                preserved = false;
            }
        }
        // if carrying old files over failed, keep the old folder as a fallback copy
        if preserved {
            let _ = fs::remove_dir_all(&old);
        }
    }
    Ok(())
}

fn download_with_progress(
    asset: &'static str,
    url: &str,
    dst: &Path,
    expected_size: Option<u64>,
    on: &dyn Fn(AssetProgress),
) -> Result<(), String> {
    let expected = expected_size.unwrap_or(0);
    on(AssetProgress::new(asset, "download", 0.0, expected as f64));
    let on_dl = |done_mb: f64, total_mb: f64| {
        let done = done_mb * 1048576.0;
        let total = if total_mb > 0.0 {
            total_mb * 1048576.0
        } else {
            expected as f64
        };
        on(AssetProgress::new(asset, "download", done, total));
    };
    asset_net::download(url, dst, &on_dl)
}

fn update_ffmpeg(
    paths: &AssetPaths,
    force: bool,
    on: &dyn Fn(AssetProgress),
) -> Result<bool, String> {
    let pins = pins();
    let platform = ffmpeg_platform();
    let asset = pins.ffmpeg.assets.get(platform).ok_or_else(|| {
        format!("no pinned FFmpeg manifest entry for platform {platform}")
    })?;
    let managed = managed_paths(paths);
    let current = ffmpeg_status(&managed);
    let up_to_date = current.usable
        && current
            .version
            .as_deref()
            .map(normalize_version)
            .is_some_and(|v| v == normalize_version(&pins.ffmpeg.version));
    if up_to_date && !force {
        on(AssetProgress::new("ffmpeg", "complete", 1.0, 1.0));
        return Ok(false);
    }
    on(AssetProgress::new("ffmpeg", "check", 1.0, 1.0));
    let target = &paths.managed_ffmpeg_dir;
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("ffmpeg");
    let tmp = parent.join(format!("{name}.download"));
    let res: Result<(), String> = (|| {
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
        let archive = tmp.join("archive");
        download_with_progress("ffmpeg", &asset.url, &archive, Some(asset.size), on)?;
        verify_archive_file(&archive, &asset.sha256, Some(asset.size), "ffmpeg", on)?;
        on(AssetProgress::new("ffmpeg", "extract", 0.0, 1.0));
        let unpack = tmp.join("unpack");
        extract_archive(&archive, &unpack, "FFmpeg")?;
        let root = locate_ffmpeg_root(&unpack, asset)?;
        let exe = root.join(&asset.executable);
        on(AssetProgress::new("ffmpeg", "verify_executable", 0.0, 1.0));
        if !ffmpeg::works(&exe) {
            return Err(format!(
                "FFmpeg downloaded but doesn't start: {}",
                exe.display()
            ));
        }
        on(AssetProgress::new("ffmpeg", "verify_executable", 1.0, 1.0));
        fs::write(root.join(ffmpeg::VERSION_FILE), &pins.ffmpeg.version)
            .map_err(|e| format!("cannot write FFmpeg version metadata: {e}"))?;
        on(AssetProgress::new("ffmpeg", "install", 0.0, 1.0));
        swap_dir_preserve(&root, target, &[])?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    match res {
        Ok(()) => {
            on(AssetProgress::new("ffmpeg", "complete", 1.0, 1.0));
            Ok(true)
        }
        Err(e) => {
            on(AssetProgress::new("ffmpeg", "error", 0.0, 0.0));
            Err(e)
        }
    }
}

fn update_hlae(
    paths: &AssetPaths,
    force: bool,
    on: &dyn Fn(AssetProgress),
) -> Result<bool, String> {
    let managed = managed_paths(paths);
    let current = hlae_status(&managed);
    on(AssetProgress::new("hlae", "check", 0.0, 1.0));
    let rel = asset_net::latest_release_info().map_err(|e| {
        on(AssetProgress::new("hlae", "error", 0.0, 0.0));
        format!("couldn't get the latest HLAE version: {e}")
    })?;
    let pins = pins();
    let pinned = pinned_hlae_release(&pins, &rel.tag);
    let (sha256, size, _verified_by) = if let Some(sha) = rel.sha256.clone() {
        (Some(sha), rel.size, Some("github_digest".to_string()))
    } else if let Some(pin) = pinned {
        (
            Some(pin.sha256.clone()),
            pin.size.or(rel.size),
            Some("pinned_manifest".to_string()),
        )
    } else {
        (None, rel.size, None)
    };
    let Some(sha256) = sha256 else {
        on(AssetProgress::new("hlae", "error", 0.0, 0.0));
        return Err(format!(
            "cannot update HLAE: no verifiable SHA-256 digest for release {}",
            rel.tag
        ));
    };
    on(AssetProgress::new("hlae", "check", 1.0, 1.0));
    let up_to_date = current.usable
        && current
            .version
            .as_deref()
            .map(normalize_version)
            .is_some_and(|v| v == normalize_version(&rel.tag));
    if up_to_date && !force {
        on(AssetProgress::new("hlae", "complete", 1.0, 1.0));
        return Ok(false);
    }
    let target = &paths.managed_hlae_dir;
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("hlae");
    let tmp = parent.join(format!("{name}.download"));
    let res: Result<(), String> = (|| {
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
        let zip = tmp.join("hlae.zip");
        download_with_progress("hlae", &rel.url, &zip, size, on)?;
        verify_archive_file(&zip, &sha256, size, "hlae", on)?;
        on(AssetProgress::new("hlae", "extract", 0.0, 1.0));
        let unpack = tmp.join("unpack");
        let new_root = hlae::unpack_hlae_archive(&zip, &unpack)?;
        hlae::validate_hlae_install(&new_root, &rel.tag)?;
        on(AssetProgress::new("hlae", "extract", 1.0, 1.0));
        on(AssetProgress::new("hlae", "install", 0.0, 1.0));
        hlae::install_hlae_dir(&new_root, target, &rel.tag)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    match res {
        Ok(()) => {
            on(AssetProgress::new("hlae", "complete", 1.0, 1.0));
            Ok(true)
        }
        Err(e) => {
            on(AssetProgress::new("hlae", "error", 0.0, 0.0));
            Err(e)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedStatus {
    pub hlae_dir: String,
    pub hlae_path: Option<String>,
    pub hlae_version: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFailure {
    pub asset: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetsUpdateResult {
    #[serde(flatten)]
    pub status: AssetsStatus,
    pub updated: Vec<String>,
    pub skipped: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<AssetFailure>,
    pub managed: ManagedStatus,
}

/// Runs both requested asset updates independently so a partial `"all"` failure still reports the
/// asset(s) that succeeded and the error(s) of the one(s) that failed.
fn run_updates(
    want_hlae: bool,
    want_ffmpeg: bool,
    mut upd_hlae: impl FnMut() -> Result<bool, String>,
    mut upd_ffmpeg: impl FnMut() -> Result<bool, String>,
) -> Result<(Vec<String>, Vec<String>, Vec<AssetFailure>), String> {
    let mut updated = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();
    if want_hlae {
        match upd_hlae() {
            Ok(true) => updated.push("hlae".to_string()),
            Ok(false) => skipped.push("hlae".to_string()),
            Err(error) => failed.push(AssetFailure {
                asset: "hlae".to_string(),
                error,
            }),
        }
    }
    if want_ffmpeg {
        match upd_ffmpeg() {
            Ok(true) => updated.push("ffmpeg".to_string()),
            Ok(false) => skipped.push("ffmpeg".to_string()),
            Err(error) => failed.push(AssetFailure {
                asset: "ffmpeg".to_string(),
                error,
            }),
        }
    }
    if updated.is_empty() && skipped.is_empty() && !failed.is_empty() {
        let message = failed
            .iter()
            .map(|f| format!("{}: {}", f.asset, f.error))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(message);
    }
    Ok((updated, skipped, failed))
}

/// Explicit user-triggered update. Writes only into the managed root (`<assetsDir>/hlae`,
/// `<assetsDir>/ffmpeg`); `hlaeDir`/`ffmpegPath` are inspection overrides for the returned status.
pub fn update(
    asset: &str,
    assets_dir: Option<&str>,
    hlae_dir: Option<&str>,
    ffmpeg_path: Option<&str>,
    force: bool,
    on: &dyn Fn(AssetProgress),
) -> Result<AssetsUpdateResult, String> {
    let paths = resolve_paths(assets_dir, hlae_dir, ffmpeg_path);
    let want_hlae = matches!(asset, "all" | "hlae");
    let want_ffmpeg = matches!(asset, "all" | "ffmpeg");
    if !want_hlae && !want_ffmpeg {
        return Err(format!("unsupported asset: {asset}"));
    }
    let (updated, skipped, failed) = run_updates(
        want_hlae,
        want_ffmpeg,
        || update_hlae(&paths, force, on),
        || update_ffmpeg(&paths, force, on),
    )?;
    let managed_paths = managed_paths(&paths);
    let managed_hlae = hlae_status(&managed_paths);
    let managed_ffmpeg = ffmpeg_status(&managed_paths);
    Ok(AssetsUpdateResult {
        status: status_for_paths(&paths),
        updated,
        skipped,
        failed,
        managed: ManagedStatus {
            hlae_dir: managed_paths.managed_hlae_dir.to_string_lossy().into_owned(),
            hlae_path: managed_hlae.path,
            hlae_version: managed_hlae.version,
            ffmpeg_path: managed_ffmpeg.path,
            ffmpeg_version: managed_ffmpeg.version,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fraglight_assets_{name}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn partial_all_update_reports_succeeded_and_failed_assets() {
        let (updated, skipped, failed) = run_updates(
            true,
            true,
            || Ok(true),
            || Err("ffmpeg download failed".into()),
        )
        .expect("partial result");
        assert_eq!(updated, vec!["hlae".to_string()]);
        assert!(skipped.is_empty());
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].asset, "ffmpeg");
        assert!(failed[0].error.contains("download failed"));

        let (updated, skipped, failed) =
            run_updates(true, true, || Ok(false), || Ok(true)).expect("both ok");
        assert_eq!(updated, vec!["ffmpeg".to_string()]);
        assert_eq!(skipped, vec!["hlae".to_string()]);
        assert!(failed.is_empty());

        // a single requested asset failing still returns the terminal error
        let err = run_updates(true, false, || Err("hlae boom".into()), || Ok(true))
            .err()
            .expect("total failure");
        assert!(err.contains("hlae: hlae boom"), "{err}");
        let err = run_updates(true, true, || Err("h".into()), || Err("f".into()))
            .err()
            .expect("total failure");
        assert!(err.contains("hlae: h") && err.contains("ffmpeg: f"), "{err}");
    }

    #[test]
    fn manifest_pins_are_legitimate_and_pov_hash_matches() {
        let pins = pins();
        assert!(!pins.ffmpeg.version.is_empty());
        for (platform, asset) in &pins.ffmpeg.assets {
            assert!(
                asset.url.starts_with(
                    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/"
                ),
                "{platform}: {}",
                asset.url
            );
            assert_eq!(asset.sha256.len(), 64, "{platform}");
            assert!(asset.size > 0, "{platform}");
            assert!(!asset.files.is_empty(), "{platform}");
        }
        assert!(!pins.hlae.releases.is_empty());
        for (tag, release) in &pins.hlae.releases {
            assert!(
                release.url.starts_with(
                    "https://github.com/advancedfx/advancedfx/releases/download/"
                ),
                "{tag}: {}",
                release.url
            );
            assert_eq!(release.sha256.len(), 64, "{tag}");
        }
        let pov = pins.pov.expect("pov pin");
        let dll = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("res")
            .join("pov")
            .join("AfxHookSource2.dll");
        assert_eq!(sha256_file(&dll).unwrap(), pov.sha256);
    }

    #[test]
    fn normalize_version_ignores_v_prefix_and_case() {
        assert_eq!(normalize_version("v2.193.2"), normalize_version("2.193.2"));
        assert_eq!(normalize_version(" V2.193.2 "), "2.193.2");
        assert_eq!(normalize_version("N-130505-g065ec55e1d"), "n-130505-g065ec55e1d");
    }

    fn fake_hlae(dir: &Path, version: Option<&str>) {
        fs::create_dir_all(dir.join("x64")).unwrap();
        fs::write(dir.join("HLAE.exe"), b"hlae").unwrap();
        fs::write(dir.join("x64").join("AfxHookSource2.dll"), b"hook").unwrap();
        if let Some(v) = version {
            fs::write(dir.join(hlae::VERSION_FILE), v).unwrap();
        }
    }

    fn fake_ffmpeg(dir: &Path, version: Option<&str>) {
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin").join(ffmpeg_exe_name()), b"ffmpeg").unwrap();
        if let Some(v) = version {
            fs::write(dir.join(ffmpeg::VERSION_FILE), v).unwrap();
        }
    }

    #[test]
    fn status_is_local_and_reports_managed_overrides_and_pov() {
        let root = temp_root("status");
        let hlae_dir = root.join("hlae");
        let ffmpeg_dir = root.join("ffmpeg");
        fake_hlae(&hlae_dir, Some("v2.193.2"));
        fake_ffmpeg(&ffmpeg_dir, Some("N-130505-g065ec55e1d"));

        let st = status(Some(&root.to_string_lossy()), None, None);
        assert_eq!(st.assets_dir, root.to_string_lossy().into_owned());
        assert_eq!(st.hlae.dir, hlae_dir.to_string_lossy().into_owned());
        assert!(st.hlae.installed);
        assert!(st.hlae.usable);
        assert_eq!(st.hlae.version.as_deref(), Some("v2.193.2"));
        assert_eq!(st.hlae.source, "managed");
        assert!(st.hlae.path.as_deref().is_some_and(|p| p.ends_with("HLAE.exe")));
        assert!(st.ffmpeg.installed);
        assert!(st.ffmpeg.usable);
        assert_eq!(st.ffmpeg.version.as_deref(), Some("N-130505-g065ec55e1d"));
        assert_eq!(st.ffmpeg.source, "managed");
        assert!(st.pov.available);
        assert!(st.pov.path.as_deref().is_some_and(|p| p.ends_with("AfxHookSource2.dll")));

        let custom_hlae = root.join("custom-hlae");
        fake_hlae(&custom_hlae, Some("v2.190.0"));
        let custom_ffmpeg = root.join("custom-ffmpeg.exe");
        fs::write(&custom_ffmpeg, b"ff").unwrap();
        let custom_ffmpeg_s = custom_ffmpeg.to_string_lossy().into_owned();
        let st = status(
            Some(&root.to_string_lossy()),
            Some(&custom_hlae.to_string_lossy()),
            Some(&custom_ffmpeg_s),
        );
        assert_eq!(st.hlae.dir, custom_hlae.to_string_lossy().into_owned());
        assert_eq!(st.hlae.source, "custom");
        assert_eq!(st.hlae.version.as_deref(), Some("v2.190.0"));
        assert_eq!(st.ffmpeg.path.as_deref(), Some(custom_ffmpeg_s.as_str()));
        assert!(st.ffmpeg.installed);
        assert_eq!(st.ffmpeg.source, "custom");

        // missing override reports not installed, unknown source
        let missing = root.join("missing");
        let st = status(
            Some(&root.to_string_lossy()),
            Some(&missing.to_string_lossy()),
            Some(&missing.join("ffmpeg.exe").to_string_lossy()),
        );
        assert!(!st.hlae.installed);
        assert!(!st.hlae.usable);
        assert_eq!(st.hlae.source, "unknown");
        assert!(!st.ffmpeg.installed);
        assert_eq!(st.ffmpeg.source, "unknown");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ffmpeg_check_reports_pinned_manifest_update_availability() {
        let root = temp_root("check-ffmpeg");
        let pins = pins();
        let ffmpeg_dir = root.join("ffmpeg");
        fake_ffmpeg(&ffmpeg_dir, Some(&pins.ffmpeg.version));
        let paths = resolve_paths(Some(&root.to_string_lossy()), None, None);
        let c = check_ffmpeg(&paths);
        assert_eq!(c.current.as_deref(), Some(pins.ffmpeg.version.as_str()));
        assert_eq!(c.latest.as_deref(), Some(pins.ffmpeg.version.as_str()));
        assert!(!c.update_available);
        assert_eq!(c.verified_by.as_deref(), Some("pinned_manifest"));
        let platform = ffmpeg_platform();
        let asset = pins.ffmpeg.assets.get(platform).unwrap();
        assert_eq!(c.url.as_deref(), Some(asset.url.as_str()));
        assert_eq!(c.sha256.as_deref(), Some(asset.sha256.as_str()));

        // stale version -> update available
        fs::write(ffmpeg_dir.join(ffmpeg::VERSION_FILE), "old").unwrap();
        let c = check_ffmpeg(&paths);
        assert_eq!(c.current.as_deref(), Some("old"));
        assert!(c.update_available);
        // not installed -> update available with current null
        let empty = temp_root("check-ffmpeg-empty");
        let paths = resolve_paths(Some(&empty.to_string_lossy()), None, None);
        let c = check_ffmpeg(&paths);
        assert!(c.current.is_none());
        assert!(c.update_available);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&empty);
    }

    fn release(tag: &str, sha: Option<&str>) -> asset_net::ReleaseInfo {
        asset_net::ReleaseInfo {
            tag: tag.to_string(),
            url: format!(
                "https://github.com/advancedfx/advancedfx/releases/download/{tag}/hlae_{}.zip",
                tag.trim_start_matches('v').replace('.', "_")
            ),
            asset_name: format!("hlae_{}.zip", tag.trim_start_matches('v').replace('.', "_")),
            size: Some(123),
            sha256: sha.map(str::to_string),
        }
    }

    #[test]
    fn hlae_check_prefers_digest_then_manifest_and_never_unverified() {
        let pins = pins();
        let digest = "a".repeat(64);
        let c = evaluate_hlae_release(
            Some("v2.190.0".into()),
            &release("v2.999.0", Some(&digest)),
            &pins,
        );
        assert!(c.update_available);
        assert_eq!(c.sha256.as_deref(), Some(digest.as_str()));
        assert_eq!(c.verified_by.as_deref(), Some("github_digest"));
        assert!(c.error.is_none());

        // same version -> no update
        let c = evaluate_hlae_release(
            Some("2.193.2".into()),
            &release("v2.193.2", None),
            &pins,
        );
        assert!(!c.update_available);
        assert_eq!(c.verified_by.as_deref(), Some("pinned_manifest"));

        // missing digest but pinned known release -> manifest SHA, update available
        let c = evaluate_hlae_release(None, &release("v2.193.2", None), &pins);
        assert!(c.update_available);
        assert_eq!(
            c.sha256.as_deref(),
            pins.hlae.releases.get("v2.193.2").map(|p| p.sha256.as_str())
        );
        assert_eq!(c.verified_by.as_deref(), Some("pinned_manifest"));

        // missing digest and unknown release -> never claim update
        let c = evaluate_hlae_release(None, &release("v9.9.9", None), &pins);
        assert!(!c.update_available);
        assert!(c.sha256.is_none());
        assert!(c.error.as_deref().is_some_and(|e| e.contains("no verifiable SHA-256")));
    }

    #[test]
    fn verify_archive_checks_size_and_checksum_and_emits_progress() {
        let root = temp_root("verify");
        let file = root.join("archive.zip");
        fs::write(&file, b"payload").unwrap();
        let sha = sha256_file(&file).unwrap();
        let events = std::sync::Mutex::new(Vec::new());
        let on = |p: AssetProgress| events.lock().unwrap().push(format!("{}:{}:{:.2}", p.asset, p.step, p.progress));
        verify_archive_file(&file, &sha, Some(7), "hlae", &on).unwrap();
        let logged = events.lock().unwrap().clone();
        assert!(logged.iter().any(|e| e == "hlae:verify:1.00"), "{logged:?}");

        let err = verify_archive_file(&file, &"0".repeat(64), Some(7), "hlae", &on).unwrap_err();
        assert!(err.contains("checksum mismatch"), "{err}");
        let err = verify_archive_file(&file, &sha, Some(999), "hlae", &on).unwrap_err();
        assert!(err.contains("size 7 doesn't match expected 999"), "{err}");
        assert!(sha256_file(&root.join("missing")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn progress_is_clamped_and_finite() {
        let p = AssetProgress::new("ffmpeg", "download", 5.0, 10.0);
        assert_eq!(p.progress, 0.5);
        assert_eq!(AssetProgress::new("ffmpeg", "download", 50.0, 10.0).progress, 1.0);
        assert_eq!(AssetProgress::new("ffmpeg", "download", -5.0, 10.0).progress, 0.0);
        assert_eq!(AssetProgress::new("ffmpeg", "error", 0.0, 0.0).progress, 0.0);
        assert_eq!(AssetProgress::new("ffmpeg", "complete", 1.0, 1.0).progress, 1.0);
        assert_eq!(AssetProgress::new("ffmpeg", "download", f64::NAN, f64::NAN).progress, 0.0);
    }

    #[test]
    fn swap_dir_is_atomic_preserves_ffmpeg_and_restores_on_failure() {
        let root = temp_root("swap");
        let target = root.join("hlae");
        fs::create_dir_all(target.join("ffmpeg").join("bin")).unwrap();
        fs::write(target.join("old.txt"), b"old").unwrap();
        fs::write(target.join("ffmpeg").join("bin").join("ffmpeg.exe"), b"ff").unwrap();
        fs::write(target.join("ffmpeg").join("ffmpeg.ini"), b"ini").unwrap();
        let fresh = root.join("fresh");
        fs::create_dir_all(&fresh).unwrap();
        fs::write(fresh.join("new.txt"), b"new").unwrap();
        swap_dir_preserve(&fresh, &target, &["ffmpeg/bin", "ffmpeg/ffmpeg.ini"]).unwrap();
        assert!(target.join("new.txt").is_file());
        assert!(!target.join("old.txt").exists());
        assert_eq!(
            fs::read_to_string(target.join("ffmpeg").join("bin").join("ffmpeg.exe")).unwrap(),
            "ff"
        );
        assert_eq!(
            fs::read_to_string(target.join("ffmpeg").join("ffmpeg.ini")).unwrap(),
            "ini"
        );
        assert!(!root.join("hlae.old").exists());

        // failure after the old copy was moved aside restores the old copy untouched
        let target2 = root.join("asset");
        fs::create_dir_all(&target2).unwrap();
        fs::write(target2.join("keep.txt"), b"keep").unwrap();
        let err = swap_dir_preserve(&root.join("missing-fresh"), &target2, &[]).unwrap_err();
        assert!(err.contains("cannot install new copy"), "{err}");
        assert_eq!(fs::read_to_string(target2.join("keep.txt")).unwrap(), "keep");
        assert!(!root.join("asset.old").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locate_ffmpeg_root_rejects_incomplete_archive() {
        let root = temp_root("ffmpeg-root");
        let unpack = root.join("unpack");
        let good = unpack.join("ffmpeg-root");
        fs::create_dir_all(good.join("bin")).unwrap();
        let asset = FfmpegPin {
            archive: "a.zip".into(),
            url: "https://example.invalid/a.zip".into(),
            size: 1,
            sha256: "0".repeat(64),
            root: Some("ffmpeg-root".into()),
            executable: "bin/ffmpeg.exe".into(),
            files: vec!["bin/ffmpeg.exe".into(), "LICENSE.txt".into()],
        };
        fs::write(good.join("bin").join("ffmpeg.exe"), b"ff").unwrap();
        let err = locate_ffmpeg_root(&unpack, &asset).unwrap_err();
        assert!(err.contains("missing required files"), "{err}");
        fs::write(good.join("LICENSE.txt"), b"license").unwrap();
        assert_eq!(locate_ffmpeg_root(&unpack, &asset).unwrap(), good);
        let _ = fs::remove_dir_all(&root);
    }
}
