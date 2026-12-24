//! Explicit asset protocol methods (`assets.status`, `assets.check`, `assets.update`).
//!
//! This is the only sidecar module allowed to call core asset functions / the network, and only
//! from these explicit user-triggered methods. `record.start`/`record.cancel`/`shutdown` never
//! call it. Local status never uses the network; check/update use the official upstream sources
//! and verification implemented in `clipforge_core::rec::assets`.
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

struct AssetParams {
    asset: String,
    assets_dir: Option<String>,
    hlae_dir: Option<String>,
    ffmpeg_path: Option<String>,
    force: bool,
}

fn parse_asset_params(params: &Value, with_force: bool) -> Result<AssetParams, String> {
    Ok(AssetParams {
        asset: asset_param(params)?,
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
    let parsed = match parse_asset_params(&req.params, false) {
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
    let parsed = match parse_asset_params(&req.params, false) {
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
    let parsed = match parse_asset_params(&req.params, true) {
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
    fn assets_check_ffmpeg_reports_pinned_manifest_without_network() {
        let root = temp_root("check");
        let resp = dispatch(
            "assets.check",
            json!({ "asset": "ffmpeg", "assetsDir": root.to_string_lossy() }),
        );
        assert_eq!(resp["ok"], true);
        let r = &resp["result"];
        assert!(r.get("hlae").is_none());
        let ff = &r["ffmpeg"];
        assert!(ff["current"].is_null());
        assert!(ff["latest"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(ff["updateAvailable"], true);
        assert!(
            ff["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://github.com/FFmpeg-Builds/FFmpeg-Builds/"))
        );
        assert!(ff["sha256"].as_str().is_some_and(|s| s.len() == 64));
        assert_eq!(ff["verifiedBy"], "pinned_manifest");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn asset_methods_validate_params_without_network() {
        let resp = dispatch("assets.check", json!({ "asset": "pov" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.update", json!({ "asset": "all", "force": "yes" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.status", json!({ "assetsDir": 42 }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let resp = dispatch("assets.update", json!({ "asset": "bogus" }));
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");
    }
}
