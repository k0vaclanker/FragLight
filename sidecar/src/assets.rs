//! Explicit asset protocol methods (`assets.status`, `assets.check`, `assets.update`).
//!
//! This is the only sidecar module allowed to call core asset functions / the network, and only
//! from these explicit user-triggered methods. `record.start`/`record.cancel`/`shutdown` never
//! call it. Local status never uses the network. `assets.check` compares the installed copy
//! against the vetted target supplied by the app (`target`/`targets`) with no network and no
//! upstream latest lookup; `assets.update` downloads only the supplied exact target URL after
//! `clipforge_core::rec::assets` validates the official upstream allowlist and verifies
//! size/SHA-256.
use clipforge_core::rec::assets as core_assets;
use serde_json::Value;

use crate::protocol;

fn string_param(params: &Value, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn asset_param(params: &Value) -> Result<String, String> {
    match params.get("asset") {
        None | Some(Value::Null) => Ok("all".into()),
        Some(Value::String(s)) => match s.trim() {
            "all" | "hlae" | "ffmpeg" => Ok(s.trim().to_string()),
            other => Err(format!("unsupported asset: {other}")),
        },
        Some(_) => Err("asset must be a string".into()),
    }
}

fn bool_param(params: &Value, key: &str) -> Result<bool, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

// Explicit target contract: `target` carries one asset's vetted target (for `asset: "hlae"` or
// `"ffmpeg"`), while `targets` carries `{ hlae?, ffmpeg? }` for combined `"all"` requests (and may
// also address a single asset by key). No target => invalid_request; the sidecar never falls back
// to a built-in/floating upstream pin.
fn targets_param(params: &Value, asset: &str) -> Result<core_assets::AssetTargets, String> {
    let mut targets = core_assets::AssetTargets::default();
    let single = params.get("target").filter(|v| !v.is_null());
    let combined = params.get("targets").filter(|v| !v.is_null());

    if let Some(value) = single {
        if asset == "all" {
            return Err("target is only valid for a single asset; use targets for \"all\"".into());
        }
        let parsed: core_assets::AssetTarget =
            serde_json::from_value(value.clone()).map_err(|e| format!("invalid target: {e}"))?;
        match asset {
            "hlae" => targets.hlae = Some(parsed),
            "ffmpeg" => targets.ffmpeg = Some(parsed),
            other => return Err(format!("unsupported asset: {other}")),
        }
    }

    if let Some(value) = combined {
        let object = value.as_object().ok_or_else(|| {
            "targets must be an object with hlae and/or ffmpeg entries".to_string()
        })?;
        for key in object.keys() {
            if key != "hlae" && key != "ffmpeg" {
                return Err(format!("unsupported targets key: {key}"));
            }
        }
        let parsed: core_assets::AssetTargets =
            serde_json::from_value(value.clone()).map_err(|e| format!("invalid targets: {e}"))?;
        if asset == "hlae" {
            if targets.hlae.is_some() && parsed.hlae.is_some() {
                return Err("specify either target or targets.hlae, not both".into());
            }
            if let Some(target) = parsed.hlae {
                targets.hlae = Some(target);
            }
        } else if asset == "ffmpeg" {
            if targets.ffmpeg.is_some() && parsed.ffmpeg.is_some() {
                return Err("specify either target or targets.ffmpeg, not both".into());
            }
            if let Some(target) = parsed.ffmpeg {
                targets.ffmpeg = Some(target);
            }
        } else {
            targets = parsed;
        }
    }

    match asset {
        "hlae" if targets.hlae.is_none() => {
            Err("assets request for hlae requires a vetted target (target or targets.hlae)".into())
        }
        "ffmpeg" if targets.ffmpeg.is_none() => Err(
            "assets request for ffmpeg requires a vetted target (target or targets.ffmpeg)".into(),
        ),
        "all" if targets.hlae.is_none() || targets.ffmpeg.is_none() => {
            Err("assets request for \"all\" requires targets.hlae and targets.ffmpeg".into())
        }
        _ => Ok(targets),
    }
}

struct AssetParams {
    asset: String,
    assets_dir: Option<String>,
    hlae_dir: Option<String>,
    ffmpeg_path: Option<String>,
    force: bool,
    targets: core_assets::AssetTargets,
}

fn parse_asset_params(
    params: &Value,
    with_force: bool,
    with_targets: bool,
) -> Result<AssetParams, String> {
    let asset = asset_param(params)?;
    Ok(AssetParams {
        targets: if with_targets {
            targets_param(params, &asset)?
        } else {
            core_assets::AssetTargets::default()
        },
        asset,
        assets_dir: string_param(params, "assetsDir")?,
        hlae_dir: string_param(params, "hlaeDir")?,
        ffmpeg_path: string_param(params, "ffmpegPath")?,
        force: if with_force {
            bool_param(params, "force")?
        } else {
            false
        },
    })
}

pub fn status(req: &protocol::Request) -> crate::Outcome {
    let parsed = match parse_asset_params(&req.params, false, false) {
        Ok(p) => p,
        Err(e) => {
            return crate::Outcome::response(protocol::err(&req.id, "invalid_request", &e));
        }
    };
    crate::prep::configure_pov_dir();
    let st = core_assets::status(
        parsed.assets_dir.as_deref(),
        parsed.hlae_dir.as_deref(),
        parsed.ffmpeg_path.as_deref(),
    );
    match serde_json::to_value(&st) {
        Ok(value) => crate::Outcome::response(protocol::ok(&req.id, value)),
        Err(e) => crate::Outcome::response(protocol::err(
            &req.id,
            "assets_failed",
            &format!("cannot serialize assets status: {e}"),
        )),
    }
}

pub fn check(req: &protocol::Request) -> crate::Outcome {
    let parsed = match parse_asset_params(&req.params, false, true) {
        Ok(p) => p,
        Err(e) => {
            return crate::Outcome::response(protocol::err(&req.id, "invalid_request", &e));
        }
    };
    crate::prep::configure_pov_dir();
    let result = match core_assets::check(
        &parsed.asset,
        parsed.assets_dir.as_deref(),
        parsed.hlae_dir.as_deref(),
        parsed.ffmpeg_path.as_deref(),
        &parsed.targets,
    ) {
        Ok(r) => r,
        Err(e) => {
            return crate::Outcome::response(protocol::err(&req.id, "invalid_request", &e));
        }
    };
    match serde_json::to_value(&result) {
        Ok(value) => crate::Outcome::response(protocol::ok(&req.id, value)),
        Err(e) => crate::Outcome::response(protocol::err(
            &req.id,
            "assets_failed",
            &format!("cannot serialize assets check: {e}"),
        )),
    }
}

struct UpdateBusyGuard {
    state: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for UpdateBusyGuard {
    fn drop(&mut self) {
        self.state.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

// Explicit update runs on a worker thread so stdin (record.cancel/shutdown/status) stays
// responsive while a retrieval/extract is in progress. The active run / concurrent update guard is
// enforced before spawning; `shutdown`/stdin close ends the process, aborting the in-flight update
// (temporary update folders are removed at the start of the next update).
pub fn update(state: &crate::AppState, req: &protocol::Request) -> crate::Outcome {
    let parsed = match parse_asset_params(&req.params, true, true) {
        Ok(p) => p,
        Err(e) => {
            return crate::Outcome::response(protocol::err(&req.id, "invalid_request", &e));
        }
    };
    if !state.try_claim_asset_update() {
        return crate::Outcome::response(protocol::err(
            &req.id,
            "busy",
            "an asset update is already in progress",
        ));
    }
    crate::prep::configure_pov_dir();
    let emitter = state.emitter.clone();
    let busy = state.asset_update_busy.clone();
    let request_id = req.id.clone();
    let asset = parsed.asset.clone();
    let assets_dir = parsed.assets_dir.clone();
    let hlae_dir = parsed.hlae_dir.clone();
    let ffmpeg_path = parsed.ffmpeg_path.clone();
    let targets = parsed.targets.clone();
    let force = parsed.force;
    let worker = move || {
        let guard = UpdateBusyGuard { state: busy };
        emitter.line(&protocol::asset_log_event(
            &asset,
            &format!(
                "updating asset(s): {} (assetsDir={})",
                asset,
                assets_dir.as_deref().unwrap_or("<default>")
            ),
        ));
        let progress_emitter = emitter.clone();
        let on_progress = move |p: core_assets::AssetProgress| {
            progress_emitter.line(&protocol::asset_progress_event(
                p.asset, p.step, p.done, p.total, p.progress,
            ));
        };
        let response = match core_assets::update(
            &asset,
            assets_dir.as_deref(),
            hlae_dir.as_deref(),
            ffmpeg_path.as_deref(),
            &targets,
            force,
            &on_progress,
        ) {
            Ok(r) => {
                if !r.failed.is_empty() {
                    for f in &r.failed {
                        emitter.line(&protocol::asset_log_event(
                            &f.asset,
                            &format!("update failed: {}", f.error),
                        ));
                    }
                }
                match serde_json::to_value(&r) {
                    Ok(value) => protocol::ok(&request_id, value),
                    Err(e) => protocol::err(
                        &request_id,
                        "assets_failed",
                        &format!("cannot serialize assets update result: {e}"),
                    ),
                }
            }
            Err(e) => {
                emitter.line(&protocol::asset_log_event(
                    &asset,
                    &format!("update failed: {e}"),
                ));
                protocol::err(&request_id, "asset_update_failed", &e)
            }
        };
        // release the busy flag before the terminal response is visible to the client
        drop(guard);
        emitter.line(&response);
    };
    match std::thread::Builder::new()
        .name("fraglight-asset-update".into())
        .spawn(worker)
    {
        Ok(_) => crate::Outcome::deferred(),
        Err(e) => {
            state.release_asset_update();
            crate::Outcome::response(protocol::err(
                &req.id,
                "assets_failed",
                &format!("cannot start asset update worker: {e}"),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fraglight_engine_assets_{name}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dispatch(method: &str, params: Value) -> Value {
        let state = crate::AppState::new();
        let out = crate::dispatch(
            &state,
            protocol::Request {
                id: json!(1),
                method: method.into(),
                params,
            },
        );
        assert!(out.open_gate.is_none());
        out.response.unwrap()
    }

    fn ffmpeg_target() -> Value {
        let platform = if cfg!(windows) { "win32" } else { "linux" };
        let exe = if cfg!(windows) {
            "bin/ffmpeg.exe"
        } else {
            "bin/ffmpeg"
        };
        json!({
            "version": "N-130505-g065ec55e1d",
            "url": format!("https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-21-12-44/ffmpeg-N-130505-g065ec55e1d-{platform}-gpl-shared.zip"),
            "size": 92959975,
            "sha256": "81085b0f9ab1bebfa9cb4431d81a3843213ceac813d132cb05ac94510ae26117",
            "platform": platform,
            "archive": "ffmpeg.zip",
            "root": "ffmpeg-root",
            "executable": exe,
            "files": [exe, "LICENSE.txt"]
        })
    }

    fn hlae_target() -> Value {
        json!({
            "version": "v2.193.2",
            "url": "https://github.com/advancedfx/advancedfx/releases/download/v2.193.2/hlae_2_193_2.zip",
            "size": 9137061,
            "sha256": "44eec643c4abbe2965b17a0b5e0a9afce5cb77f437b1907a5dd359c021e0dd86",
            "platform": "win32",
            "files": ["HLAE.exe", "x64/AfxHookSource2.dll"]
        })
    }

    #[test]
    fn assets_status_is_local_and_shape_stable() {
        let root = temp_root("status");
        let hlae_dir = root.join("hlae");
        fs::create_dir_all(hlae_dir.join("x64")).unwrap();
        fs::write(hlae_dir.join("HLAE.exe"), b"hlae").unwrap();
        fs::write(hlae_dir.join("x64").join("AfxHookSource2.dll"), b"hook").unwrap();
        fs::write(hlae_dir.join("clipforge_version.txt"), "v2.193.2").unwrap();
        let ffmpeg_dir = root.join("ffmpeg");
        fs::create_dir_all(ffmpeg_dir.join("bin")).unwrap();
        let ffmpeg_exe = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        fs::write(ffmpeg_dir.join("bin").join(ffmpeg_exe), b"ffmpeg").unwrap();
        fs::write(
            ffmpeg_dir.join("clipforge_version.txt"),
            "N-130505-g065ec55e1d",
        )
        .unwrap();

        let resp = dispatch(
            "assets.status",
            json!({ "assetsDir": root.to_string_lossy() }),
        );
        assert_eq!(resp["ok"], true);
        let r = &resp["result"];
        let root_s = root.to_string_lossy().into_owned();
        let hlae_s = hlae_dir.to_string_lossy().into_owned();
        assert_eq!(r["assetsDir"].as_str(), Some(root_s.as_str()));
        assert_eq!(r["hlae"]["dir"].as_str(), Some(hlae_s.as_str()));
        assert_eq!(r["hlae"]["installed"], true);
        assert_eq!(r["hlae"]["usable"], true);
        assert_eq!(r["hlae"]["version"], "v2.193.2");
        assert_eq!(r["hlae"]["source"], "managed");
        assert!(
            r["hlae"]["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("HLAE.exe"))
        );
        assert_eq!(r["ffmpeg"]["installed"], true);
        assert_eq!(r["ffmpeg"]["usable"], true);
        assert_eq!(r["ffmpeg"]["version"], "N-130505-g065ec55e1d");
        assert_eq!(r["ffmpeg"]["source"], "managed");
        assert!(
            r["ffmpeg"]["path"]
                .as_str()
                .is_some_and(|p| p.ends_with(ffmpeg_exe))
        );
        assert!(r["pov"]["available"].is_boolean());
        assert!(r["pov"].get("path").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn assets_check_compares_against_supplied_target_without_network() {
        let root = temp_root("check");
        let resp = dispatch(
            "assets.check",
            json!({ "asset": "ffmpeg", "assetsDir": root.to_string_lossy(), "target": ffmpeg_target() }),
        );
        assert_eq!(resp["ok"], true);
        let r = &resp["result"];
        assert!(r.get("hlae").is_none());
        let ff = &r["ffmpeg"];
        assert!(ff["current"].is_null());
        assert_eq!(ff["latest"], "N-130505-g065ec55e1d");
        assert_eq!(ff["updateAvailable"], true);
        assert!(
            ff["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://github.com/FFmpeg-Builds/FFmpeg-Builds/"))
        );
        assert!(ff["sha256"].as_str().is_some_and(|s| s.len() == 64));
        assert_eq!(ff["size"], 92959975);
        assert_eq!(ff["verifiedBy"], "vetted_target");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn asset_requests_require_vetted_targets_and_official_sources() {
        // Missing target / malformed target / unsupported asset all fail without network.
        let resp = dispatch("assets.check", json!({ "asset": "ffmpeg" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");
        assert!(
            resp["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("requires a vetted target")),
            "{resp}"
        );

        let resp = dispatch(
            "assets.check",
            json!({ "asset": "all", "target": ffmpeg_target() }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch(
            "assets.check",
            json!({ "asset": "all", "targets": { "hlae": hlae_target() } }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let mut bad = ffmpeg_target();
        bad["url"] = json!("https://github.com/evil/repo/releases/download/v1/ffmpeg.zip");
        let resp = dispatch("assets.check", json!({ "asset": "ffmpeg", "target": bad }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");
        assert!(
            resp["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("official upstream")),
            "{resp}"
        );
        let mut placeholder = ffmpeg_target();
        placeholder["url"] = json!("https://example.com/ffmpeg.zip");
        let resp = dispatch(
            "assets.check",
            json!({ "asset": "ffmpeg", "target": placeholder }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.check", json!({ "asset": "pov" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch(
            "assets.update",
            json!({ "asset": "ffmpeg", "target": ffmpeg_target(), "force": "yes" }),
        );
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.status", json!({ "assetsDir": 42 }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.update", json!({ "asset": "bogus" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        // targets-key single-asset form is accepted by parsing (no real download: skip update).
        let root = temp_root("targets-check");
        let resp = dispatch(
            "assets.check",
            json!({
                "asset": "ffmpeg",
                "assetsDir": root.to_string_lossy(),
                "targets": { "ffmpeg": ffmpeg_target() }
            }),
        );
        assert_eq!(resp["ok"], true);
        let _ = fs::remove_dir_all(&root);
    }
}
