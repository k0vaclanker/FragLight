//! RecordingRequest schema and pure mapping to the engine `render::Job` JSON.
//! Everything here is filesystem-free so mapping/validation can be unit tested; prep.rs handles paths/files.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use clipforge_core::rec::render::{sanitize_spec_name, validate_spec_target};

pub const STEAM64_BASE: u64 = 76561197960265728;
pub const DEFAULT_FOV: u32 = 90;
pub const DEFAULT_START_KEY: &str = "f10";
pub const PART_CRF: u32 = 18;
/// The engine (render.rs) and scripts/hud.cjs use a fixed 64-tick timebase; reject non-64 demos
/// instead of silently mixing tick rates between camera (job.tickrate) and core/prep timing.
pub const SUPPORTED_TICKRATE: u32 = 64;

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
    pub tickrate: Option<u32>,
    #[serde(default)]
    pub player: PlayerSpec,
    // optional team/slot roster for per-clip voice chat masks ("team" / "enemy")
    #[serde(default)]
    pub roster: Vec<RosterMember>,
    #[serde(default)]
    pub clips: Vec<ClipSpec>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RosterMember {
    pub steamid: Option<String>,
    pub account_id: Option<u64>,
    pub slot: Option<u32>,
    pub team: Option<i32>,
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
    pub hits: Option<Vec<HitSpec>>,
    #[serde(default)]
    pub shot_ticks: Option<Vec<u32>>,
    #[serde(default)]
    pub ends_round: Option<bool>,
    #[serde(default)]
    pub respawn: Option<u32>,
    #[serde(default)]
    pub next_start: Option<u32>,
    #[serde(default)]
    pub tail_secs: Option<u32>,
    #[serde(default)]
    pub preset: Option<Value>,
    #[serde(default)]
    pub camera_anchors: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillSpec {
    pub tick: u32,
    #[serde(default)]
    pub victim: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub victim_steamid: Option<String>,
    #[serde(default)]
    pub victim_slot: Option<u32>,
    #[serde(default)]
    pub headshot: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HitSpec {
    pub tick: u32,
    pub dmg: u32,
    #[serde(default)]
    pub head: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipRef {
    pub job_id: String,
    pub clip_id: String,
    pub round: u32,
    pub index: usize,
    pub camera: Option<Value>,
    pub pass: Option<u32>,
    pub split_reason: Option<String>,
}

pub struct MappedJob {
    pub job: Value,
    pub clips: Vec<ClipRef>,
    pub parts_dir: String,
    pub warnings: Vec<String>,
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

pub fn account_id_of(steamid: Option<&str>, explicit: Option<u64>) -> u64 {
    if let Some(id) = explicit {
        return id;
    }
    let Some(raw) = steamid else { return 0 };
    let Ok(steamid) = raw.trim().parse::<u64>() else {
        return 0;
    };
    if steamid < STEAM64_BASE {
        return 0;
    }
    let id = steamid - STEAM64_BASE;
    if id <= u32::MAX as u64 { id } else { 0 }
}

pub fn resolve_account_id(player: &PlayerSpec) -> u64 {
    account_id_of(player.steamid.as_deref(), player.account_id)
}

fn same_roster_member(player: &PlayerSpec, member: &RosterMember, player_account: u64) -> bool {
    if let (Some(ps), Some(ms)) = (player.steamid.as_deref(), member.steamid.as_deref()) {
        let (ps, ms) = (ps.trim(), ms.trim());
        if !ps.is_empty() && ps == ms {
            return true;
        }
    }
    let member_account = account_id_of(member.steamid.as_deref(), member.account_id);
    player_account != 0 && member_account == player_account
}

// Resolves a preset voice mode to tv_listen_voice_indices mask (lo, hi) plus the effective mode.
fn resolve_voice(
    mode: &str,
    player: &PlayerSpec,
    roster: &[RosterMember],
) -> ((i64, i64), &'static str, Option<String>) {
    match mode {
        "none" => ((0, 0), "none", None),
        "all" => ((-1, -1), "all", None),
        "team" | "enemy" => {
            let player_account = resolve_account_id(player);
            let me = roster
                .iter()
                .find(|m| same_roster_member(player, m, player_account))
                .and_then(|m| m.team);
            let Some(me) = me else {
                return (
                    (0, 0),
                    "none",
                    Some(format!(
                        "voice \"{mode}\" needs roster[] with the player's team; falling back to \"none\""
                    )),
                );
            };
            let want_team = mode == "team";
            // tv_listen_voice_indices (lo) covers slots 1..=32, _h (hi) covers slots 33..=64.
            // Build both as unsigned 32-bit words so slot 64 never shifts into the sign bit of
            // an i64 (the old 1i64 << 63 produced a negative console value).
            let mut lo = 0u32;
            let mut hi = 0u32;
            for m in roster {
                let Some(slot) = m.slot.filter(|s| (1..=64).contains(s)) else {
                    continue;
                };
                let Some(team) = m.team else { continue };
                if (team == me) == want_team {
                    if slot <= 32 {
                        lo |= 1u32 << (slot - 1);
                    } else {
                        hi |= 1u32 << (slot - 33);
                    }
                }
            }
            (
                (lo as i64, hi as i64),
                if want_team { "team" } else { "enemy" },
                None,
            )
        }
        _ => ((0, 0), "none", None),
    }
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
        "full" | "killfeed" | "game" | "match" | "none" => {}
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
        if let Some(tickrate) = job.tickrate
            && tickrate != SUPPORTED_TICKRATE
        {
            return Err(format!(
                "job {}: tickrate {tickrate} is unsupported; the recording engine and hud.cjs assume {SUPPORTED_TICKRATE}-tick demos",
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

// Last tick visited by a clip take, including appended camera inserts / replays / reaction tail
// (reported to the planner for metadata; intra-take backward seeks remain in 4C).
fn clip_take_end_tick(end_tick: u32, clip_json: &Value) -> u32 {
    let mut end = end_tick;
    let mut bump = |tick: u32| {
        end = end.max(tick);
    };
    if let Some(inserts) = clip_json.get("inserts").and_then(Value::as_array) {
        for ins in inserts {
            if let Some(to) = ins.get("to").and_then(Value::as_u64) {
                bump(to.min(u32::MAX as u64) as u32);
            }
        }
    }
    if let Some(to) = clip_json
        .get("tail")
        .and_then(|t| t.get("to"))
        .and_then(Value::as_u64)
    {
        bump(to.min(u32::MAX as u64) as u32);
    }
    if let Some(cine) = clip_json.get("cine") {
        if let Some(victims) = cine.get("victims").and_then(Value::as_array) {
            for v in victims {
                if let Some(kill) = v.get("kill").and_then(Value::as_u64) {
                    bump(kill.saturating_add(48).min(u32::MAX as u64) as u32);
                }
            }
        } else if let Some(kill) = cine.get("kill").and_then(Value::as_u64) {
            bump(kill.saturating_add(48).min(u32::MAX as u64) as u32);
        }
    }
    end
}

pub fn build_engine_job(
    req: &RecordingRequest,
    demos: &HashMap<String, String>,
    stamp: &str,
) -> Result<MappedJob, String> {
    validate_request(req)?;
    let parts_dir = join_path_str(&req.work_dir, "parts");
    let cs2_exe = cs2_exe_path(&req.cs2.dir);
    let mut flat_clip_jsons: Vec<Value> = Vec::new();
    let mut planner_clips: Vec<crate::planner::PlanClip> = Vec::new();
    let mut clip_refs = Vec::new();
    let mut first_demo: Option<String> = None;
    let mut warnings: Vec<String> = Vec::new();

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
        let effects_list: Vec<crate::preset::PresetEffects> = job
            .clips
            .iter()
            .map(|c| crate::preset::parse_effects(c.preset.as_ref()))
            .collect();
        let job_voice_any = effects_list.iter().any(|e| e.voice.is_some());

        for (clip_idx, clip) in job.clips.iter().enumerate() {
            let ctx = format!("job {} clip {}", job.id, clip.id);
            let e = &effects_list[clip_idx];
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
            let kills = clip.kills.as_deref().unwrap_or(&[]);
            let mut hs_ticks: Vec<u32> = kills
                .iter()
                .filter(|k| k.headshot == Some(true))
                .map(|k| k.tick)
                .filter(|t| *t >= clip.start_tick && *t <= clip.end_tick)
                .collect();
            hs_ticks.sort_unstable();
            hs_ticks.dedup();
            let hits_json: Vec<Value> = clip
                .hits
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|h| json!({ "tick": h.tick, "dmg": h.dmg, "head": h.head }))
                .collect();
            let shot_ticks: Vec<u32> = clip.shot_ticks.clone().unwrap_or_default();

            // whitelisted preset effects become per-clip `fx` overrides for core
            let mut fx = serde_json::Map::new();
            if let Some(v) = e.slowmo {
                fx.insert("slowmo".into(), json!(v));
            }
            if let Some(v) = e.damage {
                fx.insert("damage".into(), json!(v));
            }
            if let Some(v) = e.xray {
                fx.insert("xray".into(), json!(v));
            }
            if let Some(v) = &e.hud {
                fx.insert("hud".into(), json!(v));
            }
            if let Some(v) = e.keys {
                fx.insert("keys".into(), json!(v));
            }
            if let Some(v) = e.replay_mark {
                fx.insert("replayMark".into(), json!(v));
            }
            if let Some(v) = e.replay_voice {
                fx.insert("replayVoice".into(), json!(v));
            }
            if let Some(v) = e.kill_flash {
                fx.insert("killFlash".into(), json!(v));
            }
            if let Some(v) = &e.flash_color {
                fx.insert("flashColor".into(), json!(v));
            } else if e.kill_flash == Some(true) {
                fx.insert("flashColor".into(), json!("pink"));
            }
            if let Some(v) = e.hs_zoom {
                fx.insert("hsZoom".into(), json!(v));
            }
            if let Some(v) = e.edit_fx {
                fx.insert("editFx".into(), json!(v));
            }
            if let Some(v) = e.fov {
                fx.insert("fov".into(), json!(v));
            }
            if let Some(v) = e.potato {
                fx.insert("potato".into(), json!(v));
            }
            if let Some(mode) = &e.motion_blur {
                match mode.as_str() {
                    "off" => {
                        fx.insert("blur".into(), json!(false));
                    }
                    "smooth" => {
                        fx.insert("blur".into(), json!(true));
                        fx.insert("blurSamples".into(), json!(3));
                        fx.insert("blurShort".into(), json!(false));
                    }
                    "cinematic" => {
                        fx.insert("blur".into(), json!(true));
                        fx.insert("blurSamples".into(), json!(12));
                        fx.insert("blurShort".into(), json!(true));
                    }
                    // parse_effects only returns whitelisted modes; unknown values never map.
                    _ => {}
                }
            }
            if let Some(v) = e.viewmodel_fov {
                fx.insert("viewmodelFov".into(), json!(v));
            }

            if e.damage == Some(true) && hits_json.is_empty() {
                warnings.push(format!(
                    "{ctx}: damage numbers need hit metadata (hits[]); the damage overlay will be empty"
                ));
            }
            if e.hs_zoom == Some(true) && hs_ticks.is_empty() {
                warnings.push(format!(
                    "{ctx}: hsZoom needs headshot kill metadata (kills[].headshot); the zoom will not trigger"
                ));
            }
            if e.edit_fx == Some(true) && shot_ticks.is_empty() {
                warnings.push(format!(
                    "{ctx}: editFx shot shake needs shotTicks metadata; recording without shot shake"
                ));
            }

            // victim POV replay (cine) from kills[].victimSlot or sanitized victim display name
            let mut cine_val: Option<Value> = None;
            if e.cam_victim == Some(true) {
                let mut sorted: Vec<&KillSpec> = kills
                    .iter()
                    .filter(|k| k.tick >= clip.start_tick && k.tick <= clip.end_tick)
                    .collect();
                sorted.sort_by_key(|k| k.tick);
                let mut victims: Vec<(u32, u8, Option<String>)> = Vec::new();
                let mut used_name = false;
                for k in sorted {
                    if let Some(slot) = k.victim_slot.filter(|s| (1..=64).contains(s)) {
                        victims.push((k.tick, slot as u8, None));
                    } else if let Some(vname) = k
                        .victim
                        .as_deref()
                        .map(sanitize_spec_name)
                        .filter(|n| !n.is_empty())
                        && validate_spec_target(0, &vname).is_ok()
                    {
                        victims.push((k.tick, 0, Some(vname)));
                        used_name = true;
                    }
                }
                if victims.is_empty() {
                    warnings.push(format!(
                        "{ctx}: camVictim enabled but no kill has a victimSlot or usable victim name; victim POV replay skipped"
                    ));
                } else {
                    if used_name {
                        warnings.push(format!(
                            "{ctx}: camVictim uses victim display names because kills lack victimSlot; targeting falls back to sanitized names"
                        ));
                    }
                    let last = victims.last().expect("victims is not empty").clone();
                    let victims_json: Vec<Value> = victims
                        .iter()
                        .map(|(tick, slot, vname)| {
                            let mut v = json!({ "kill": tick, "slot": slot });
                            if let Some(n) = vname {
                                v["name"] = json!(n);
                            }
                            v
                        })
                        .collect();
                    cine_val = Some(json!({
                        "kill": last.0,
                        "victimSlot": if last.1 > 0 { json!(last.1) } else { Value::Null },
                        "victims": victims_json,
                        "orbitXml": Value::Null,
                        "orbitEnd": Value::Null,
                    }));
                }
            }

            // per-clip voice chat mask; explicit "none"/"all" need no roster, team/enemy use roster[]
            let mut effective_voice_mode = "none".to_string();
            let mut clip_voice: Option<(i64, i64)> = None;
            if let Some(mode) = e.voice.as_deref() {
                let (mask, eff, warn) = resolve_voice(mode, &job.player, &job.roster);
                clip_voice = Some(mask);
                effective_voice_mode = eff.to_string();
                if let Some(w) = warn {
                    warnings.push(format!("{ctx}: {w}"));
                }
            } else if job_voice_any {
                clip_voice = Some((0, 0));
            }

            // post-round reaction tail (voiceTail) from optional endsRound/respawn/nextStart metadata
            let mut tail_val: Option<Value> = None;
            if e.voice_tail == Some(true) {
                if effective_voice_mode == "none" {
                    warnings.push(format!(
                        "{ctx}: voiceTail has no effect while voice is \"none\"; reaction tail skipped"
                    ));
                } else {
                    match (clip.ends_round, clip.respawn) {
                        (Some(true), Some(respawn)) => {
                            let from = respawn as i64 + 64;
                            let tail_secs = clip.tail_secs.unwrap_or(4).clamp(1, 12) as i64;
                            let mut to = from + tail_secs * 64;
                            if let Some(next) = clip.next_start {
                                to = to.min(next as i64 - 8);
                            }
                            if to - from >= 64 {
                                tail_val = Some(json!({ "from": from as u32, "to": to as u32 }));
                            } else {
                                warnings.push(format!(
                                    "{ctx}: voiceTail window is empty after nextStart clamp; reaction tail skipped"
                                ));
                            }
                        }
                        _ => warnings.push(format!(
                            "{ctx}: voiceTail enabled but clip lacks endsRound/respawn metadata; reaction tail skipped"
                        )),
                    }
                }
            }

            // Slice 4B/6: optional single or bounded multi-phase camera preset planning. Missing/
            // invalid anchors fall back to POV with a warning; pov-only/effects-only clips keep the
            // exact previous job shape. Per-insert speed is omitted when it equals the 0.4x default.
            let mut camera_meta: Option<Value> = None;
            let mut camera_inserts: Vec<Value> = Vec::new();
            if let Some(parsed_camera) = crate::camera::parse_camera_phases(clip.preset.as_ref()) {
                let camera_ctx = crate::camera::CameraCtx {
                    clip_start: clip.start_tick,
                    clip_end: clip.end_tick,
                    tickrate: job.tickrate.unwrap_or(SUPPORTED_TICKRATE),
                    last_kill_tick: kill_ticks.iter().copied().max(),
                    pov_steamid: job.player.steamid.as_deref(),
                    pov_slot: job.player.slot.map(|s| s as u8),
                };
                let plan = crate::camera::plan_clip_camera_batch(
                    &parsed_camera,
                    clip.camera_anchors.as_ref(),
                    &camera_ctx,
                );
                for warning in &plan.warnings {
                    warnings.push(format!("{ctx}: {warning}"));
                }
                for insert in &plan.inserts {
                    let mut obj = json!({
                        "kill": insert.kill,
                        "from": insert.from,
                        "to": insert.to,
                        "xml": insert.xml.clone(),
                    });
                    if (insert.speed - crate::camera::CAMERA_SPEED_DEFAULT).abs() > 1e-9 {
                        obj["speed"] = json!(insert.speed);
                    }
                    camera_inserts.push(obj);
                }
                camera_meta = serde_json::to_value(&plan.metadata).ok();
            }

            let flat_index = clip_refs.len();
            // hud:"none" clean plate maps through the existing Clip.clean / cl_drawhud 0 machinery
            // (per-clip preset override wins over the job-wide options.hud baseline).
            let clip_hud_none =
                e.hud.as_deref() == Some("none") || (e.hud.is_none() && req.options.hud == "none");
            let mut clip_json = json!({
                "accountId": account_id,
                "name": name.clone(),
                "round": clip.round,
                "start": clip.start_tick,
                "end": clip.end_tick,
                "slot": slot,
                "killTicks": kill_ticks,
                "hits": hits_json,
                "hsTicks": hs_ticks,
                "shotTicks": shot_ticks,
                "drops": [],
                "demo": play_path.clone(),
                "night": false,
                "clean": clip_hud_none,
            });
            if !fx.is_empty() {
                clip_json["fx"] = Value::Object(fx);
            }
            if let Some(cine) = cine_val {
                clip_json["cine"] = cine;
            }
            if let Some(tail) = tail_val {
                clip_json["tail"] = tail;
            }
            if let Some((lo, hi)) = clip_voice {
                clip_json["voice"] = json!([lo, hi]);
            }
            if !camera_inserts.is_empty() {
                clip_json["inserts"] = Value::Array(camera_inserts);
            }
            let take_end_tick = clip_take_end_tick(clip.end_tick, &clip_json);
            planner_clips.push(
                crate::planner::PlanClip::new(
                    flat_index,
                    job.id.clone(),
                    clip.id.clone(),
                    play_path.clone(),
                    clip.start_tick,
                    clip.end_tick,
                )
                .with_take_end(take_end_tick),
            );
            flat_clip_jsons.push(clip_json);
            clip_refs.push(ClipRef {
                job_id: job.id.clone(),
                clip_id: clip.id.clone(),
                round: clip.round,
                index: flat_index,
                camera: camera_meta,
                pass: None,
                split_reason: None,
            });
        }
    }

    // Slice 4C: forward-only pass planning reorders clips for recording while keeping each clip's
    // request-flat `partIndex` (and result association) stable.
    let plan = crate::planner::plan_passes(&planner_clips);
    warnings.extend(plan.warnings.iter().cloned());
    let mut ordered_clips: Vec<Value> = Vec::with_capacity(flat_clip_jsons.len());
    for planned in plan.ordered_clips() {
        let Some(mut clip_json) = flat_clip_jsons.get(planned.flat_index).cloned() else {
            continue;
        };
        if let Some(obj) = clip_json.as_object_mut() {
            obj.insert("partIndex".into(), json!(planned.flat_index));
            obj.insert("pass".into(), json!(planned.pass_index));
            if let Some(reason) = planned.split_reason {
                obj.insert("splitReason".into(), json!(reason.as_str()));
            }
        }
        ordered_clips.push(clip_json);
        if let Some(r) = clip_refs.get_mut(planned.flat_index) {
            r.pass = Some(planned.pass_index as u32);
            r.split_reason = planned.split_reason.map(|r| r.as_str().to_string());
        }
    }

    let first_demo = first_demo.ok_or_else(|| "no clips in request".to_string())?;
    let options = &req.options;
    let job_json = json!({
        "demo": first_demo,
        "hlae": req.hlae.exe.trim(),
        "cs2": cs2_exe,
        "out": req.work_dir,
        "clips": ordered_clips,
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
        "keepRaw": options.keep_raw,
        "partsDir": parts_dir,
        "reshade": false,
        "ultra": false,
    });

    Ok(MappedJob {
        job: job_json,
        clips: clip_refs,
        parts_dir,
        warnings,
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

fn temp_demo_filename_with_key(demo_path: &str, key_suffix: &str) -> String {
    let plain = normalize_lexical_slashes(demo_path);
    let base_key = if cfg!(windows) {
        plain.to_ascii_lowercase()
    } else {
        plain.clone()
    };
    let key = format!("{base_key}\0{}", key_suffix.trim());
    let hash = fnv1a64(key.as_bytes());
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

// Deterministic unique .dem name for csgoDir/demolab_tmp (no network, no random).
#[allow(dead_code)]
pub fn temp_demo_filename(demo_path: &str) -> String {
    temp_demo_filename_with_key(demo_path, "")
}

// Run-owned deterministic .dem name for csgoDir/demolab_tmp: includes runId so a concurrent or
// crashed run's file at a deterministic path is never mistaken for ours or deleted.
pub fn temp_demo_filename_for_run(demo_path: &str, run_id: &str) -> String {
    temp_demo_filename_with_key(demo_path, run_id)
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
    fn temp_demo_filename_is_run_owned() {
        let a = temp_demo_filename_for_run("/home/me/x.dem", "run-1");
        let b = temp_demo_filename_for_run("/home/me/x.dem", "run-1");
        let c = temp_demo_filename_for_run("/home/me/x.dem", "run-2");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("x-") && a.ends_with(".dem"), "{a}");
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

    fn demos_for(req: &RecordingRequest) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for (i, job) in req.jobs.iter().enumerate() {
            map.insert(job.demo_path.clone(), format!("demos/demo-{i}"));
        }
        map
    }

    #[test]
    fn default_and_invalid_presets_keep_parity_clip_shape() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = None;
        req.jobs[0].clips[1].preset = Some(json!({
            "id": "bad",
            "effects": { "hud": "cinema", "fov": 59, "slowmo": "yes", "mirv_cmd": "quit", "unknown": true }
        }));
        req.jobs[1].clips[0].preset = Some(json!({ "id": "pov-only", "effects": {} }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
        let clips = mapped.job["clips"].as_array().unwrap();
        for (idx, clip) in clips.iter().enumerate() {
            assert!(
                clip.get("fx").is_none(),
                "clip {idx} must not get overrides"
            );
            assert!(clip.get("cine").is_none());
            assert!(clip.get("tail").is_none());
            assert!(clip.get("voice").is_none());
            assert_eq!(clip["hits"], json!([]));
            assert_eq!(clip["hsTicks"], json!([]));
            assert_eq!(clip["shotTicks"], json!([]));
        }
        assert_eq!(mapped.job["slowmo"], false);
        assert_eq!(mapped.job["damage"], false);
        assert_eq!(mapped.job["keys"], false);
        assert_eq!(mapped.job["replayVoice"], false);
        assert_eq!(mapped.job["replayMark"], false);
        assert_eq!(mapped.job["killFlash"], false);
        assert_eq!(mapped.job["hsZoom"], false);
        assert_eq!(mapped.job["editFx"], false);
        assert_eq!(mapped.job["fixDemo"], false);
        assert_eq!(mapped.job["autoStart"], true);
    }

    #[test]
    fn maps_every_whitelisted_effect_to_clip_fx_and_metadata() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "frag-pop",
            "effects": {
                "slowmo": true, "damage": true, "xray": false, "hud": "killfeed",
                "keys": true, "killFlash": true, "flashColor": "gold",
                "hsZoom": true, "editFx": true, "fov": 110
            }
        }));
        req.jobs[0].clips[0].kills = Some(vec![KillSpec {
            tick: 1200,
            victim: Some("V".into()),
            victim_steamid: None,
            victim_slot: Some(5),
            headshot: Some(true),
        }]);
        req.jobs[0].clips[0].hits = Some(vec![HitSpec {
            tick: 1190,
            dmg: 42,
            head: true,
        }]);
        req.jobs[0].clips[0].shot_ticks = Some(vec![1180, 1190]);

        req.jobs[0].clips[1].preset = Some(json!({
            "id": "victim-pov",
            "effects": { "camVictim": true, "replayMark": true, "replayVoice": true }
        }));
        req.jobs[0].clips[1].kills = Some(vec![
            KillSpec {
                tick: 3200,
                victim: Some("Victim A".into()),
                victim_steamid: None,
                victim_slot: Some(7),
                headshot: Some(false),
            },
            KillSpec {
                tick: 3500,
                victim: Some("Victim B".into()),
                victim_steamid: None,
                victim_slot: Some(8),
                headshot: Some(false),
            },
        ]);

        req.jobs[1].clips[0].preset = Some(json!({
            "id": "custom",
            "effects": { "killFlash": true, "flashColor": "white", "slowmo": true }
        }));

        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        let fx0 = clips[0]["fx"].as_object().unwrap();
        assert_eq!(fx0["slowmo"], true);
        assert_eq!(fx0["damage"], true);
        assert_eq!(fx0["xray"], false);
        assert_eq!(fx0["hud"], "killfeed");
        assert_eq!(fx0["keys"], true);
        assert_eq!(fx0["killFlash"], true);
        assert_eq!(fx0["flashColor"], "gold");
        assert_eq!(fx0["hsZoom"], true);
        assert_eq!(fx0["editFx"], true);
        assert_eq!(fx0["fov"], 110);
        assert_eq!(clips[0]["hsTicks"], json!([1200]));
        assert_eq!(
            clips[0]["hits"],
            json!([{ "tick": 1190, "dmg": 42, "head": true }])
        );
        assert_eq!(clips[0]["shotTicks"], json!([1180, 1190]));

        let fx1 = clips[1]["fx"].as_object().unwrap();
        assert_eq!(fx1["replayMark"], true);
        assert_eq!(fx1["replayVoice"], true);
        assert_eq!(
            clips[1]["cine"],
            json!({
                "kill": 3500,
                "victimSlot": 8,
                "victims": [
                    { "kill": 3200, "slot": 7 },
                    { "kill": 3500, "slot": 8 }
                ],
                "orbitXml": null,
                "orbitEnd": null
            })
        );

        let fx2 = clips[2]["fx"].as_object().unwrap();
        assert_eq!(fx2["killFlash"], true);
        assert_eq!(fx2["flashColor"], "white");
        assert_eq!(fx2["slowmo"], true);
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
        // job-wide parity defaults stay untouched; per-clip overrides carry the preset
        assert_eq!(mapped.job["slowmo"], false);
        assert_eq!(mapped.job["hud"], "killfeed");
    }

    #[test]
    fn maps_potato_motion_blur_and_viewmodel_fov_to_per_clip_fx() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "custom",
            "version": 3,
            "effects": { "potato": true, "motionBlur": "cinematic", "viewmodelFov": 54 }
        }));
        req.jobs[0].clips[1].preset = Some(json!({
            "id": "custom",
            "effects": { "motionBlur": " Smooth ", "viewmodelFov": 68 }
        }));
        req.jobs[1].clips[0].preset = Some(json!({ "id": "pov-only", "effects": {} }));

        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(
            clips[0]["fx"],
            json!({
                "potato": true,
                "blur": true,
                "blurSamples": 12,
                "blurShort": true,
                "viewmodelFov": 54
            })
        );
        assert_eq!(
            clips[1]["fx"],
            json!({
                "blur": true,
                "blurSamples": 3,
                "blurShort": false,
                "viewmodelFov": 68
            })
        );
        // absent effects keep the parity clip shape (no fx key), inheriting job-wide defaults
        assert!(clips[2].get("fx").is_none());
        // job-wide defaults stay untouched and preserve old behavior
        assert_eq!(mapped.job["blur"], false);
        assert_eq!(mapped.job["blurSamples"], 3);
        assert_eq!(mapped.job["blurShort"], false);
        assert_eq!(mapped.job["potato"], false);
        assert_eq!(mapped.job["vmFov"], 68.0);
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
    }

    #[test]
    fn motion_blur_off_and_invalid_effects_map_to_expected_clip_fx() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "effects": { "potato": false, "motionBlur": "off", "viewmodelFov": 54.4 }
        }));
        req.jobs[0].clips[1].preset = Some(json!({}));
        req.jobs[1].clips[0].preset = Some(json!({
            "effects": { "potato": "yes", "motionBlur": "ultra", "viewmodelFov": "60" }
        }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(
            clips[0]["fx"],
            json!({ "potato": false, "blur": false, "viewmodelFov": 54 })
        );
        assert!(clips[1].get("fx").is_none());
        assert!(clips[2].get("fx").is_none());
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
    }

    #[test]
    fn cam_victim_falls_back_to_sanitized_name_or_warns_when_missing() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset =
            Some(json!({ "effects": { "camVictim": true, "replayMark": true } }));
        req.jobs[0].clips[0].kills = Some(vec![KillSpec {
            tick: 1200,
            victim: Some("  Bad\"Name;\r\n  ".into()),
            victim_steamid: None,
            victim_slot: None,
            headshot: Some(false),
        }]);
        req.jobs[0].clips[1].preset = Some(json!({ "effects": { "camVictim": true } }));
        req.jobs[0].clips[1].kills = Some(vec![]);
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["cine"]["victimSlot"], Value::Null);
        assert_eq!(
            clips[0]["cine"]["victims"][0],
            json!({ "kill": 1200, "slot": 0, "name": "BadName" })
        );
        assert!(clips[1].get("cine").is_none());
        assert!(
            mapped.warnings.iter().any(|w| w.contains("display names")),
            "{:?}",
            mapped.warnings
        );
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("victim POV replay skipped")),
            "{:?}",
            mapped.warnings
        );
    }

    #[test]
    fn maps_voice_masks_and_voice_tail_per_clip() {
        let mut req = sample_request();
        req.jobs[0].player.steamid = Some("76561198000000000".into());
        req.jobs[0].player.account_id = Some(123);
        req.jobs[0].roster = vec![
            RosterMember {
                steamid: Some("76561198000000000".into()),
                account_id: Some(123),
                slot: Some(3),
                team: Some(2),
            },
            RosterMember {
                steamid: None,
                account_id: Some(124),
                slot: Some(4),
                team: Some(2),
            },
            RosterMember {
                steamid: None,
                account_id: Some(125),
                slot: Some(5),
                team: Some(3),
            },
        ];
        req.jobs[0].clips[0].preset =
            Some(json!({ "effects": { "voice": "team", "voiceTail": true } }));
        req.jobs[0].clips[0].ends_round = Some(true);
        req.jobs[0].clips[0].respawn = Some(3000);
        req.jobs[0].clips[0].next_start = Some(3400);
        req.jobs[0].clips[0].tail_secs = Some(2);
        req.jobs[0].clips[1].preset = Some(json!({ "effects": { "voice": "enemy" } }));
        req.jobs[1].clips[0].preset = Some(json!({ "effects": { "voice": "all" } }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["voice"], json!([(1 << 2) | (1 << 3), 0]));
        assert_eq!(clips[0]["tail"], json!({ "from": 3064, "to": 3192 }));
        assert_eq!(clips[1]["voice"], json!([1 << 4, 0]));
        assert_eq!(clips[2]["voice"], json!([-1, -1]));
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
    }

    #[test]
    fn voice_team_without_roster_and_voice_tail_without_voice_warn_and_skip() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset =
            Some(json!({ "effects": { "voice": "team", "voiceTail": true } }));
        req.jobs[0].clips[0].ends_round = Some(true);
        req.jobs[0].clips[0].respawn = Some(3000);
        req.jobs[0].clips[1].preset =
            Some(json!({ "effects": { "voice": "all", "voiceTail": true } }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["voice"], json!([0, 0]));
        assert!(clips[0].get("tail").is_none());
        assert!(clips[1].get("tail").is_none());
        assert!(
            mapped.warnings.iter().any(|w| w.contains("needs roster")),
            "{:?}",
            mapped.warnings
        );
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("voiceTail enabled but clip lacks endsRound/respawn")),
            "{:?}",
            mapped.warnings
        );
    }

    #[test]
    fn per_clip_presets_keep_flattened_order_and_ref_association() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({ "effects": { "slowmo": true } }));
        req.jobs[0].clips[1].preset = Some(json!({ "effects": { "hud": "killfeed" } }));
        req.jobs[1].clips[0].preset = Some(json!({ "effects": { "hsZoom": true, "fov": 80 } }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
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
            assert_eq!(
                mapped.job["clips"][idx]["demo"],
                if idx < 2 {
                    "demos/demo-0"
                } else {
                    "demos/demo-1"
                }
            );
        }
        assert_eq!(mapped.job["clips"][0]["fx"], json!({ "slowmo": true }));
        assert_eq!(mapped.job["clips"][1]["fx"], json!({ "hud": "killfeed" }));
        assert_eq!(
            mapped.job["clips"][2]["fx"],
            json!({ "hsZoom": true, "fov": 80 })
        );
    }

    #[test]
    fn voice_masks_split_slots_33_to_64_into_high_word() {
        let player = PlayerSpec {
            steamid: Some("76561198000000000".into()),
            name: Some("Me".into()),
            slot: Some(32),
            account_id: Some(1),
        };
        let roster = vec![
            RosterMember {
                steamid: Some("76561198000000000".into()),
                account_id: Some(1),
                slot: Some(32),
                team: Some(2),
            },
            RosterMember {
                steamid: None,
                account_id: None,
                slot: Some(64),
                team: Some(2),
            },
            RosterMember {
                steamid: None,
                account_id: None,
                slot: Some(33),
                team: Some(3),
            },
        ];
        // slot 32 lives in the low word bit 31
        let (team, mode, warn) = resolve_voice("team", &player, &roster);
        assert_eq!(mode, "team");
        assert!(warn.is_none());
        // slot 32 lives in low word bit 31; slot 64 (same team) lives in high word bit 31
        // (never a negative 64-bit value)
        assert_eq!(team, ((1u32 << 31) as i64, (1u32 << 31) as i64));
        // slot 33 is high word bit 0; enemy picks the opposite team
        let (enemy, mode, warn) = resolve_voice("enemy", &player, &roster);
        assert_eq!(mode, "enemy");
        assert!(warn.is_none());
        assert_eq!(enemy, (0, 1));
        // mixed roster keeps each word independent
        let player1 = PlayerSpec {
            account_id: Some(7),
            ..Default::default()
        };
        let mixed = vec![
            RosterMember {
                account_id: Some(7),
                slot: Some(1),
                team: Some(2),
                ..Default::default()
            },
            RosterMember {
                account_id: None,
                slot: Some(33),
                team: Some(2),
                ..Default::default()
            },
            RosterMember {
                account_id: None,
                slot: Some(32),
                team: Some(2),
                ..Default::default()
            },
        ];
        let (mask, _, _) = resolve_voice("team", &player1, &mixed);
        assert_eq!(mask, ((1u32 | (1u32 << 31)) as i64, 1));
    }

    #[test]
    fn rejects_non_64_tickrate_instead_of_mixing_timebases() {
        let mut req = sample_request();
        req.jobs[0].tickrate = Some(128);
        let err = validate_request(&req).unwrap_err();
        assert!(err.contains("tickrate 128 is unsupported"), "{err}");
        assert!(err.contains("64-tick"), "{err}");
        let err = build_engine_job(&req, &demos_for(&req), "stamp")
            .err()
            .unwrap();
        assert!(err.contains("unsupported"), "{err}");
        req.jobs[0].tickrate = Some(64);
        assert!(validate_request(&req).is_ok());
        req.jobs[0].tickrate = None;
        assert!(validate_request(&req).is_ok());
    }

    #[test]
    fn keep_raw_option_is_mapped_to_engine_job() {
        let mut req = sample_request();
        req.options.keep_raw = true;
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.job["keepRaw"], true);
        req.options.keep_raw = false;
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.job["keepRaw"], false);
    }

    fn camera_anchors_for(kill_tick: u32) -> Value {
        json!({
            "version": 1,
            "anchor": {
                "killTick": kill_tick,
                "attackerSteamid": "76561198000000000",
                "victimSteamid": "76561198000000001",
                "attackerSlot": 3,
                "victimSlot": 5,
                "killIndex": 0
            },
            "round": {
                "startTick": 400,
                "freezeEndTick": 500,
                "endTick": 2600,
                "nextStartTick": 4000
            },
            "gameTimeOffset": 10.0,
            "stepTicks": 2,
            "players": [
                {
                    "steamid": "76561198000000001",
                    "slot": 5,
                    "role": "victim",
                    "samples": [
                        [500, 100.0, 200.0, 0.0, 45.0, -5.0, true, 0.0],
                        [1000, 100.0, 200.0, 0.0, 45.0, -5.0, true, 0.0],
                        [kill_tick, 100.0, 200.0, 0.0, 45.0, -5.0, true, 0.0],
                        [2000, 100.0, 200.0, 0.0, 45.0, -5.0, false, 0.0],
                        [4000, 100.0, 200.0, 0.0, 45.0, -5.0, false, 0.0]
                    ]
                },
                {
                    "steamid": "76561198000000000",
                    "slot": 3,
                    "role": "killer",
                    "samples": [
                        [500, 0.0, 100.0, 0.0, 0.0, 0.0, true, 0.0],
                        [1000, 0.0, 100.0, 0.0, 0.0, 0.0, true, 0.0],
                        [kill_tick, 0.0, 100.0, 0.0, 0.0, 0.0, true, 0.0],
                        [2000, 0.0, 100.0, 0.0, 0.0, 0.0, true, 0.0],
                        [4000, 0.0, 100.0, 0.0, 0.0, 0.0, true, 0.0]
                    ]
                },
                {
                    "steamid": "76561198000000002",
                    "slot": 4,
                    "role": "pov",
                    "samples": [
                        [500, 50.0, 150.0, 0.0, 180.0, 0.0, true, 0.0],
                        [1000, 50.0, 150.0, 0.0, 180.0, 0.0, true, 0.0],
                        [kill_tick, 50.0, 150.0, 0.0, 180.0, 0.0, true, 0.0],
                        [2000, 50.0, 150.0, 0.0, 180.0, 0.0, true, 0.0],
                        [4000, 50.0, 150.0, 0.0, 180.0, 0.0, true, 0.0]
                    ]
                }
            ]
        })
    }

    #[test]
    fn camera_preset_and_anchors_map_to_insert_and_metadata() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "death-orbit",
            "version": 2,
            "effects": { "slowmo": true, "hud": "killfeed" },
            "camera": {
                "mode": " ORBIT ",
                "anchor": "last-kill",
                "target": "victim",
                "startDelaySec": 0.1,
                "durationSec": 1.0,
                "distance": 120,
                "height": 40,
                "orbitDeg": 90,
                "yawOffsetDeg": 10,
                "panDeg": 60,
                "fovStart": 90,
                "fovEnd": 70,
                "easing": "ease-out",
                "speed": 0.5,
                "pushIn": 0.9,
                "xml": "<campath><points/></campath>",
                "commands": ["quit"]
            }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));

        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
        let clips = mapped.job["clips"].as_array().unwrap();
        // preset effects still map exactly as in Slice 3B; camera must not leak into fx
        assert_eq!(clips[0]["fx"], json!({ "slowmo": true, "hud": "killfeed" }));
        // one post-kill camera insert: kill=anchorTick, from/to=camera window (delay 0.1s=6 ticks, 1.0s=64 ticks)
        let inserts = clips[0]["inserts"].as_array().unwrap();
        assert_eq!(inserts.len(), 1);
        assert_eq!(inserts[0]["kill"], 1200);
        assert_eq!(inserts[0]["from"], 1206);
        assert_eq!(inserts[0]["to"], 1270);
        let xml = inserts[0]["xml"].as_str().unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\""));
        assert!(xml.contains("<campath>\n<points>\n"));
        assert!(xml.contains("<p t=\"28.84375\""), "{xml}"); // 10 + 1206/64
        assert!(xml.contains("fov=\"90.00\""));
        // caller-supplied raw XML/commands never pass through
        assert!(!xml.contains("quit"));
        assert!(!xml.contains("<campath><points/>"));
        // clip 1 has no camera preset: no inserts key anywhere else
        assert!(clips[1].get("inserts").is_none());
        assert!(clips[2].get("inserts").is_none());
        // per-clip result metadata (returned in record.done clip entries)
        assert!(mapped.clips[0].camera.is_some());
        assert!(mapped.clips[1].camera.is_none());
        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["mode"], "orbit");
        assert_eq!(cam["used"], true);
        assert_eq!(cam["anchor"], "last-kill");
        assert_eq!(cam["anchorTick"], 1200);
        assert_eq!(cam["target"], "victim");
        assert_eq!(cam["role"], "victim");
        assert_eq!(cam["window"], json!({ "startTick": 1206, "endTick": 1270 }));
        assert_eq!(cam["fov"], json!({ "start": 90.0, "end": 70.0 }));
        assert_eq!(cam["distance"], 120.0);
        assert_eq!(cam["height"], 40.0);
        assert_eq!(cam["orbitDeg"], 90.0);
        assert_eq!(cam["yawOffsetDeg"], 10.0);
        assert_eq!(cam["panDeg"], 60.0);
        assert_eq!(cam["easing"], "ease-out");
        assert_eq!(cam["speed"], 0.5);
        assert_eq!(cam["pushIn"], 0.9);
        assert_eq!(cam["take"], "insert");
        assert_eq!(cam["fallback"], false);
        assert_eq!(cam["geometryUsed"], false);
        assert_eq!(cam["planHash"].as_str().unwrap().len(), 16);
        assert_eq!(cam["warnings"], json!([]));
        // deterministic planning
        let mapped_b = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.job, mapped_b.job);
        assert_eq!(mapped.clips[0].camera, mapped_b.clips[0].camera);
    }

    #[test]
    fn hud_none_maps_clean_plate_and_options_baseline() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "effects": { "hud": "none", "keys": true }
        }));
        req.jobs[0].clips[1].preset = Some(json!({ "effects": { "hud": "full" } }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["fx"], json!({ "hud": "none", "keys": true }));
        assert_eq!(clips[0]["clean"], true);
        assert_eq!(clips[1]["fx"], json!({ "hud": "full" }));
        assert_eq!(clips[1]["clean"], false);
        // job-wide baseline stays "killfeed"; clip-c has no fx override and is not clean
        assert_eq!(clips[2]["clean"], false);
        assert!(clips[2].get("fx").is_none());
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);

        // options.hud:"none" is the job-wide clean baseline; per-clip hud overrides win
        let mut opt = sample_request();
        opt.options.hud = "none".into();
        opt.jobs[0].clips[0].preset = Some(json!({ "effects": { "hud": "full" } }));
        let mapped = build_engine_job(&opt, &demos_for(&opt), "stamp").unwrap();
        assert_eq!(mapped.job["hud"], "none");
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["clean"], false);
        assert!(clips[0].get("fx").is_some());
        assert_eq!(clips[1]["clean"], true);
        assert!(clips[1].get("fx").is_none());
        assert_eq!(clips[2]["clean"], true);

        // default options.hud:"full" keeps clean:false byte parity
        let base = build_engine_job(&sample_request(), &demos_for(&req), "stamp").unwrap();
        assert!(
            base.job["clips"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["clean"] == false)
        );
    }

    #[test]
    fn camera_insert_speed_maps_only_when_not_default() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": {
                "mode": "orbit", "anchor": "last-kill", "target": "victim",
                "startDelaySec": 0.0, "durationSec": 0.5, "speed": 0.7
            }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        let insert = &clips[0]["inserts"][0];
        assert_eq!(insert["speed"], 0.7);
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["speed"], 0.7);

        // default 0.4x omits the new key so requests/presets using defaults keep prior shape
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": {
                "mode": "orbit", "anchor": "last-kill", "target": "victim",
                "startDelaySec": 0.0, "durationSec": 0.5
            }
        }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let insert = &mapped.job["clips"][0]["inserts"][0];
        assert!(insert.get("speed").is_none(), "{insert}");
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["speed"], 0.4);

        // out-of-range speeds clamp to the sidecar 0.25..=1.0 contract before mapping
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": {
                "mode": "orbit", "anchor": "last-kill", "target": "victim",
                "startDelaySec": 0.0, "durationSec": 0.5, "speed": 3.0
            }
        }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.job["clips"][0]["inserts"][0]["speed"], 1.0);
    }

    #[test]
    fn camera_phases_map_to_multiple_inserts_with_deterministic_metadata() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "effects": { "slowmo": true },
            "camera": {
                "phases": [
                    {
                        "mode": "orbit", "anchor": "last-kill", "target": "victim",
                        "startDelaySec": 0.0, "durationSec": 0.5, "speed": 0.5
                    },
                    {
                        "mode": "static", "anchor": "clip-end", "target": "victim",
                        "startDelaySec": 0.0, "durationSec": 0.5, "speed": 0.8
                    }
                ]
            }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
        let clips = mapped.job["clips"].as_array().unwrap();
        // camera phases never leak into fx; effects mapping stays the existing shape
        assert_eq!(clips[0]["fx"], json!({ "slowmo": true }));
        let inserts = clips[0]["inserts"].as_array().unwrap();
        assert_eq!(inserts.len(), 2);
        assert_eq!(inserts[0]["kill"], 1200);
        assert_eq!(inserts[0]["from"], 1200);
        assert_eq!(inserts[0]["to"], 1232);
        assert_eq!(inserts[0]["speed"], 0.5);
        assert_eq!(inserts[1]["kill"], 2000);
        assert_eq!(inserts[1]["from"], 2000);
        assert_eq!(inserts[1]["to"], 2032);
        assert_eq!(inserts[1]["speed"], 0.8);
        assert_ne!(inserts[0]["xml"], inserts[1]["xml"]);
        assert!(inserts[0]["xml"].as_str().unwrap().starts_with("<?xml"));
        assert!(inserts[1]["xml"].as_str().unwrap().starts_with("<?xml"));
        // clips without camera keep no inserts key; metadata follows flattened clip order
        assert!(clips[1].get("inserts").is_none());
        assert!(clips[2].get("inserts").is_none());
        assert!(mapped.clips[1].camera.is_none());

        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["used"], true);
        assert_eq!(cam["fallback"], false);
        assert_eq!(cam["take"], "insert");
        assert_eq!(cam["mode"], "orbit");
        assert_eq!(cam["planHash"].as_str().unwrap().len(), 16);
        let phases = cam["phases"].as_array().unwrap();
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0]["mode"], "orbit");
        assert_eq!(
            phases[0]["window"],
            json!({ "startTick": 1200, "endTick": 1232 })
        );
        assert_eq!(phases[0]["speed"], 0.5);
        assert_eq!(phases[1]["mode"], "static");
        assert_eq!(
            phases[1]["window"],
            json!({ "startTick": 2000, "endTick": 2032 })
        );
        assert_eq!(phases[1]["speed"], 0.8);
        assert_eq!(phases[0]["warnings"], json!([]));
        assert_eq!(phases[1]["warnings"], json!([]));

        // deterministic mapping and plan hash
        let mapped_b = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.job, mapped_b.job);
        assert_eq!(mapped.clips[0].camera, mapped_b.clips[0].camera);
        // single legacy phase metadata never gains a phases key
        let mut single = sample_request();
        single.jobs[0].clips[0].preset = Some(json!({
            "camera": {
                "mode": "orbit", "anchor": "last-kill", "target": "victim",
                "startDelaySec": 0.0, "durationSec": 0.5
            }
        }));
        single.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));
        let mapped_single = build_engine_job(&single, &demos_for(&single), "stamp").unwrap();
        assert!(
            mapped_single.clips[0]
                .camera
                .as_ref()
                .unwrap()
                .get("phases")
                .is_none()
        );
        assert!(
            mapped_single.job["clips"][0]["inserts"][0]
                .get("speed")
                .is_none()
        );
    }

    #[test]
    fn camera_phase_fallbacks_and_overlap_warn_without_failing() {
        // overlapping phases: first phase stays usable, second is skipped with a warning
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": { "phases": [
                { "mode": "orbit", "anchor": "last-kill", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 },
                { "mode": "zoom", "anchor": "last-kill", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 }
            ] }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["inserts"].as_array().unwrap().len(), 1);
        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["used"], true);
        assert_eq!(cam["phases"][1]["used"], false);
        assert_eq!(cam["phases"][1]["fallback"], true);
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("clip-a") && w.contains("overlaps"))
        );

        // missing anchors: every phase falls back softly to POV, no inserts, warnings surfaced
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": { "phases": [
                { "mode": "orbit", "anchor": "last-kill", "target": "victim" },
                { "mode": "static", "anchor": "clip-end", "target": "victim" }
            ] }
        }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.job["clips"][0].get("inserts").is_none());
        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["used"], false);
        assert_eq!(cam["fallback"], true);
        assert_eq!(cam["take"], "pov");
        assert_eq!(cam["phases"].as_array().unwrap().len(), 2);
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("camera phase 1:"))
        );
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("camera phase 2:"))
        );

        // more than 3 phases / invalid entries surface parser warnings and stay bounded
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": { "phases": [
                { "mode": "orbit", "anchor": "last-kill", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 },
                { "mode": "nope" },
                { "mode": "zoom", "anchor": "clip-end", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 },
                { "mode": "static", "anchor": "round-end", "target": "victim" }
            ] }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["phases"].as_array().unwrap().len(), 2);
        assert!(mapped.warnings.iter().any(|w| w.contains("phase 2")));
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("at most 3 phases"))
        );
        assert!(mapped.clips[0].camera.is_some());
    }

    #[test]
    fn camera_missing_or_malformed_anchors_fall_back_to_pov_with_warning() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "death-orbit",
            "camera": { "mode": "orbit", "anchor": "last-kill", "target": "victim" }
        }));
        // no cameraAnchors on the clip
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert!(clips[0].get("inserts").is_none());
        let cam = mapped.clips[0].camera.as_ref().unwrap();
        assert_eq!(cam["used"], false);
        assert_eq!(cam["fallback"], true);
        assert_eq!(cam["take"], "pov");
        assert!(cam["warnings"].as_array().is_some_and(|w| !w.is_empty()));
        assert!(mapped.clips[1].camera.is_none());
        assert_eq!(mapped.warnings.len(), 1);
        assert!(
            mapped.warnings[0].contains("job-1 clip clip-a")
                && mapped.warnings[0].contains("falling back to POV"),
            "{:?}",
            mapped.warnings
        );
        // malformed anchors (wrong version) also fail soft, not the run
        req.jobs[0].clips[0].camera_anchors = Some(json!({ "version": 2, "anchor": {} }));
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.job["clips"][0].get("inserts").is_none());
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["fallback"], true);
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("invalid camera anchors"))
        );
        // non-monotonic samples fail soft too
        let mut bad = camera_anchors_for(1200);
        bad["players"][0]["samples"][1][0] = json!(400);
        req.jobs[0].clips[0].camera_anchors = Some(bad);
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(mapped.job["clips"][0].get("inserts").is_none());
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["fallback"], true);
    }

    #[test]
    fn camera_absent_unknown_or_post_zoom_keeps_pov_engine_job_shape() {
        let req = sample_request();
        let baseline = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert!(baseline.clips.iter().all(|c| c.camera.is_none()));
        let base_clips = baseline.job["clips"].as_array().unwrap();
        for clip in base_clips {
            assert!(clip.get("inserts").is_none());
            assert!(clip.get("camera").is_none());
        }

        // unknown camera mode resolves to POV-only with no warning and no metadata
        let mut unknown = sample_request();
        unknown.jobs[0].clips[0].preset =
            Some(json!({ "camera": { "mode": "nope", "anchor": "last-kill" } }));
        let mapped = build_engine_job(&unknown, &demos_for(&unknown), "stamp").unwrap();
        assert_eq!(mapped.job, baseline.job);
        assert!(mapped.warnings.is_empty());
        assert!(mapped.clips[0].camera.is_none());

        // post-zoom was deferred and must not be accepted as a camera mode; it resolves like any
        // unknown mode to POV-only parity with no camera metadata and no warning
        let mut post = sample_request();
        post.jobs[0].clips[0].preset = Some(json!({
            "effects": { "slowmo": true },
            "camera": { "mode": "post-zoom", "anchor": "last-kill", "target": "victim" }
        }));
        let mapped = build_engine_job(&post, &demos_for(&post), "stamp").unwrap();
        assert!(mapped.warnings.is_empty(), "{:?}", mapped.warnings);
        assert!(mapped.clips[0].camera.is_none());
        let clips = mapped.job["clips"].as_array().unwrap();
        assert!(clips[0].get("inserts").is_none());
        assert_eq!(clips[0]["fx"], json!({ "slowmo": true }));
        assert_eq!(clips[1], baseline.job["clips"][1]);
        assert_eq!(clips[2], baseline.job["clips"][2]);
    }

    #[test]
    fn camera_metadata_follows_flattened_clip_order_and_geometry_warns() {
        let mut req = sample_request();
        req.jobs[0].clips[0].preset = Some(json!({
            "camera": { "mode": "orbit", "anchor": "last-kill", "target": "victim", "durationSec": 0.5 }
        }));
        let mut anchors = camera_anchors_for(1200);
        anchors["geometryPath"] = json!("/definitely/not/a/real/awmh.mesh");
        req.jobs[0].clips[0].camera_anchors = Some(anchors);
        req.jobs[0].clips[1].preset = Some(json!({
            "camera": { "mode": "chase", "anchor": "last-kill", "target": "killer" }
        }));
        // clip-b has camera preset but no anchors -> fallback
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        assert_eq!(mapped.clips.len(), 3);
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[0]["inserts"].as_array().unwrap().len(), 1);
        assert!(clips[1].get("inserts").is_none());
        assert!(clips[2].get("inserts").is_none());
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["used"], true);
        assert_eq!(
            mapped.clips[0].camera.as_ref().unwrap()["geometryUsed"],
            false
        );
        assert_eq!(mapped.clips[1].camera.as_ref().unwrap()["fallback"], true);
        assert!(mapped.clips[2].camera.is_none());
        assert!(mapped.warnings.iter().any(|w| w.contains("geometryPath")));
        assert!(
            mapped
                .warnings
                .iter()
                .any(|w| w.contains("clip-b") && w.contains("falling back to POV"))
        );
    }

    #[test]
    fn pass_planner_reorders_same_demo_clips_but_keeps_flat_indices_and_camera_metadata() {
        let mut req = sample_request();
        // same demo clips requested out of tick order (non-overlapping): planner sorts by startTick
        req.jobs[0].clips[0].start_tick = 1000;
        req.jobs[0].clips[0].end_tick = 2000;
        req.jobs[0].clips[1].start_tick = 200;
        req.jobs[0].clips[1].end_tick = 500;
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "death-orbit",
            "camera": { "mode": "orbit", "anchor": "last-kill", "target": "victim", "durationSec": 0.5 }
        }));
        req.jobs[0].clips[0].camera_anchors = Some(camera_anchors_for(1200));

        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        // no split warnings: one pass per demo, just deterministic reordering within demo A
        assert!(
            !mapped.warnings.iter().any(|w| w.contains("pass planner")),
            "{:?}",
            mapped.warnings
        );
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 3);
        // recording order: demo A sorted by startTick -> clip-b (flat 1), clip-a (flat 0); then demo B (flat 2)
        assert_eq!(clips[0]["start"], 200);
        assert_eq!(clips[0]["partIndex"], 1);
        assert_eq!(clips[0]["pass"], 0);
        assert!(clips[0].get("inserts").is_none());
        assert_eq!(clips[1]["start"], 1000);
        assert_eq!(clips[1]["partIndex"], 0);
        assert_eq!(clips[1]["pass"], 0);
        assert_eq!(clips[1]["inserts"].as_array().unwrap().len(), 1);
        assert_eq!(clips[2]["partIndex"], 2);
        assert_eq!(clips[2]["pass"], 1);
        assert!(clips.iter().all(|c| c.get("splitReason").is_none()));

        // result refs stay in flattened request order and camera metadata stays on the flat clip
        assert_eq!(
            mapped
                .clips
                .iter()
                .map(|c| (c.job_id.as_str(), c.clip_id.as_str(), c.index))
                .collect::<Vec<_>>(),
            vec![
                ("job-1", "clip-a", 0),
                ("job-1", "clip-b", 1),
                ("job-2", "clip-c", 2)
            ]
        );
        assert!(mapped.clips[0].camera.is_some());
        assert_eq!(mapped.clips[0].camera.as_ref().unwrap()["used"], true);
        assert!(mapped.clips[1].camera.is_none());
        assert!(mapped.clips[2].camera.is_none());
        // each flat output maps deterministically to parts/part_NN.mp4
        assert_eq!(
            mapped
                .clips
                .iter()
                .map(|c| clipforge_core::rec::render::part_file_name(c.index))
                .collect::<Vec<_>>(),
            vec!["part_00.mp4", "part_01.mp4", "part_02.mp4"]
        );
    }

    #[test]
    fn pass_planner_splits_overlapping_same_demo_clips_and_reports_pass_warnings() {
        let mut req = sample_request();
        req.jobs[0].clips[0].start_tick = 3000;
        req.jobs[0].clips[0].end_tick = 5000;
        req.jobs[0].clips[1].start_tick = 3500;
        req.jobs[0].clips[1].end_tick = 4500;
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        // clip-b starts before clip-a ends -> new pass on the same demo, then demo B is its own pass
        assert_eq!(clips[0]["start"], 3000);
        assert_eq!(clips[0]["partIndex"], 0);
        assert_eq!(clips[0]["pass"], 0);
        assert_eq!(clips[1]["start"], 3500);
        assert_eq!(clips[1]["partIndex"], 1);
        assert_eq!(clips[1]["pass"], 1);
        assert_eq!(clips[1]["splitReason"], "overlap");
        assert_eq!(clips[2]["partIndex"], 2);
        assert_eq!(clips[2]["pass"], 2);
        assert_eq!(mapped.clips[0].pass, Some(0));
        assert_eq!(mapped.clips[1].pass, Some(1));
        assert_eq!(mapped.clips[1].split_reason.as_deref(), Some("overlap"));
        assert_eq!(mapped.clips[2].pass, Some(2));
        assert_eq!(mapped.clips[2].split_reason, None);
        let planner_warnings: Vec<&String> = mapped
            .warnings
            .iter()
            .filter(|w| w.contains("pass planner"))
            .collect();
        assert_eq!(planner_warnings.len(), 1, "{:?}", mapped.warnings);
        let w = planner_warnings[0];
        assert!(w.contains("starts recording pass 1"), "{w}");
        assert!(w.contains("overlap"), "{w}");
        assert!(w.contains("clip-b"), "{w}");
        // flattened result refs and part file mapping remain untouched
        assert_eq!(
            mapped.clips.iter().map(|c| c.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn pass_planner_splits_lead_in_and_keeps_demo_grouping_for_multiple_demos() {
        let mut req = sample_request();
        // clip-b starts at previous clip end + 191 -> lead-in split
        req.jobs[0].clips[0].start_tick = 1000;
        req.jobs[0].clips[0].end_tick = 2000;
        req.jobs[0].clips[1].start_tick = 2000 + crate::planner::PREROLL_TICKS - 1;
        req.jobs[0].clips[1].end_tick = 4000;
        let mapped = build_engine_job(&req, &demos_for(&req), "stamp").unwrap();
        let clips = mapped.job["clips"].as_array().unwrap();
        assert_eq!(clips[1]["splitReason"], "lead-in");
        assert_eq!(clips[1]["pass"], 1);
        assert!(mapped.warnings.iter().any(|w| w.contains("lead-in")));
        // demo B follows its own first pass with a new pass id
        assert_eq!(clips[2]["pass"], 2);
        assert_eq!(clips[2]["partIndex"], 2);
        // no duplicate/lost clips and no second terminal concept here: just deterministic job shape
        assert_eq!(
            mapped.job,
            build_engine_job(&req, &demos_for(&req), "stamp")
                .unwrap()
                .job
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
