//! Explicit network helpers for the recording asset manager (`assets.check` / `assets.update`)
//! and the inherited GUI download features. The record/render path never calls this module; the
//! headless sidecar only reaches it through the explicit `assets.*` protocol methods.
//!
//! Downloads use bounded timeouts so an explicit asset update cannot hang a protocol worker
//! indefinitely (the sidecar runs updates off its stdin loop and `shutdown` aborts the process).
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag: String,
    pub url: String,
    #[allow(dead_code)]
    pub asset_name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

fn agent(redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(redirects)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(900)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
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
pub(crate) fn latest_release_info() -> Result<ReleaseInfo, String> {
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

pub(crate) fn download(
    url: &str,
    dst: &Path,
    on: &dyn Fn(f64, f64),
) -> Result<(), String> {
    let mut resp = download_agent()
        .get(url)
        .header("User-Agent", "clipforge")
        .call()
        .map_err(|e| e.to_string())?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = resp.body_mut().with_config().limit(1 << 31).reader();
    let mut f = fs::File::create(dst).map_err(|e| e.to_string())?;
    let (mut buf, mut done, mut last) = (vec![0u8; 1 << 16], 0u64, 0u64);
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if done - last > 1 << 20 {
            last = done;
            on(done as f64 / 1048576.0, total as f64 / 1048576.0);
        }
    }
    Ok(())
}
