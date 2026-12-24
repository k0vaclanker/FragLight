// HLAE is the recording engine (hooks into CS2: camera, video capture, sky, masks). Nobody has to
// install it by hand: we keep our own copy of the latest GitHub release (advancedfx/advancedfx) in
// %LOCALAPPDATA%\clipforge\hlae, which runs without installing and without admin rights.
// The HLAE hook is tied to the CS2 build: after a game update the old HLAE crashes on launch
// ("Problem in ...addresses.cpp"), and a fixed HLAE usually ships the same day. So on app start
// and before every recording we compare the release tag and update our copy.
//
// The GUI helpers (ensure_hlae/fetch) and the explicit asset manager (core::rec::assets) share the
// same release lookup, archive unpacking and atomic install helper. The sidecar record path never
// calls ensure_hlae/fetch; only explicit assets.check/assets.update may use the network.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rec::assets::normalize_version;
use crate::rec::ffmpeg::download;
use crate::rec::render::no_window;

pub const VERSION_FILE: &str = "clipforge_version.txt";

pub fn own_dir() -> PathBuf {
    crate::rec::assets::default_assets_root().join("hlae")
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag: String,
    pub url: String,
    pub asset_name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

fn agent(redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(redirects)
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .build()
        .into()
}

fn parse_github_digest(value: Option<&serde_json::Value>) -> Option<String> {
    let raw = value?.as_str()?.trim();
    let hex = raw.strip_prefix("sha256:")?.trim().to_ascii_lowercase();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex)
}

// Tag, zip URL, size and SHA-256 of the latest official release: via the GitHub API (which also
// carries the asset digest when GitHub provides it), or if the API is rate limited, via the
// releases/latest redirect to the tag (v2.192.10 -> hlae_2_192_10.zip; no digest then).
pub fn latest_release_info() -> Result<ReleaseInfo, String> {
    if let Ok(mut r) = agent(5)
        .get("https://api.github.com/repos/advancedfx/advancedfx/releases/latest")
        .header("User-Agent", "clipforge")
        .call()
    {
        if let Ok(text) = r.body_mut().read_to_string() {
            if let Ok(j) = serde_json::from_str::<serde_json::Value>(&text) {
                let tag = j["tag_name"].as_str().unwrap_or_default().to_string();
                let asset = j["assets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|a| {
                        let name = a["name"].as_str()?;
                        let lower = name.to_lowercase();
                        if !(lower.starts_with("hlae_") && lower.ends_with(".zip")) {
                            return None;
                        }
                        let url = a["browser_download_url"].as_str()?;
                        if !url.starts_with(
                            "https://github.com/advancedfx/advancedfx/releases/download/",
                        ) {
                            return None;
                        }
                        Some((name.to_string(), url.to_string(), a))
                    });
                if let Some((asset_name, url, a)) = asset
                    && !tag.is_empty()
                {
                    return Ok(ReleaseInfo {
                        tag,
                        url,
                        asset_name,
                        size: a["size"].as_u64(),
                        sha256: parse_github_digest(a.get("digest")),
                    });
                }
            }
        }
    }
    let r = agent(0)
        .get("https://github.com/advancedfx/advancedfx/releases/latest")
        .call()
        .map_err(|e| e.to_string())?;
    let loc = r
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .ok_or(t!("no HLAE release link"))?;
    let tag = loc.rsplit('/').next().ok_or(t!("no HLAE release tag"))?;
    let asset_name = format!("hlae_{}.zip", tag.trim_start_matches('v').replace('.', "_"));
    Ok(ReleaseInfo {
        tag: tag.to_string(),
        url: format!("https://github.com/advancedfx/advancedfx/releases/download/{tag}/{asset_name}"),
        asset_name,
        size: None,
        sha256: None,
    })
}

// tag and zip URL of the latest release (GUI helper; explicit asset checks use ReleaseInfo)
fn latest_release() -> Result<(String, String), String> {
    latest_release_info().map(|r| (r.tag, r.url))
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
    if !cmd.status().map(|s| s.success()).unwrap_or(false) {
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

fn fetch(dir: &Path, tag: &str, url: &str, on: &dyn Fn(f64, f64)) -> Result<PathBuf, String> {
    let tmp = dir.with_file_name("hlae_download");
    let _ = fs::remove_dir_all(&tmp);
    let res = (|| -> Result<(), String> {
        fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let zip = tmp.join("hlae.zip");
        download(url, &zip, on)?;
        let unpack = tmp.join("unpack");
        let new = unpack_hlae_archive(&zip, &unpack)?;
        install_hlae_dir(&new, dir, tag)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    res?;
    Ok(dir.join("HLAE.exe"))
}

// HLAE path matching the current CS2. Our own copy of the latest release comes first: its tag is
// checked against GitHub and a new release gets downloaded (progress via hlae-progress, MB).
// If GitHub is unreachable or the download fails, use what we have: our copy, the path from
// settings or HLAE from the usual places (so it works offline too).
pub fn ensure_hlae(app: super::host::Sink, current: String) -> Result<String, String> {
    (move || {
        let dir = own_dir();
        let own = dir.join("HLAE.exe");
        let have = fs::read_to_string(dir.join(VERSION_FILE)).map(|t| t.trim().to_string()).ok();
        let fallback = || {
            if own.exists() { return Some(own.to_string_lossy().into_owned()); }
            crate::rec::music::locate_hlae(current.clone())
        };
        let (tag, url) = match latest_release() {
            Ok(r) => r,
            Err(e) => return fallback().ok_or(t!("couldn't get the latest HLAE version: {e}", e)),
        };
        if own.exists() && have.as_deref() == Some(tag.as_str()) {
            return Ok(own.to_string_lossy().into_owned());
        }
        let on = |done: f64, total: f64| { let _ = super::host::emit(&app, "hlae-progress", (done, total)); };
        match fetch(&dir, &tag, &url, &on) {
            Ok(p) => Ok(p.to_string_lossy().into_owned()),
            Err(e) => fallback().ok_or(e),
        }
    })()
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

    // network: cargo test --lib hlae -- --ignored
    #[test]
    #[ignore]
    fn update_keeps_ffmpeg_and_writes_tag() {
        let root = std::env::temp_dir().join("cf_hlae_test");
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("hlae");
        fs::create_dir_all(dir.join("ffmpeg").join("bin")).unwrap();
        fs::write(dir.join("ffmpeg").join("bin").join("ffmpeg.exe"), b"x").unwrap();
        fs::write(dir.join(VERSION_FILE), "v0.0.1").unwrap();
        let (tag, url) = latest_release().unwrap();
        let exe = fetch(&dir, &tag, &url, &|_, _| {}).unwrap();
        assert!(exe.exists());
        assert!(dir.join("x64").join("AfxHookSource2.dll").exists());
        assert_eq!(fs::read_to_string(dir.join(VERSION_FILE)).unwrap(), tag);
        assert!(dir.join("ffmpeg").join("bin").join("ffmpeg.exe").exists());
        assert!(!root.join("hlae_old").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
