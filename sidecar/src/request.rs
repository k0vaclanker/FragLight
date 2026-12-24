//! RecordingRequest schema and pure mapping to the engine `render::Job` JSON.
//! Everything here is filesystem-free so mapping/validation can be unit tested; prep.rs handles paths/files.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use clipforge_core::rec::render::validate_spec_target;

pub const STEAM64_BASE: u64 = 76561197960265728;
pub const DEFAULT_FOV: u32 = 90;
pub const DEFAULT_START_KEY: &str = "f10";
pub const PART_CRF: u32 = 18;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingRequest {
    pub run_id: String,
    pub work_dir: String,
    pub hlae: HlaeSpec,
    pub ffmpeg: FfmpegSpec,
    pub cs2: Cs2Spec,
    #[serde(default)]
    pub node: Option<NodeSpec>,
    #[serde(default)]
    pub options: Options,
    pub jobs: Vec<JobSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HlaeSpec {
    pub exe: String,
    pub dir: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegSpec {
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cs2Spec {
    pub dir: String,
    #[serde(default)]
    pub csgo_dir: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSpec {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub parser_dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub auto_start: bool,
    pub close_running_cs2: bool,
    pub keep_raw: bool,
    pub hud: String,
    pub xray: bool,
    pub fov: u32,
    pub setup_commands: Vec<String>,
    pub start_key: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            auto_start: true,
            close_running_cs2: false,
            keep_raw: false,
            hud: "full".into(),
            xray: false,
            fov: DEFAULT_FOV,
            setup_commands: Vec::new(),
            start_key: DEFAULT_START_KEY.into(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayerSpec {
    pub steamid: Option<String>,
    pub name: Option<String>,
    pub slot: Option<u32>,
    pub account_id: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSpec {
    pub id: String,
    pub demo_path: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub demo_id: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub map: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub tickrate: Option<u32>,
    #[serde(default)]
    pub player: PlayerSpec,
    #[serde(default)]
    pub clips: Vec<ClipSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipSpec {
    pub id: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub candidate_id: Option<String>,
    pub round: u32,
    pub start_tick: u32,
    pub end_tick: u32,
    #[serde(default)]
    pub kill_ticks: Option<Vec<u32>>,
    #[serde(default)]
    pub kills: Option<Vec<KillSpec>>,
    #[serde(default)]
    #[allow(dead_code)]
    pub preset: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillSpec {
    pub tick: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipRef {
    pub job_id: String,
    pub clip_id: String,
    pub index: usize,
}

pub struct MappedJob {
    pub job: Value,
    pub clips: Vec<ClipRef>,
    pub parts_dir: String,
}

pub fn csgo_dir(req: &RecordingRequest) -> PathBuf {
    let given = req.cs2.csgo_dir.trim();
    if given.is_empty() {
        Path::new(req.cs2.dir.trim()).join("game").join("csgo")
    } else {
        PathBuf::from(given)
    }
}

pub fn cs2_exe_path(dir: &str) -> String {
    let base = dir.trim().trim_end_matches(['/', '\\']);
    if base.is_empty() {
        "game/bin/win64/cs2.exe".into()
    } else {
        format!("{base}/game/bin/win64/cs2.exe")
    }
}

pub fn join_path_str(base: &str, child: &str) -> String {
    Path::new(base).join(child).to_string_lossy().into_owned()
}

pub fn sanitize_stamp(run_id: &str) -> String {
    let mapped: String = run_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let trimmed = mapped.trim_matches('_');
    if trimmed.is_empty() {
        "render".into()
    } else {
        trimmed.to_string()
    }
}

pub fn resolve_account_id(player: &PlayerSpec) -> u64 {
    if let Some(id) = player.account_id {
        return id;
    }
    let Some(raw) = player.steamid.as_deref() else {
        return 0;
    };
    let Ok(steamid) = raw.trim().parse::<u64>() else {
        return 0;
    };
    if steamid < STEAM64_BASE {
        return 0;
    }
    let id = steamid - STEAM64_BASE;
    if id <= u32::MAX as u64 { id } else { 0 }
}

pub fn validate_request(req: &RecordingRequest) -> Result<(), String> {
    if req.run_id.trim().is_empty() {
        return Err("runId is required".into());
    }
    if req.work_dir.trim().is_empty() {
        return Err("workDir is required".into());
    }
    if req.hlae.exe.trim().is_empty() {
        return Err("hlae.exe is required".into());
    }
    if req.hlae.dir.trim().is_empty() {
        return Err("hlae.dir is required".into());
    }
    if req.hlae.width == 0 || req.hlae.height == 0 {
        return Err("hlae.width and hlae.height must be greater than 0".into());
    }
    if req.hlae.fps == 0 {
        return Err("hlae.fps must be greater than 0".into());
    }
    if req.ffmpeg.path.trim().is_empty() {
        return Err("ffmpeg.path is required".into());
    }
    if req.cs2.dir.trim().is_empty() {
        return Err("cs2.dir is required".into());
    }
    match req.options.hud.as_str() {
        "full" | "killfeed" | "game" | "match" => {}
        other => return Err(format!("unsupported hud option: {other}")),
    }
    if req.options.fov == 0 {
        return Err("options.fov must be greater than 0".into());
    }
    if req.options.start_key.trim().is_empty() {
        return Err("options.startKey must not be empty".into());
    }
    if req.jobs.is_empty() {
        return Err("jobs must not be empty".into());
    }
    for job in &req.jobs {
        if job.id.trim().is_empty() {
            return Err("job id is required".into());
        }
        if job.demo_path.trim().is_empty() {
            return Err(format!("job {}: demoPath is required", job.id));
        }
        let slot = job.player.slot.unwrap_or(0);
        if slot > 64 {
            return Err(format!(
                "job {}: player slot must be between 0 and 64",
                job.id
            ));
        }
        let name = job.player.name.clone().unwrap_or_default();
        validate_spec_target(slot as u8, &name).map_err(|e| format!("job {}: {e}", job.id))?;
        if job.clips.is_empty() {
            return Err(format!("job {}: clips must not be empty", job.id));
        }
        for clip in &job.clips {
            if clip.id.trim().is_empty() {
                return Err(format!("job {}: clip id is required", job.id));
            }
            if clip.end_tick <= clip.start_tick {
                return Err(format!(
                    "job {} clip {}: endTick ({}) must be greater than startTick ({})",
                    job.id, clip.id, clip.end_tick, clip.start_tick
                ));
            }
        }
    }
    Ok(())
}

pub fn build_engine_job(
    req: &RecordingRequest,
    demos: &HashMap<String, String>,
    stamp: &str,
) -> Result<MappedJob, String> {
    validate_request(req)?;
    let parts_dir = join_path_str(&req.work_dir, "parts");
    let cs2_exe = cs2_exe_path(&req.cs2.dir);
    let mut clips_json = Vec::new();
    let mut clip_refs = Vec::new();
    let mut first_demo: Option<String> = None;

    for job in &req.jobs {
        let play_path = demos
            .get(&job.demo_path)
            .cloned()
            .ok_or_else(|| format!("internal: demo path was not prepared: {}", job.demo_path))?;
        if first_demo.is_none() {
            first_demo = Some(play_path.clone());
        }
        let account_id = resolve_account_id(&job.player);
        let slot = job.player.slot.unwrap_or(0) as u8;
        let name = job.player.name.clone().unwrap_or_default();
        validate_spec_target(slot, &name).map_err(|e| format!("job {}: {e}", job.id))?;
        for clip in &job.clips {
            let kill_ticks: Vec<u32> = match &clip.kill_ticks {
                Some(list) if !list.is_empty() => list.clone(),
                _ => clip
                    .kills
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|k| k.tick)
                    .collect(),
            };
            let index = clips_json.len();
            clips_json.push(json!({
                "accountId": account_id,
                "name": name.clone(),
                "round": clip.round,
                "start": clip.start_tick,
                "end": clip.end_tick,
                "slot": slot,
                "killTicks": kill_ticks,
                "hits": [],
                "hsTicks": [],
                "shotTicks": [],
                "drops": [],
                "demo": play_path.clone(),
                "night": false,
                "clean": false,
            }));
            clip_refs.push(ClipRef {
                job_id: job.id.clone(),
                clip_id: clip.id.clone(),
                index,
            });
        }
    }

    let first_demo = first_demo.ok_or_else(|| "no clips in request".to_string())?;
    let options = &req.options;
    let job_json = json!({
        "demo": first_demo,
        "hlae": req.hlae.exe.trim(),
        "cs2": cs2_exe,
        "out": req.work_dir,
        "clips": clips_json,
        "fps": req.hlae.fps,
        "blur": false,
        "blurSamples": 3,
        "blurShort": false,
        "fov": options.fov,
        "width": req.hlae.width,
        "height": req.hlae.height,
        "crf": PART_CRF,
        "vmFov": 68.0,
        "vmX": 2.5,
        "vmY": 0.0,
        "vmZ": -1.5,
        "voiceIndices": 0,
        "voiceIndicesHigh": 0,
        "replayVoice": false,
        "replayMark": false,
        "gpuEncoder": Value::Null,
        "slowmo": false,
        "damage": false,
        "xray": options.xray,
        "hideDemoUi": true,
        "potato": false,
        "hud": options.hud,
        "pixel": { "weapons": false, "hud": false, "sounds": false },
        "keys": false,
        "stamp": stamp,
        "music": Value::Null,
        "track": Value::Null,
        "reuseLast": false,
        "killFlash": false,
        "flashColor": "",
        "hsZoom": false,
        "editFx": false,
        "startKey": options.start_key,
        "autoStart": options.auto_start,
        "setupCommands": options.setup_commands,
        "fixDemo": false,
        "stretch": false,
        "merge": false,
        "keepParts": false,
        "partsDir": parts_dir,
        "reshade": false,
        "ultra": false,
    });

    Ok(MappedJob {
        job: job_json,
        clips: clip_refs,
        parts_dir,
    })
}

// Normalize slashes and collapse `.`/`..` lexically (used by pure path helpers and tests).
pub fn normalize_lexical(path: &str) -> String {
    let s = path.replace('\\', "/");
    let prefix = if s.starts_with("//") {
        "//"
    } else if s.starts_with('/') {
        "/"
    } else {
        ""
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    format!("{prefix}{}", parts.join("/"))
}

pub fn strip_dem_extension(path: &str) -> String {
    let norm = path.replace('\\', "/");
    if norm.len() >= 4
        && let Some(tail) = norm.get(norm.len() - 4..)
        && tail.eq_ignore_ascii_case(".dem")
    {
        return norm[..norm.len() - 4].to_string();
    }
    norm
}

// If demo_path lives inside csgo_dir, returns the relative playdemo path (forward slashes, no `.dem`).
pub fn relative_inside_csgo(csgo_dir: &str, demo_path: &str) -> Option<String> {
    let base = normalize_lexical(csgo_dir);
    let demo = normalize_lexical(demo_path);
    if base.is_empty() || demo.is_empty() {
        return None;
    }
    let base_key = base.to_ascii_lowercase();
    let demo_key = demo.to_ascii_lowercase();
    let base_trim = base_key.trim_end_matches('/');
    if base_trim.is_empty() || demo_key.len() <= base_trim.len() || !demo_key.starts_with(base_trim)
    {
        return None;
    }
    if demo_key.as_bytes().get(base_trim.len()).copied() != Some(b'/') {
        return None;
    }
    let rel = &demo[base_trim.len() + 1..];
    if rel.is_empty() {
        return None;
    }
    Some(strip_dem_extension(rel))
}

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 14695981039346656037;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

fn sanitize_demo_stem(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.chars() {
        let c = if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '_'
        };
        if out.len() >= 40 {
            break;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "demo".into()
    } else {
        trimmed.to_string()
    }
}

// Deterministic unique .dem name for csgoDir/demolab_tmp (no network, no random).
pub fn temp_demo_filename(demo_path: &str) -> String {
    let key = if cfg!(windows) {
        normalize_lexical(demo_path).to_ascii_lowercase()
    } else {
        normalize_lexical(demo_path)
    };
    let hash = fnv1a64(key.as_bytes());
    let plain = normalize_lexical_slashes(demo_path);
    let name = plain.rsplit('/').next().unwrap_or(&plain);
    let stem = if let Some((head, tail)) = name.rsplit_once('.') {
        if tail.eq_ignore_ascii_case("dem") {
            head
        } else {
            name
        }
    } else {
        name
    };
    format!("{}-{hash:016x}.dem", sanitize_demo_stem(stem))
}

fn normalize_lexical_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

pub fn temp_demo_play_path(filename: &str) -> String {
    format!("demolab_tmp/{}", strip_dem_extension(filename))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> RecordingRequest {
        let steamid = (STEAM64_BASE + 42).to_string();
        serde_json::from_value(json!({
            "runId": "run-1",
            "workDir": "/tmp/fl/work/run-1",
            "hlae": { "exe": "/opt/hlae/HLAE.exe", "dir": "/opt/hlae", "width": 1280, "height": 960, "fps": 60 },
            "ffmpeg": { "path": "/opt/ffmpeg/ffmpeg.exe" },
            "cs2": { "dir": "/opt/cs2", "csgoDir": "/opt/cs2/game/csgo" },
            "node": { "path": "/opt/node/node.exe", "parserDir": "/opt/parser" },
            "options": {
                "autoStart": true,
                "closeRunningCs2": true,
                "keepRaw": false,
                "hud": "killfeed",
                "xray": true,
                "fov": 95,
                "setupCommands": ["cl_drawhud 1", "cl_draw_only_deathnotices 0"]
            },
            "jobs": [
                {
                    "id": "job-1",
                    "demoPath": "/opt/cs2/game/csgo/demos/a.dem",
                    "demoId": "hash-a",
                    "map": "de_mirage",
                    "tickrate": 64,
                    "player": { "steamid": "76561198000000000", "name": "Alpha", "slot": 3, "accountId": 123 },
                    "clips": [
                        { "id": "clip-a", "round": 7, "startTick": 1000, "endTick": 2000, "killTicks": [1200, 1500] },
                        { "id": "clip-b", "round": 8, "startTick": 3000, "endTick": 4000,
                          "kills": [{ "tick": 3200, "victim": "V", "weapon": "ak47" }, { "tick": 3500 }] }
                    ]
                },
                {
                    "id": "job-2",
                    "demoPath": "/home/me/demos/b.dem",
                    "player": { "steamid": steamid, "name": "KÁZSÉ♿♿", "slot": 0 },
                    "clips": [
                        { "id": "clip-c", "round": 1, "startTick": 500, "endTick": 900 }
                    ]
                }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn defaults_are_parity_slice_friendly() {
        let req: RecordingRequest = serde_json::from_value(json!({
            "runId": "r",
            "workDir": "/w",
            "hlae": { "exe": "h", "dir": "d", "width": 1920, "height": 1080, "fps": 60 },
            "ffmpeg": { "path": "f" },
            "cs2": { "dir": "c" },
            "jobs": [{
                "id": "j", "demoPath": "x.dem",
                "player": { "steamid": "76561197960265728", "name": "n", "slot": 1 },
                "clips": [{ "id": "c", "round": 1, "startTick": 10, "endTick": 20 }]
            }]
        }))
        .unwrap();
        assert!(req.options.auto_start);
        assert!(!req.options.close_running_cs2);
        assert_eq!(req.options.hud, "full");
        assert_eq!(req.options.fov, 90);
        assert_eq!(req.options.start_key, "f10");
        assert!(req.options.setup_commands.is_empty());
        assert_eq!(
            csgo_dir(&req).to_string_lossy().replace('\\', "/"),
            "c/game/csgo"
        );
    }

    #[test]
    fn maps_request_to_engine_job_with_flat_order() {
        let req = sample_request();
        let demos = HashMap::from([
            (
                "/opt/cs2/game/csgo/demos/a.dem".to_string(),
                "demos/a".to_string(),
            ),
            (
                "/home/me/demos/b.dem".to_string(),
                "demolab_tmp/b-123".to_string(),
            ),
        ]);
        let mapped = build_engine_job(&req, &demos, "run-1").unwrap();
        let j = &mapped.job;
        assert_eq!(j["out"], "/tmp/fl/work/run-1");
        assert_eq!(j["partsDir"].as_str(), Some(mapped.parts_dir.as_str()));
        assert_eq!(
            mapped.parts_dir.replace('\\', "/"),
            "/tmp/fl/work/run-1/parts"
        );
        assert_eq!(j["merge"], false);
        assert_eq!(j["keepParts"], false);
        assert_eq!(j["blur"], false);
        assert_eq!(j["hideDemoUi"], true);
        assert_eq!(j["hud"], "killfeed");
        assert_eq!(j["xray"], true);
        assert_eq!(j["fov"], 95);
        assert_eq!(j["width"], 1280);
        assert_eq!(j["height"], 960);
        assert_eq!(j["fps"], 60);
        assert_eq!(j["autoStart"], true);
        assert_eq!(j["startKey"], "f10");
        assert_eq!(
            j["setupCommands"],
            json!(["cl_drawhud 1", "cl_draw_only_deathnotices 0"])
        );
        assert_eq!(j["fixDemo"], false);
        assert_eq!(j["reshade"], false);
        assert_eq!(j["pixel"]["weapons"], false);
        assert_eq!(j["music"], Value::Null);
        // flattened clip order: job1 clip-a, job1 clip-b, job2 clip-c
        assert_eq!(mapped.clips.len(), 3);
        let want_refs: [(&str, &str, usize); 3] = [
            ("job-1", "clip-a", 0),
            ("job-1", "clip-b", 1),
            ("job-2", "clip-c", 2),
        ];
        for (c, (job, clip, idx)) in mapped.clips.iter().zip(want_refs) {
            assert_eq!(
                (c.job_id.as_str(), c.clip_id.as_str(), c.index),
                (job, clip, idx)
            );
        }
        let clips = j["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[0]["accountId"], 123);
        assert_eq!(clips[0]["killTicks"], json!([1200, 1500]));
        assert_eq!(clips[0]["round"], 7);
        assert_eq!(clips[0]["start"], 1000);
        assert_eq!(clips[0]["end"], 2000);
        assert_eq!(clips[0]["slot"], 3);
        assert_eq!(clips[0]["demo"], "demos/a");
        assert_eq!(clips[1]["killTicks"], json!([3200, 3500]));
        assert_eq!(clips[0]["name"], "Alpha");
        // job2: slot 0 name fallback + steamid accountId
        assert_eq!(clips[2]["slot"], 0);
        assert_eq!(clips[2]["name"], "KÁZSÉ♿♿");
        assert_eq!(clips[2]["accountId"], 42);
        assert_eq!(clips[2]["killTicks"], json!([]));
        assert_eq!(clips[2]["demo"], "demolab_tmp/b-123");
        assert_eq!(j["demo"], "demos/a");
        // sidecar request carry-over fields land in the engine job JSON
        assert_eq!(j["hlae"], "/opt/hlae/HLAE.exe");
        assert_eq!(j["cs2"], "/opt/cs2/game/bin/win64/cs2.exe");
        assert_eq!(j["crf"], PART_CRF);
    }

    #[test]
    fn options_default_to_auto_start_true() {
        let req: RecordingRequest = serde_json::from_value(json!({
            "runId": "r",
            "workDir": "/w",
            "hlae": { "exe": "h", "dir": "d", "width": 1920, "height": 1080, "fps": 60 },
            "ffmpeg": { "path": "f" },
            "cs2": { "dir": "c" },
            "jobs": [{
                "id": "j", "demoPath": "x.dem",
                "player": { "name": "n", "slot": 1 },
                "clips": [{ "id": "c", "round": 1, "startTick": 10, "endTick": 20 }]
            }]
        }))
        .unwrap();
        let demos = HashMap::from([("x.dem".to_string(), "x".to_string())]);
        let mapped = build_engine_job(&req, &demos, "stamp").unwrap();
        assert_eq!(mapped.job["autoStart"], true);
        assert_eq!(mapped.job["hud"], "full");
        assert_eq!(mapped.job["fov"], 90);
        assert_eq!(mapped.job["startKey"], "f10");
        assert_eq!(mapped.job["fixDemo"], false);
        assert_eq!(mapped.job["clips"][0]["accountId"], 0);
    }

    #[test]
    fn validates_slot_name_and_clip_ranges() {
        let mut req = sample_request();
        req.jobs[1].player.slot = Some(65);
        assert!(
            validate_request(&req)
                .unwrap_err()
                .contains("between 0 and 64")
        );
        req.jobs[1].player.slot = Some(0);
        req.jobs[1].player.name = Some("  \";\r\n ".into());
        assert!(
            validate_request(&req)
                .unwrap_err()
                .contains("no recording slot or usable name")
        );
        req.jobs[1].player.name = Some("KÁZSÉ♿♿".into());
        assert!(validate_request(&req).is_ok());
        req.jobs[0].clips[0].end_tick = req.jobs[0].clips[0].start_tick;
        assert!(validate_request(&req).unwrap_err().contains("endTick"));
        req.jobs[0].clips[0].end_tick = 2000;
        req.options.hud = "weird".into();
        assert!(
            validate_request(&req)
                .unwrap_err()
                .contains("unsupported hud")
        );
        req.options.hud = "full".into();
        req.jobs.clear();
        assert!(validate_request(&req).unwrap_err().contains("jobs"));
    }

    #[test]
    fn resolves_account_id_from_explicit_or_steamid() {
        let explicit = PlayerSpec {
            account_id: Some(999),
            steamid: Some("bad".into()),
            ..Default::default()
        };
        assert_eq!(resolve_account_id(&explicit), 999);
        let valid = PlayerSpec {
            steamid: Some((STEAM64_BASE + 77).to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_account_id(&valid), 77);
        let base = PlayerSpec {
            steamid: Some(STEAM64_BASE.to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_account_id(&base), 0);
        let too_small = PlayerSpec {
            steamid: Some("123".into()),
            ..Default::default()
        };
        assert_eq!(resolve_account_id(&too_small), 0);
        let too_big = PlayerSpec {
            steamid: Some((STEAM64_BASE + u32::MAX as u64 + 1).to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_account_id(&too_big), 0);
        let missing = PlayerSpec::default();
        assert_eq!(resolve_account_id(&missing), 0);
    }

    #[test]
    fn relative_inside_csgo_strips_extension_and_normalizes_slashes() {
        let csgo = "/opt/cs2/game/csgo";
        assert_eq!(
            relative_inside_csgo(csgo, "/opt/cs2/game/csgo/demos/my demo.dem"),
            Some("demos/my demo".to_string())
        );
        assert_eq!(
            relative_inside_csgo(csgo, "/opt/cs2/game/csgo/demos/a.DEM"),
            Some("demos/a".to_string())
        );
        assert_eq!(
            relative_inside_csgo("C:\\cs2\\game\\csgo", "C:\\cs2\\game\\csgo\\demos\\x.dem"),
            Some("demos/x".to_string())
        );
        // outside or merely prefix-similar paths are not considered inside
        assert_eq!(relative_inside_csgo(csgo, "/home/me/x.dem"), None);
        assert_eq!(
            relative_inside_csgo(csgo, "/opt/cs2/game/csgo2/x.dem"),
            None
        );
        assert_eq!(
            relative_inside_csgo(csgo, "/opt/cs2/game/csgo/../other/x.dem"),
            None
        );
    }

    #[test]
    fn temp_demo_names_are_deterministic_and_safe() {
        let a = temp_demo_filename("/home/me/My Demo (1).dem");
        let b = temp_demo_filename("/home/me/My Demo (1).dem");
        let c = temp_demo_filename("/home/me/other.dem");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.ends_with(".dem"));
        assert!(a.starts_with("My_Demo__1-"), "{a}");
        assert!(
            a.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        );
        let play = temp_demo_play_path(&a);
        assert!(play.starts_with("demolab_tmp/"));
        assert!(!play.ends_with(".dem"));
        assert_eq!(temp_demo_play_path("abc.dem"), "demolab_tmp/abc");
        assert_eq!(sanitize_stamp("run/1:2"), "run_1_2");
        assert_eq!(sanitize_stamp("///"), "render");
    }
}
