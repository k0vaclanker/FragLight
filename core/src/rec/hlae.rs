// HLAE is the recording engine (hooks into CS2: camera, video capture, sky, masks). Nobody has to
// install it by hand: we keep our own copy of the latest GitHub release (advancedfx/advancedfx) in
// %LOCALAPPDATA%\clipforge\hlae, which runs without installing and without admin rights.
// The HLAE hook is tied to the CS2 build: after a game update the old HLAE can crash on launch.
// Automatic release checks/retrieval are disabled in the fork; explicit updates go through the
// sidecar assets.check/assets.update protocol using core::rec::asset_net + core::rec::assets.
// The record path only resolves an existing local install (never touches the network).
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rec::assets::normalize_version;
use crate::rec::render::no_window;

pub const VERSION_FILE: &str = "clipforge_version.txt";

pub fn own_dir() -> PathBuf {
    crate::rec::assets::default_assets_root().join("hlae")
}

pub fn find_hlae(dir: &Path) -> Option<PathBuf> {
    for e in fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_hlae(&p) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("HLAE.exe")) {
            return Some(p);
        }
    }
    None
}

pub fn hook_present(dir: &Path) -> bool {
    dir.join("x64").join("AfxHookSource2.dll").is_file()
        || dir.join("AfxHookSource2.dll").is_file()
}

fn parse_changelog_version(xml: &str) -> Option<String> {
    let start = xml.find("<version>")? + "<version>".len();
    let end = xml[start..].find("</version>")? + start;
    let v = xml[start..end].trim();
    (!v.is_empty()).then(|| v.to_string())
}

// Installed version: clipforge_version.txt first, then the version in HLAE's changelog.xml.
pub fn version(dir: &Path) -> Option<String> {
    if let Ok(s) = fs::read_to_string(dir.join(VERSION_FILE)) {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let xml = fs::read_to_string(dir.join("changelog.xml")).ok()?;
    parse_changelog_version(&xml)
}

// Unpacks a verified HLAE zip into `unpack` and returns the folder containing HLAE.exe.
pub fn unpack_hlae_archive(zip: &Path, unpack: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(unpack).map_err(|e| e.to_string())?;
    // tar on Windows 10+ unpacks zip too
    let mut cmd = Command::new("tar");
    cmd.arg("-xf").arg(zip).arg("-C").arg(unpack);
    no_window(&mut cmd);
    if !crate::rec::quiet_status(&mut cmd).map(|s| s.success()).unwrap_or(false) {
        return Err(t!("could not unpack HLAE").into());
    }
    let exe = find_hlae(unpack).ok_or(t!("no HLAE.exe in the archive"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| t!("invalid HLAE archive").into())
}

// Checks the extracted copy before it is swapped in: HLAE.exe, its source2 hook and (when a
// changelog is present) the expected tag.
pub fn validate_hlae_install(dir: &Path, tag: &str) -> Result<(), String> {
    let exe = find_hlae(dir).ok_or_else(|| "HLAE.exe not found in the extracted archive".to_string())?;
    let base = exe.parent().unwrap_or(dir);
    if !hook_present(base) && !hook_present(dir) {
        return Err("AfxHookSource2.dll not found in the extracted HLAE archive".into());
    }
    if let Ok(xml) = fs::read_to_string(base.join("changelog.xml"))
        && let Some(v) = parse_changelog_version(&xml)
        && normalize_version(&v) != normalize_version(tag)
    {
        return Err(format!(
            "HLAE archive contains version {v}, expected {tag}"
        ));
    }
    Ok(())
}

// Writes the version metadata into the fresh copy, then atomically swaps it into `target_dir`.
// An old copy is moved aside first: if it is locked (CS2 running) the rename fails and the old
// copy stays untouched; if moving the new copy in fails, the old copy is restored. On success the
// old copy's ffmpeg folder is carried over so updating HLAE never drops ffmpeg.
pub fn install_hlae_dir(new_dir: &Path, target_dir: &Path, tag: &str) -> Result<(), String> {
    if !new_dir.is_dir() {
        return Err(format!(
            "fresh HLAE folder not found: {}",
            new_dir.display()
        ));
    }
    fs::write(new_dir.join(VERSION_FILE), tag)
        .map_err(|e| format!("cannot write {}: {e}", new_dir.join(VERSION_FILE).display()))?;
    crate::rec::assets::swap_dir_preserve(
        new_dir,
        target_dir,
        &["ffmpeg/bin", "ffmpeg/ffmpeg.ini"],
    )
}

// Local HLAE resolution only: our own managed copy or the configured/usual install path.
// Automatic release checks/retrieval are disabled in the fork (explicit updates go through the
// sidecar's assets.update).
pub fn resolve_hlae(current: String) -> Result<String, String> {
    let own = own_dir().join("HLAE.exe");
    if own.exists() {
        return Ok(own.to_string_lossy().into_owned());
    }
    crate::rec::music::locate_hlae(current)
        .ok_or_else(|| "HLAE.exe not found (automatic retrieval is disabled; use assets.update in the sidecar or configure HLAE manually)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_preserves_ffmpeg_and_version_metadata() {
        let root = std::env::temp_dir().join(format!("cf_hlae_install_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let target = root.join("hlae");
        fs::create_dir_all(target.join("x64")).unwrap();
        fs::write(target.join("HLAE.exe"), b"old").unwrap();
        fs::write(target.join("x64").join("AfxHookSource2.dll"), b"oldhook").unwrap();
        fs::create_dir_all(target.join("ffmpeg").join("bin")).unwrap();
        fs::write(target.join("ffmpeg").join("bin").join("ffmpeg.exe"), b"ff").unwrap();
        fs::write(target.join("ffmpeg").join("ffmpeg.ini"), b"ini").unwrap();

        let fresh = root.join("fresh");
        fs::create_dir_all(fresh.join("x64")).unwrap();
        fs::write(fresh.join("HLAE.exe"), b"new").unwrap();
        fs::write(fresh.join("x64").join("AfxHookSource2.dll"), b"newhook").unwrap();
        fs::write(fresh.join("changelog.xml"), b"<changelog><version>2.193.2</version></changelog>").unwrap();

        validate_hlae_install(&fresh, "v2.193.2").unwrap();
        install_hlae_dir(&fresh, &target, "v2.193.2").unwrap();
        assert_eq!(fs::read_to_string(target.join("HLAE.exe")).unwrap(), "new");
        assert_eq!(fs::read_to_string(target.join(VERSION_FILE)).unwrap(), "v2.193.2");
        assert_eq!(
            fs::read_to_string(target.join("ffmpeg").join("bin").join("ffmpeg.exe")).unwrap(),
            "ff"
        );
        assert_eq!(
            fs::read_to_string(target.join("ffmpeg").join("ffmpeg.ini")).unwrap(),
            "ini"
        );
        assert!(!root.join("hlae.old").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_failure_keeps_old_copy() {
        let root = std::env::temp_dir().join(format!("cf_hlae_fail_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let target = root.join("hlae");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("HLAE.exe"), b"old").unwrap();
        let err = install_hlae_dir(&root.join("missing"), &target, "v2.193.2").unwrap_err();
        assert!(err.contains("fresh HLAE folder not found"), "{err}");
        assert_eq!(fs::read_to_string(target.join("HLAE.exe")).unwrap(), "old");
        let _ = fs::remove_dir_all(&root);
    }

}
