//! Protocol v1 helpers: newline-delimited JSON requests/responses/events.
//! Stdout is protocol-only; logs/diagnostics belong on stderr.
use serde::Deserialize;
use serde_json::{Value, json};

pub const PROTOCOL_VERSION: u32 = 1;
pub const ENGINE_NAME: &str = "fraglight-sidecar";
pub const ENGINE_VERSION: &str = "0.28.0";
// Protocol stays v1; `effects.v2` gates the Slice 5 preset effects (`potato`, `motionBlur`,
// `viewmodelFov`) mapped to per-clip `Clip.fx` overrides. Slice 6 appends `camera.v2` (per-insert
// `speed` + bounded multi-phase `camera.phases`) and `hud.none` (`hud:"none"` clean plate).
pub const FEATURES: [&str; 7] = [
    "record",
    "autoStart",
    "pov-target",
    "assets",
    "effects.v2",
    "camera.v2",
    "hud.none",
];

#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

pub fn hello_result() -> Value {
    json!({
        "protocol": PROTOCOL_VERSION,
        "engine": ENGINE_NAME,
        "version": ENGINE_VERSION,
        "features": FEATURES,
    })
}

pub fn ok(id: &Value, result: Value) -> Value {
    json!({ "id": id, "ok": true, "result": result })
}

pub fn err(id: &Value, code: &str, message: &str) -> Value {
    json!({
        "id": id,
        "ok": false,
        "error": { "code": code, "message": message },
    })
}

pub fn event(name: &str, params: Value) -> Value {
    json!({ "event": name, "params": params })
}

// Core render progress is 0..100; the sidecar protocol reports 0..1.
pub fn normalize_progress(progress: f32) -> f64 {
    if !progress.is_finite() {
        return 0.0;
    }
    (progress as f64 / 100.0).clamp(0.0, 1.0)
}

pub fn progress_event(run_id: &str, step: &str, progress: f32, clip_index: usize) -> Value {
    event(
        "record.progress",
        json!({
            "runId": run_id,
            "step": step,
            "progress": normalize_progress(progress),
            "clipIndex": clip_index,
        }),
    )
}

pub fn log_event(run_id: &str, message: &str) -> Value {
    event("record.log", json!({ "runId": run_id, "message": message }))
}

pub fn warning_event(run_id: &str, message: &str) -> Value {
    event(
        "record.warning",
        json!({ "runId": run_id, "message": message }),
    )
}

pub fn cancelled_event(run_id: &str, message: &str) -> Value {
    event(
        "record.cancelled",
        json!({ "runId": run_id, "message": message }),
    )
}

pub fn error_event(run_id: &str, message: &str, cancelled: bool) -> Value {
    event(
        "record.error",
        json!({
            "runId": run_id,
            "message": message,
            "cancelled": cancelled,
        }),
    )
}

pub fn done_event(run_id: &str, clips: Vec<Value>, warnings: Vec<String>) -> Value {
    event(
        "record.done",
        json!({
            "runId": run_id,
            "clips": clips,
            "warnings": warnings,
        }),
    )
}

fn unit_progress(progress: f64) -> f64 {
    if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn asset_progress_event(
    asset: &str,
    step: &str,
    done: f64,
    total: f64,
    progress: f64,
) -> Value {
    event(
        "assets.progress",
        json!({
            "asset": asset,
            "step": step,
            "done": if done.is_finite() { done } else { 0.0 },
            "total": if total.is_finite() { total } else { 0.0 },
            "progress": unit_progress(progress),
        }),
    )
}

pub fn asset_log_event(asset: &str, message: &str) -> Value {
    event("assets.log", json!({ "asset": asset, "message": message }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_has_expected_shape() {
        let v = hello_result();
        assert_eq!(v["protocol"], 1);
        assert_eq!(v["engine"], "fraglight-sidecar");
        assert_eq!(v["version"], "0.28.0");
        assert_eq!(
            v["features"],
            json!([
                "record",
                "autoStart",
                "pov-target",
                "assets",
                "effects.v2",
                "camera.v2",
                "hud.none"
            ])
        );
    }

    #[test]
    fn responses_echo_id_and_shape() {
        let id = json!(7);
        let okv = ok(&id, json!({"runId": "r1"}));
        assert_eq!(okv, json!({"id": 7, "ok": true, "result": {"runId": "r1"}}));
        let errv = err(&id, "bad", "nope");
        assert_eq!(
            errv,
            json!({"id": 7, "ok": false, "error": {"code": "bad", "message": "nope"}})
        );
    }

    #[test]
    fn progress_is_normalized_to_unit_range() {
        assert_eq!(normalize_progress(0.0), 0.0);
        assert_eq!(normalize_progress(42.0), 0.42);
        assert_eq!(normalize_progress(100.0), 1.0);
        assert_eq!(normalize_progress(150.0), 1.0);
        assert_eq!(normalize_progress(-5.0), 0.0);
        assert_eq!(normalize_progress(f32::NAN), 0.0);
        let v = progress_event("r1", "Recording 1/3: Round 7 (clip-a)", 42.0, 0);
        assert_eq!(v["event"], "record.progress");
        assert_eq!(v["params"]["runId"], "r1");
        assert_eq!(v["params"]["step"], "Recording 1/3: Round 7 (clip-a)");
        assert_eq!(v["params"]["progress"], 0.42);
        assert_eq!(v["params"]["clipIndex"], 0);
        let v = progress_event("r1", "Recording 3/3: Round 8 (clip-c)", 100.0, 2);
        assert_eq!(v["params"]["progress"], 1.0);
        assert_eq!(v["params"]["clipIndex"], 2);
    }

    #[test]
    fn events_are_shape_stable() {
        let c = cancelled_event("r1", "render stopped");
        assert_eq!(c["event"], "record.cancelled");
        assert_eq!(c["params"]["runId"], "r1");
        assert_eq!(c["params"]["message"], "render stopped");
        let e = error_event("r1", "boom", false);
        assert_eq!(e["event"], "record.error");
        assert_eq!(e["params"]["cancelled"], false);
        let d = done_event(
            "r1",
            vec![json!({"jobId": "j", "clipId": "c", "index": 0, "file": "/x/part_00.mp4"})],
            vec![],
        );
        assert_eq!(d["event"], "record.done");
        assert_eq!(d["params"]["clips"][0]["file"], "/x/part_00.mp4");
        assert_eq!(d["params"]["warnings"], json!([]));
    }

    #[test]
    fn asset_events_have_expected_shape() {
        let p = asset_progress_event("hlae", "download", 512.0, 1024.0, 2.5);
        assert_eq!(p["event"], "assets.progress");
        assert_eq!(p["params"]["asset"], "hlae");
        assert_eq!(p["params"]["step"], "download");
        assert_eq!(p["params"]["done"], 512.0);
        assert_eq!(p["params"]["total"], 1024.0);
        assert_eq!(p["params"]["progress"], 1.0);
        let p = asset_progress_event("ffmpeg", "verify", 0.0, 0.0, f64::NAN);
        assert_eq!(p["params"]["progress"], 0.0);
        let l = asset_log_event("pov", "bundled hook present");
        assert_eq!(l["event"], "assets.log");
        assert_eq!(l["params"]["asset"], "pov");
        assert_eq!(l["params"]["message"], "bundled hook present");
    }
}
