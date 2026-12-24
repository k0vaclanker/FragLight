//! Slice 4B camera request parsing and deterministic `mirv_campath` planning.
//!
//! Everything here is pure with respect to the demo/request data: no network, no transfers, no
//! map-export helpers. The only optional filesystem probe is the caller-supplied `geometryPath`
//! readability check (no mesh collision/occlusion filtering yet; documented in the sidecar README).
//! Invalid/missing camera anchor data never fails the run: it resolves to POV-only metadata with a
//! warning, and no `inserts` entry is emitted.
use serde::Serialize;
use serde_json::Value;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const CAMERA_MODES: [&str; 5] = ["orbit", "pan", "zoom", "static", "chase"];
pub const CAMERA_ANCHORS: [&str; 6] = [
    "last-kill",
    "victim-death",
    "target-death",
    "clip-end",
    "round-end",
    "respawn",
];
pub const CAMERA_TARGETS: [&str; 4] = ["victim", "killer", "pov-player", "world"];
pub const CAMERA_EASINGS: [&str; 4] = ["linear", "ease-in", "ease-out", "ease-in-out"];

pub const MIN_WINDOW_SECS: f64 = 0.35;
const CHEST_HEIGHT: f64 = 46.0;
const EYE_HEIGHT: f64 = 64.0;
const DUCK_EYE_DROP: f64 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraMode {
    Orbit,
    Pan,
    Zoom,
    Static,
    Chase,
}

impl CameraMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "orbit" => Some(CameraMode::Orbit),
            "pan" => Some(CameraMode::Pan),
            "zoom" => Some(CameraMode::Zoom),
            "static" => Some(CameraMode::Static),
            "chase" => Some(CameraMode::Chase),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CameraMode::Orbit => "orbit",
            CameraMode::Pan => "pan",
            CameraMode::Zoom => "zoom",
            CameraMode::Static => "static",
            CameraMode::Chase => "chase",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorKind {
    LastKill,
    VictimDeath,
    TargetDeath,
    ClipEnd,
    RoundEnd,
    Respawn,
}

impl AnchorKind {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "last-kill" => Some(AnchorKind::LastKill),
            "victim-death" => Some(AnchorKind::VictimDeath),
            "target-death" => Some(AnchorKind::TargetDeath),
            "clip-end" => Some(AnchorKind::ClipEnd),
            "round-end" => Some(AnchorKind::RoundEnd),
            "respawn" => Some(AnchorKind::Respawn),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AnchorKind::LastKill => "last-kill",
            AnchorKind::VictimDeath => "victim-death",
            AnchorKind::TargetDeath => "target-death",
            AnchorKind::ClipEnd => "clip-end",
            AnchorKind::RoundEnd => "round-end",
            AnchorKind::Respawn => "respawn",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Victim,
    Killer,
    PovPlayer,
    World,
}

impl TargetKind {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "victim" => Some(TargetKind::Victim),
            "killer" => Some(TargetKind::Killer),
            "pov-player" => Some(TargetKind::PovPlayer),
            "world" => Some(TargetKind::World),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::Victim => "victim",
            TargetKind::Killer => "killer",
            TargetKind::PovPlayer => "pov-player",
            TargetKind::World => "world",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "linear" => Some(Easing::Linear),
            "ease-in" => Some(Easing::EaseIn),
            "ease-out" => Some(Easing::EaseOut),
            "ease-in-out" => Some(Easing::EaseInOut),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Easing::Linear => "linear",
            Easing::EaseIn => "ease-in",
            Easing::EaseOut => "ease-out",
            Easing::EaseInOut => "ease-in-out",
        }
    }

    fn apply(self, t: f64) -> f64 {
        let x = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => x,
            Easing::EaseIn => x * x,
            Easing::EaseOut => 1.0 - (1.0 - x) * (1.0 - x),
            Easing::EaseInOut => {
                if x < 0.5 {
                    2.0 * x * x
                } else {
                    1.0 - 2.0 * (1.0 - x) * (1.0 - x)
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraSpec {
    pub mode: CameraMode,
    pub anchor: AnchorKind,
    pub target: TargetKind,
    pub start_delay_sec: f64,
    pub duration_sec: f64,
    pub distance: f64,
    pub height: f64,
    pub orbit_deg: f64,
    pub yaw_offset_deg: f64,
    pub pan_deg: f64,
    pub fov_start: f64,
    pub fov_end: f64,
    pub easing: Easing,
    pub speed: f64,
    pub push_in: f64,
}

fn enum_value(value: Option<&Value>, allowed: &[&str]) -> Option<String> {
    let raw = value?.as_str()?.trim().to_ascii_lowercase();
    allowed.contains(&raw.as_str()).then_some(raw)
}

fn clamped_number(value: Option<&Value>, min: f64, max: f64, default: f64) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(min, max))
        .unwrap_or(default)
}

pub const CAMERA_SPEED_MIN: f64 = 0.25;
pub const CAMERA_SPEED_MAX: f64 = 1.0;
pub const CAMERA_SPEED_DEFAULT: f64 = 0.4;
pub const MAX_CAMERA_PHASES: usize = 3;

impl Default for CameraSpec {
    fn default() -> Self {
        CameraSpec {
            mode: CameraMode::Orbit,
            anchor: AnchorKind::LastKill,
            target: TargetKind::Victim,
            start_delay_sec: 0.15,
            duration_sec: 1.4,
            distance: 140.0,
            height: 50.0,
            orbit_deg: 120.0,
            yaw_offset_deg: 0.0,
            pan_deg: 90.0,
            fov_start: 90.0,
            fov_end: 70.0,
            easing: Easing::EaseOut,
            speed: CAMERA_SPEED_DEFAULT,
            push_in: 0.88,
        }
    }
}

fn parse_camera_bag(bag: &serde_json::Map<String, Value>) -> Option<CameraSpec> {
    let mode_name = enum_value(bag.get("mode"), &CAMERA_MODES)?;
    let mode = CameraMode::parse(&mode_name)?;
    let anchor_name =
        enum_value(bag.get("anchor"), &CAMERA_ANCHORS).unwrap_or_else(|| "last-kill".into());
    let anchor = AnchorKind::parse(&anchor_name).unwrap_or(AnchorKind::LastKill);
    let default_target = if mode == CameraMode::Chase {
        "killer"
    } else {
        "victim"
    };
    let target_name =
        enum_value(bag.get("target"), &CAMERA_TARGETS).unwrap_or_else(|| default_target.into());
    let target = TargetKind::parse(&target_name).unwrap_or(TargetKind::Victim);
    let easing_name =
        enum_value(bag.get("easing"), &CAMERA_EASINGS).unwrap_or_else(|| "ease-out".into());
    let easing = Easing::parse(&easing_name).unwrap_or(Easing::EaseOut);

    Some(CameraSpec {
        mode,
        anchor,
        target,
        start_delay_sec: clamped_number(bag.get("startDelaySec"), 0.0, 1.0, 0.15),
        duration_sec: clamped_number(bag.get("durationSec"), 0.4, 3.0, 1.4),
        distance: clamped_number(bag.get("distance"), 40.0, 250.0, 140.0),
        height: clamped_number(bag.get("height"), 0.0, 150.0, 50.0),
        orbit_deg: clamped_number(bag.get("orbitDeg"), -180.0, 180.0, 120.0),
        yaw_offset_deg: clamped_number(bag.get("yawOffsetDeg"), -90.0, 90.0, 0.0),
        pan_deg: clamped_number(bag.get("panDeg"), 30.0, 180.0, 90.0),
        fov_start: clamped_number(bag.get("fovStart"), 40.0, 110.0, 90.0),
        fov_end: clamped_number(bag.get("fovEnd"), 40.0, 110.0, 70.0),
        easing,
        speed: clamped_number(
            bag.get("speed"),
            CAMERA_SPEED_MIN,
            CAMERA_SPEED_MAX,
            CAMERA_SPEED_DEFAULT,
        ),
        push_in: clamped_number(bag.get("pushIn"), 0.7, 1.0, 0.88),
    })
}

/// Parses the whitelisted `clip.preset.camera` bag. Missing/unknown mode resolves to `None`
/// (POV-only parity); invalid individual values are stripped/clamped deterministically, and
/// unknown keys (raw XML, console commands, etc.) are never carried through.
pub fn parse_camera(preset: Option<&Value>) -> Option<CameraSpec> {
    let bag = preset
        .and_then(Value::as_object)
        .and_then(|p| p.get("camera"))
        .and_then(Value::as_object)?;
    parse_camera_bag(bag)
}

/// Result of parsing `clip.preset.camera`: either the legacy single-phase bag (byte-identical
/// behavior) or an explicit bounded `camera.phases` list (1..=3 entries). Unknown/invalid phase
/// entries are skipped deterministically with warnings; raw keys are never carried through.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPlanSpec {
    pub phases: Vec<CameraSpec>,
    pub explicit_phases: bool,
    pub warnings: Vec<String>,
}

/// Parses either a single legacy camera bag or `camera.phases` (1..=3 bounded phase bags).
pub fn parse_camera_phases(preset: Option<&Value>) -> Option<CameraPlanSpec> {
    let bag = preset
        .and_then(Value::as_object)
        .and_then(|p| p.get("camera"))
        .and_then(Value::as_object)?;
    if let Some(phases_value) = bag.get("phases") {
        let mut warnings = Vec::new();
        match phases_value.as_array() {
            Some(list) if !list.is_empty() => {
                let mut phases = Vec::new();
                for (idx, entry) in list.iter().enumerate() {
                    if idx >= MAX_CAMERA_PHASES {
                        warnings.push(format!(
                            "camera supports at most {MAX_CAMERA_PHASES} phases; ignoring extra phases"
                        ));
                        break;
                    }
                    let Some(entry_bag) = entry.as_object() else {
                        warnings.push(format!(
                            "camera phase {} must be an object; ignoring phase",
                            idx + 1
                        ));
                        continue;
                    };
                    match parse_camera_bag(entry_bag) {
                        Some(spec) => phases.push(spec),
                        None => warnings.push(format!(
                            "camera phase {} has a missing or unknown mode; ignoring phase",
                            idx + 1
                        )),
                    }
                }
                if phases.is_empty() {
                    if let Some(single) = parse_camera_bag(bag) {
                        warnings.push(
                            "camera phases contained no valid phase; falling back to the single camera bag"
                                .to_string(),
                        );
                        return Some(CameraPlanSpec {
                            phases: vec![single],
                            explicit_phases: false,
                            warnings,
                        });
                    }
                    return None;
                }
                return Some(CameraPlanSpec {
                    phases,
                    explicit_phases: true,
                    warnings,
                });
            }
            Some(_) => warnings.push(
                "camera phases must be a non-empty array; falling back to the single camera bag"
                    .to_string(),
            ),
            None => warnings.push(
                "camera phases must be an array; falling back to the single camera bag".to_string(),
            ),
        }
        if let Some(single) = parse_camera_bag(bag) {
            return Some(CameraPlanSpec {
                phases: vec![single],
                explicit_phases: false,
                warnings,
            });
        }
        return None;
    }
    parse_camera_bag(bag).map(|spec| CameraPlanSpec {
        phases: vec![spec],
        explicit_phases: false,
        warnings: Vec::new(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Pov,
    Victim,
    Killer,
}

impl Role {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pov" => Some(Role::Pov),
            "victim" => Some(Role::Victim),
            "killer" => Some(Role::Killer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub tick: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub alive: bool,
    pub duck: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerTrack {
    pub steamid: Option<String>,
    pub slot: Option<u8>,
    pub role: Role,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundBounds {
    #[allow(dead_code)]
    pub start_tick: u32,
    #[allow(dead_code)]
    pub freeze_end_tick: u32,
    pub end_tick: u32,
    pub next_start_tick: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorInfo {
    pub kill_tick: Option<u32>,
    pub attacker_steamid: Option<String>,
    pub victim_steamid: Option<String>,
    pub attacker_slot: Option<u8>,
    pub victim_slot: Option<u8>,
    #[allow(dead_code)]
    pub kill_index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraAnchors {
    #[allow(dead_code)]
    pub version: u32,
    pub anchor: AnchorInfo,
    pub round: Option<RoundBounds>,
    /// Required: derived as `game_time(anchorTick) - anchorTick / tickrate`. Missing/null must
    /// fail soft to POV instead of silently becoming demo time 0.0 (H1).
    pub game_time_offset: Option<f64>,
    pub step_ticks: u32,
    pub players: Vec<PlayerTrack>,
    pub geometry_path: Option<String>,
}

fn as_u32_value(value: &Value, what: &str) -> Result<u32, String> {
    if let Some(n) = value.as_u64()
        && n <= u32::MAX as u64
    {
        return Ok(n as u32);
    }
    if let Some(n) = value.as_f64()
        && n.is_finite()
        && n >= 0.0
        && n.fract() == 0.0
        && n <= u32::MAX as f64
    {
        return Ok(n as u32);
    }
    Err(format!("{what} must be a non-negative integer"))
}

fn opt_u32(
    map: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<u32>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(as_u32_value(value, what)?)),
    }
}

fn opt_string(
    map: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err(format!("{what} must be a string")),
    }
}

fn opt_slot(
    map: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<u8>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let slot = as_u32_value(value, what)?;
            if slot > 64 {
                return Err(format!("{what} must be between 0 and 64"));
            }
            Ok(Some(slot as u8))
        }
    }
}

fn finite_number(value: &Value, what: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{what} must be a finite number"))
}

fn parse_alive(value: &Value, what: &str) -> Result<bool, String> {
    if let Some(b) = value.as_bool() {
        return Ok(b);
    }
    if let Some(n) = value.as_f64().filter(|n| n.is_finite()) {
        return Ok(n > 0.5);
    }
    Err(format!("{what} must be a boolean or 0/1"))
}

fn parse_sample(value: &Value, what: &str) -> Result<Sample, String> {
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{what} must be an array [tick,x,y,z,yaw,pitch,alive,duck]"))?;
    if arr.len() < 8 {
        return Err(format!(
            "{what} must have at least 8 entries [tick,x,y,z,yaw,pitch,alive,duck]"
        ));
    }
    let tick = as_u32_value(&arr[0], &format!("{what}.tick"))?;
    let x = finite_number(&arr[1], &format!("{what}.x"))?;
    let y = finite_number(&arr[2], &format!("{what}.y"))?;
    let z = finite_number(&arr[3], &format!("{what}.z"))?;
    let yaw = finite_number(&arr[4], &format!("{what}.yaw"))?;
    let pitch = finite_number(&arr[5], &format!("{what}.pitch"))?;
    let alive = parse_alive(&arr[6], &format!("{what}.alive"))?;
    let duck = finite_number(&arr[7], &format!("{what}.duck"))?.clamp(0.0, 1.0);
    Ok(Sample {
        tick,
        x,
        y,
        z,
        yaw,
        pitch,
        alive,
        duck,
    })
}

fn parse_round(map: &serde_json::Map<String, Value>) -> Result<RoundBounds, String> {
    let req = |key: &str, what: &str| -> Result<u32, String> {
        let value = map
            .get(key)
            .ok_or_else(|| format!("cameraAnchors.round.{what} is required"))?;
        as_u32_value(value, &format!("cameraAnchors.round.{what}"))
    };
    let start_tick = req("startTick", "startTick")?;
    let freeze_end_tick = req("freezeEndTick", "freezeEndTick")?;
    let end_tick = req("endTick", "endTick")?;
    let next_start_tick = opt_u32(map, "nextStartTick", "cameraAnchors.round.nextStartTick")?;
    Ok(RoundBounds {
        start_tick,
        freeze_end_tick,
        end_tick,
        next_start_tick,
    })
}

fn parse_player(value: &Value, idx: usize) -> Result<PlayerTrack, String> {
    let what = format!("cameraAnchors.players[{idx}]");
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what} must be an object"))?;
    let steamid = opt_string(map, "steamid", &format!("{what}.steamid"))?;
    let slot = opt_slot(map, "slot", &format!("{what}.slot"))?;
    let role_raw = map
        .get("role")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .ok_or_else(|| format!("{what}.role is required"))?;
    let role = Role::parse(&role_raw)
        .ok_or_else(|| format!("{what}.role must be pov, victim or killer"))?;
    let arr = map
        .get("samples")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{what}.samples must be an array"))?;
    if arr.is_empty() {
        return Err(format!("{what}.samples must not be empty"));
    }
    let mut samples: Vec<Sample> = Vec::with_capacity(arr.len());
    for (i, raw) in arr.iter().enumerate() {
        let sample = parse_sample(raw, &format!("{what}.samples[{i}]"))?;
        if let Some(prev) = samples.last()
            && sample.tick <= prev.tick
        {
            return Err(format!(
                "{what}.samples ticks must be strictly increasing ({} then {})",
                prev.tick, sample.tick
            ));
        }
        samples.push(sample);
    }
    Ok(PlayerTrack {
        steamid,
        slot,
        role,
        samples,
    })
}

/// Parses `clip.cameraAnchors` (camelCase, version 1). Extra/unknown keys are tolerated; bad
/// numbers, non-monotonic samples or unsupported versions are reported as an error so the caller
/// can fall back to POV with a warning instead of rejecting the run.
pub fn parse_camera_anchors(raw: &Value) -> Result<CameraAnchors, String> {
    let map = raw
        .as_object()
        .ok_or_else(|| "cameraAnchors must be an object".to_string())?;
    let version_value = map
        .get("version")
        .ok_or_else(|| "cameraAnchors.version is required".to_string())?;
    let version = as_u32_value(version_value, "cameraAnchors.version")?;
    if version != 1 {
        return Err(format!(
            "unsupported cameraAnchors.version {version} (expected 1)"
        ));
    }
    let anchor_map = map
        .get("anchor")
        .and_then(Value::as_object)
        .ok_or_else(|| "cameraAnchors.anchor must be an object".to_string())?;
    let anchor = AnchorInfo {
        kill_tick: opt_u32(anchor_map, "killTick", "cameraAnchors.anchor.killTick")?,
        attacker_steamid: opt_string(
            anchor_map,
            "attackerSteamid",
            "cameraAnchors.anchor.attackerSteamid",
        )?,
        victim_steamid: opt_string(
            anchor_map,
            "victimSteamid",
            "cameraAnchors.anchor.victimSteamid",
        )?,
        attacker_slot: opt_slot(
            anchor_map,
            "attackerSlot",
            "cameraAnchors.anchor.attackerSlot",
        )?,
        victim_slot: opt_slot(anchor_map, "victimSlot", "cameraAnchors.anchor.victimSlot")?,
        // DemoLab uses -1 for "no kill in this clip"; treat it as absent.
        kill_index: match anchor_map.get("killIndex") {
            None | Some(Value::Null) => None,
            Some(value) if value.as_i64() == Some(-1) => None,
            Some(value) => Some(as_u32_value(value, "cameraAnchors.anchor.killIndex")?),
        },
    };
    let round = match map.get("round") {
        None | Some(Value::Null) => None,
        Some(Value::Object(obj)) => Some(parse_round(obj)?),
        Some(_) => return Err("cameraAnchors.round must be an object".to_string()),
    };
    let game_time_offset = match map.get("gameTimeOffset") {
        None | Some(Value::Null) => None,
        Some(value) => Some(finite_number(value, "cameraAnchors.gameTimeOffset")?),
    };
    let step_ticks = match map.get("stepTicks") {
        None | Some(Value::Null) => 2,
        Some(value) => {
            let step = as_u32_value(value, "cameraAnchors.stepTicks")?;
            if step == 0 {
                return Err("cameraAnchors.stepTicks must be at least 1".into());
            }
            step.min(64)
        }
    };
    let players = match map.get("players") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => {
            let mut out = Vec::with_capacity(list.len());
            for (i, value) in list.iter().enumerate() {
                out.push(parse_player(value, i)?);
            }
            out
        }
        Some(_) => return Err("cameraAnchors.players must be an array".to_string()),
    };
    let geometry_path = opt_string(map, "geometryPath", "cameraAnchors.geometryPath")?;
    Ok(CameraAnchors {
        version,
        anchor,
        round,
        game_time_offset,
        step_ticks,
        players,
        geometry_path,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraWindow {
    pub start_tick: u32,
    pub end_tick: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct FovMeta {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraMetadata {
    pub mode: String,
    pub used: bool,
    pub anchor: String,
    pub anchor_tick: Option<u32>,
    pub target: String,
    pub role: Option<String>,
    pub window: Option<CameraWindow>,
    pub fov: FovMeta,
    pub distance: f64,
    pub height: f64,
    pub orbit_deg: f64,
    pub yaw_offset_deg: f64,
    pub pan_deg: f64,
    pub easing: String,
    pub speed: f64,
    pub push_in: f64,
    pub take: String,
    pub fallback: bool,
    pub geometry_used: bool,
    pub plan_hash: String,
    pub warnings: Vec<String>,
    /// Present only for explicit bounded multi-phase plans (`camera.phases`): per-phase metadata
    /// in request phase order. Legacy single-phase metadata omits this key for byte parity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<CameraMetadata>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedInsert {
    pub kill: u32,
    pub from: u32,
    pub to: u32,
    pub xml: String,
    pub speed: f64,
}

#[derive(Debug, Clone)]
pub struct CameraPlan {
    pub metadata: CameraMetadata,
    pub insert: Option<PlannedInsert>,
    pub warnings: Vec<String>,
}

/// Inputs from the clip/job that are not part of `cameraAnchors`.
pub struct CameraCtx<'a> {
    #[allow(dead_code)]
    pub clip_start: u32,
    pub clip_end: u32,
    pub tickrate: u32,
    pub last_kill_tick: Option<u32>,
    pub pov_steamid: Option<&'a str>,
    pub pov_slot: Option<u8>,
}

fn probe_geometry_path(path: Option<&str>) -> (bool, Option<String>) {
    let Some(raw) = path.map(str::trim).filter(|s| !s.is_empty()) else {
        return (false, None);
    };
    let file = Path::new(raw);
    if !file.is_file() {
        return (
            false,
            Some(format!(
                "camera geometryPath not found: {raw}; continuing without collision checks (never transferred)"
            )),
        );
    }
    match File::open(file) {
        Ok(mut f) => {
            let mut byte = [0u8; 1];
            match f.read_exact(&mut byte) {
                Ok(()) => (true, None),
                Err(e) => (
                    false,
                    Some(format!(
                        "camera geometryPath is not readable ({e}): {raw}; continuing without collision checks"
                    )),
                ),
            }
        }
        Err(e) => (
            false,
            Some(format!(
                "camera geometryPath is not readable ({e}): {raw}; continuing without collision checks"
            )),
        ),
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 14695981039346656037;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

fn plan_hash_string(
    spec: &CameraSpec,
    anchor_tick: Option<u32>,
    window: Option<(u32, u32)>,
    role: Option<&str>,
    xml: Option<&str>,
    warnings: &[String],
) -> String {
    let mut canonical = String::new();
    canonical.push_str(&format!(
        "mode={};anchor={};target={};delay={:.6};dur={:.6};dist={:.6};height={:.6};orbit={:.6};yaw={:.6};pan={:.6};fov0={:.6};fov1={:.6};easing={};speed={:.6};push={:.6};anchor_tick={:?};window={:?};role={:?}",
        spec.mode.as_str(),
        spec.anchor.as_str(),
        spec.target.as_str(),
        spec.start_delay_sec,
        spec.duration_sec,
        spec.distance,
        spec.height,
        spec.orbit_deg,
        spec.yaw_offset_deg,
        spec.pan_deg,
        spec.fov_start,
        spec.fov_end,
        spec.easing.as_str(),
        spec.speed,
        spec.push_in,
        anchor_tick,
        window,
        role,
    ));
    if let Some(xml) = xml {
        canonical.push_str("|xml=");
        canonical.push_str(xml);
    }
    for warning in warnings {
        canonical.push_str("|warn=");
        canonical.push_str(warning);
    }
    format!("{:016x}", fnv1a64(canonical.as_bytes()))
}

fn base_metadata(spec: &CameraSpec) -> CameraMetadata {
    CameraMetadata {
        mode: spec.mode.as_str().to_string(),
        used: false,
        anchor: spec.anchor.as_str().to_string(),
        anchor_tick: None,
        target: spec.target.as_str().to_string(),
        role: None,
        window: None,
        fov: FovMeta {
            start: spec.fov_start,
            end: spec.fov_end,
        },
        distance: spec.distance,
        height: spec.height,
        orbit_deg: spec.orbit_deg,
        yaw_offset_deg: spec.yaw_offset_deg,
        pan_deg: spec.pan_deg,
        easing: spec.easing.as_str().to_string(),
        speed: spec.speed,
        push_in: spec.push_in,
        take: "pov".to_string(),
        fallback: false,
        geometry_used: false,
        plan_hash: String::new(),
        warnings: Vec::new(),
        phases: None,
    }
}

fn fallback_plan(
    spec: &CameraSpec,
    anchor_tick: Option<u32>,
    window: Option<(u32, u32)>,
    role: Option<&str>,
    geometry_used: bool,
    mut warnings: Vec<String>,
    reason: String,
) -> CameraPlan {
    warnings.push(reason);
    let mut metadata = base_metadata(spec);
    metadata.used = false;
    metadata.anchor_tick = anchor_tick;
    metadata.role = role.map(str::to_string);
    metadata.window = window.map(|(start_tick, end_tick)| CameraWindow {
        start_tick,
        end_tick,
    });
    metadata.take = "pov".to_string();
    metadata.fallback = true;
    metadata.geometry_used = geometry_used;
    metadata.warnings = warnings.clone();
    metadata.plan_hash = plan_hash_string(spec, anchor_tick, window, role, None, &warnings);
    CameraPlan {
        metadata,
        insert: None,
        warnings,
    }
}

type V3 = [f64; 3];

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn normalize_angle(deg: f64) -> f64 {
    let mut d = (deg + 180.0) % 360.0;
    if d < 0.0 {
        d += 360.0;
    }
    d - 180.0
}

fn sample_at(track: &PlayerTrack, tick: f64) -> Option<Sample> {
    let first = track.samples.first()?;
    let last = track.samples.last()?;
    if tick <= first.tick as f64 {
        return Some(first.clone());
    }
    if tick >= last.tick as f64 {
        return Some(last.clone());
    }
    let idx = track.samples.partition_point(|s| (s.tick as f64) <= tick);
    if idx == 0 || idx >= track.samples.len() {
        return None;
    }
    let a = &track.samples[idx - 1];
    let b = &track.samples[idx];
    let span = (b.tick - a.tick) as f64;
    let t = if span > 0.0 {
        ((tick - a.tick as f64) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dyaw = ((b.yaw - a.yaw + 540.0) % 360.0) - 180.0;
    Some(Sample {
        tick: if t < 0.5 { a.tick } else { b.tick },
        x: lerp(a.x, b.x, t),
        y: lerp(a.y, b.y, t),
        z: lerp(a.z, b.z, t),
        yaw: normalize_angle(a.yaw + dyaw * t),
        pitch: lerp(a.pitch, b.pitch, t),
        alive: if t < 0.5 { a.alive } else { b.alive },
        duck: lerp(a.duck, b.duck, t).clamp(0.0, 1.0),
    })
}

enum FocusSource<'a> {
    Player {
        track: &'a PlayerTrack,
        role: Role,
    },
    World {
        victim: Option<&'a PlayerTrack>,
        killer: Option<&'a PlayerTrack>,
    },
}

impl FocusSource<'_> {
    fn base_focus(&self, tick: f64) -> Option<(V3, V3)> {
        match self {
            FocusSource::Player { track, role } => {
                let s = sample_at(track, tick)?;
                let base = [s.x, s.y, s.z];
                let z_off = match role {
                    Role::Victim => CHEST_HEIGHT,
                    Role::Pov | Role::Killer => EYE_HEIGHT - DUCK_EYE_DROP * s.duck,
                };
                Some((base, [base[0], base[1], base[2] + z_off]))
            }
            FocusSource::World { victim, killer } => {
                let mut sum = [0.0; 3];
                let mut count = 0.0;
                for track in [victim, killer].into_iter().flatten() {
                    if let Some(s) = sample_at(track, tick) {
                        sum[0] += s.x;
                        sum[1] += s.y;
                        sum[2] += s.z;
                        count += 1.0;
                    }
                }
                if count == 0.0 {
                    return None;
                }
                let base = [sum[0] / count, sum[1] / count, sum[2] / count];
                Some((base, [base[0], base[1], base[2] + CHEST_HEIGHT]))
            }
        }
    }

    fn coverage_gap(&self, start: u32, end: u32, tickrate: u32) -> Option<String> {
        let tolerance = ((tickrate.max(1) as f64) * 0.1).round().max(2.0) as u32;
        let check = |track: &PlayerTrack, label: &str| -> Option<String> {
            let first = track.samples.first()?.tick;
            let last = track.samples.last()?.tick;
            if first > start.saturating_add(tolerance) || last.saturating_add(tolerance) < end {
                Some(format!(
                    "{label} track samples cover [{first}, {last}] but the camera window is [{start}, {end}]"
                ))
            } else {
                None
            }
        };
        match self {
            FocusSource::Player { track, role } => {
                let label = match role {
                    Role::Victim => "victim",
                    Role::Killer => "killer",
                    Role::Pov => "pov",
                };
                check(track, label)
            }
            FocusSource::World { victim, killer } => victim
                .and_then(|t| check(t, "victim"))
                .or_else(|| killer.and_then(|t| check(t, "killer"))),
        }
    }

    fn yaw_at(&self, tick: f64) -> Option<f64> {
        match self {
            FocusSource::Player { track, .. } => sample_at(track, tick).map(|s| s.yaw),
            FocusSource::World { victim, killer } => {
                if let (Some(v), Some(k)) = (
                    victim.and_then(|t| sample_at(t, tick)),
                    killer.and_then(|t| sample_at(t, tick)),
                ) {
                    Some((k.y - v.y).atan2(k.x - v.x).to_degrees())
                } else {
                    Some(0.0)
                }
            }
        }
    }
}

fn find_track<'a>(
    anchors: &'a CameraAnchors,
    role: Role,
    preferred_steamid: Option<&str>,
    preferred_slot: Option<u8>,
) -> Option<&'a PlayerTrack> {
    let matching: Vec<&PlayerTrack> = anchors.players.iter().filter(|p| p.role == role).collect();
    if let Some(id) = preferred_steamid.map(str::trim).filter(|s| !s.is_empty())
        && let Some(track) = matching.iter().copied().find(|p| {
            p.steamid
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(id))
        })
    {
        return Some(track);
    }
    if let Some(slot) = preferred_slot.filter(|s| (1..=64).contains(s))
        && let Some(track) = matching.iter().copied().find(|p| p.slot == Some(slot))
    {
        return Some(track);
    }
    matching.first().copied()
}

fn resolve_focus<'a>(
    spec: &CameraSpec,
    anchors: &'a CameraAnchors,
    ctx: &CameraCtx<'_>,
) -> Result<(&'static str, FocusSource<'a>), String> {
    match spec.target {
        TargetKind::Victim => {
            let track = find_track(
                anchors,
                Role::Victim,
                anchors.anchor.victim_steamid.as_deref(),
                anchors.anchor.victim_slot,
            )
            .ok_or_else(|| {
                "camera target role \"victim\" is missing from cameraAnchors.players".to_string()
            })?;
            Ok((
                "victim",
                FocusSource::Player {
                    track,
                    role: Role::Victim,
                },
            ))
        }
        TargetKind::Killer => {
            let track = find_track(
                anchors,
                Role::Killer,
                anchors.anchor.attacker_steamid.as_deref(),
                anchors.anchor.attacker_slot,
            )
            .ok_or_else(|| {
                "camera target role \"killer\" is missing from cameraAnchors.players".to_string()
            })?;
            Ok((
                "killer",
                FocusSource::Player {
                    track,
                    role: Role::Killer,
                },
            ))
        }
        TargetKind::PovPlayer => {
            let track =
                find_track(anchors, Role::Pov, ctx.pov_steamid, ctx.pov_slot).ok_or_else(|| {
                    "camera target role \"pov\" is missing from cameraAnchors.players".to_string()
                })?;
            Ok((
                "pov",
                FocusSource::Player {
                    track,
                    role: Role::Pov,
                },
            ))
        }
        TargetKind::World => {
            if spec.mode == CameraMode::Chase {
                let track = find_track(
                    anchors,
                    Role::Killer,
                    anchors.anchor.attacker_steamid.as_deref(),
                    anchors.anchor.attacker_slot,
                )
                .ok_or_else(|| {
                    "camera chase needs a \"killer\" track (target world); falling back to POV"
                        .to_string()
                })?;
                return Ok((
                    "killer",
                    FocusSource::Player {
                        track,
                        role: Role::Killer,
                    },
                ));
            }
            let victim = find_track(
                anchors,
                Role::Victim,
                anchors.anchor.victim_steamid.as_deref(),
                anchors.anchor.victim_slot,
            );
            let killer = find_track(
                anchors,
                Role::Killer,
                anchors.anchor.attacker_steamid.as_deref(),
                anchors.anchor.attacker_slot,
            );
            if victim.is_none() && killer.is_none() {
                return Err(
                    "camera world target needs victim or killer player tracks in cameraAnchors.players"
                        .to_string(),
                );
            }
            Ok(("world", FocusSource::World { victim, killer }))
        }
    }
}

fn death_tick(track: &PlayerTrack, from: u32) -> Option<u32> {
    for pair in track.samples.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.tick >= from && a.alive && !b.alive {
            return Some(b.tick);
        }
    }
    None
}

fn resolve_anchor_tick(
    spec: &CameraSpec,
    anchors: &CameraAnchors,
    focus: &FocusSource<'_>,
    ctx: &CameraCtx<'_>,
) -> Result<u32, String> {
    let kill_tick = anchors.anchor.kill_tick.or(ctx.last_kill_tick);
    match spec.anchor {
        AnchorKind::LastKill | AnchorKind::VictimDeath => kill_tick
            .ok_or_else(|| "camera anchor needs anchor.killTick (or clip killTicks)".to_string()),
        AnchorKind::TargetDeath => match focus {
            FocusSource::Player { track, role } => match role {
                Role::Victim => {
                    if let Some(tick) = kill_tick {
                        Ok(tick)
                    } else {
                        let from = anchors.anchor.kill_tick.or(ctx.last_kill_tick).unwrap_or(0);
                        death_tick(track, from).ok_or_else(|| {
                            "camera target-death anchor found no killTick and no alive->dead transition for the victim track".to_string()
                        })
                    }
                }
                Role::Killer | Role::Pov => {
                    let from = anchors.anchor.kill_tick.or(ctx.last_kill_tick).unwrap_or(0);
                    death_tick(track, from).ok_or_else(|| {
                        "camera target-death anchor found no death sample for the target track"
                            .to_string()
                    })
                }
            },
            FocusSource::World { .. } => {
                Err("camera target-death anchor needs a player target, not world".to_string())
            }
        },
        AnchorKind::ClipEnd => Ok(ctx.clip_end),
        AnchorKind::RoundEnd => anchors
            .round
            .as_ref()
            .map(|r| r.end_tick)
            .ok_or_else(|| "camera round-end anchor needs round.endTick in cameraAnchors".to_string()),
        AnchorKind::Respawn => anchors
            .round
            .as_ref()
            .and_then(|r| r.next_start_tick)
            .ok_or_else(|| {
                "camera respawn anchor needs round.nextStartTick (last round or missing round facts)"
                    .to_string()
            }),
    }
}

fn look_at(cam: V3, focus: V3) -> (f64, f64) {
    let dx = focus[0] - cam[0];
    let dy = focus[1] - cam[1];
    let dz = focus[2] - cam[2];
    let yaw = dy.atan2(dx).to_degrees();
    let pitch = (-dz).atan2((dx * dx + dy * dy).sqrt()).to_degrees();
    (yaw, pitch)
}

fn build_camera_xml(
    spec: &CameraSpec,
    focus: &FocusSource<'_>,
    start: u32,
    end: u32,
    tickrate: u32,
    step_ticks: u32,
    game_time_offset: f64,
) -> Result<String, String> {
    let tr = tickrate.max(1) as f64;
    let start_f = start as f64;
    let (start_base, static_focus) = focus
        .base_focus(start_f)
        .ok_or_else(|| "camera target has no track samples for the camera window".to_string())?;
    let start_yaw = focus.yaw_at(start_f).unwrap_or(0.0);
    let static_cam = {
        let angle = (start_yaw + spec.yaw_offset_deg).to_radians();
        [
            start_base[0] + spec.distance * angle.cos(),
            start_base[1] + spec.distance * angle.sin(),
            start_base[2] + spec.height,
        ]
    };
    let mut ticks = Vec::new();
    let step = step_ticks.max(1);
    let mut tick = start;
    while tick < end {
        ticks.push(tick);
        let next = tick.saturating_add(step);
        if next <= tick {
            break;
        }
        tick = next;
    }
    if ticks.last().copied() != Some(end) {
        ticks.push(end);
    }
    let mut body = String::new();
    let clean = |v: f64| if v.abs() < 0.0005 { 0.0 } else { v };
    for tick in ticks {
        let tick_f = tick as f64;
        let progress = if end > start {
            ((tick - start) as f64) / ((end - start) as f64)
        } else {
            0.0
        };
        let e = spec.easing.apply(progress);
        let (base, focus_pt) = focus.base_focus(tick_f).ok_or_else(|| {
            "camera target track has no usable sample during the camera window".to_string()
        })?;
        let push = 1.0 + (spec.push_in - 1.0) * e;
        let (cam, yaw, pitch) = match spec.mode {
            CameraMode::Orbit => {
                let angle = (start_yaw + spec.yaw_offset_deg + spec.orbit_deg * e).to_radians();
                let r = spec.distance * push;
                let cam = [
                    base[0] + r * angle.cos(),
                    base[1] + r * angle.sin(),
                    base[2] + spec.height,
                ];
                let (yaw, pitch) = look_at(cam, focus_pt);
                (cam, yaw, pitch)
            }
            CameraMode::Zoom => {
                let angle = (start_yaw + spec.yaw_offset_deg).to_radians();
                let r = spec.distance * push;
                let cam = [
                    base[0] + r * angle.cos(),
                    base[1] + r * angle.sin(),
                    base[2] + spec.height,
                ];
                let (yaw, pitch) = look_at(cam, focus_pt);
                (cam, yaw, pitch)
            }
            CameraMode::Pan => {
                let angle = (start_yaw + spec.yaw_offset_deg).to_radians();
                let r = spec.distance * push;
                let cam = [
                    base[0] + r * angle.cos(),
                    base[1] + r * angle.sin(),
                    base[2] + spec.height,
                ];
                let (base_yaw, pitch) = look_at(cam, focus_pt);
                let yaw = normalize_angle(base_yaw + (e - 0.5) * spec.pan_deg);
                (cam, yaw, pitch)
            }
            CameraMode::Static => {
                let (yaw, pitch) = look_at(static_cam, static_focus);
                (static_cam, yaw, pitch)
            }
            CameraMode::Chase => {
                let angle = (start_yaw + 180.0 + spec.yaw_offset_deg).to_radians();
                let r = spec.distance * push;
                let cam = [
                    base[0] + r * angle.cos(),
                    base[1] + r * angle.sin(),
                    base[2] + spec.height,
                ];
                let (yaw, pitch) = look_at(cam, focus_pt);
                (cam, yaw, pitch)
            }
        };
        let fov = spec.fov_start + (spec.fov_end - spec.fov_start) * e;
        let time = game_time_offset + tick_f / tr;
        body.push_str(&format!(
            "<p t=\"{:.5}\" x=\"{:.2}\" y=\"{:.2}\" z=\"{:.2}\" fov=\"{:.2}\" rx=\"0\" ry=\"{:.3}\" rz=\"{:.3}\"/>\n",
            clean(time),
            clean(cam[0]),
            clean(cam[1]),
            clean(cam[2]),
            clean(fov),
            clean(pitch),
            clean(normalize_angle(yaw)),
        ));
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<campath>\n<points>\n{body}</points>\n</campath>\n"
    ))
}

/// Deterministic planner for one clip's camera phase. Returns optional insert data plus per-clip
/// metadata/warnings; never panics or fails the run.
pub fn plan_clip_camera(
    spec: &CameraSpec,
    anchors_raw: Option<&Value>,
    ctx: &CameraCtx<'_>,
) -> CameraPlan {
    let Some(raw) = anchors_raw else {
        return fallback_plan(
            spec,
            None,
            None,
            None,
            false,
            Vec::new(),
            "camera anchors missing (clip.cameraAnchors); falling back to POV".to_string(),
        );
    };
    let anchors = match parse_camera_anchors(raw) {
        Ok(a) => a,
        Err(e) => {
            return fallback_plan(
                spec,
                None,
                None,
                None,
                false,
                Vec::new(),
                format!("invalid camera anchors ({e}); falling back to POV"),
            );
        }
    };
    let Some(game_time_offset) = anchors.game_time_offset else {
        return fallback_plan(
            spec,
            None,
            None,
            None,
            false,
            Vec::new(),
            "cameraAnchors.gameTimeOffset is missing/null (game_time unavailable); falling back to POV"
                .to_string(),
        );
    };
    let (geometry_used, geometry_warning) = probe_geometry_path(anchors.geometry_path.as_deref());
    let mut warnings = Vec::new();
    if let Some(w) = geometry_warning {
        warnings.push(w);
    }
    let (role_label, focus) = match resolve_focus(spec, &anchors, ctx) {
        Ok(v) => v,
        Err(e) => {
            return fallback_plan(
                spec,
                None,
                None,
                None,
                geometry_used,
                warnings,
                format!("camera {e}; falling back to POV"),
            );
        }
    };
    let anchor_tick = match resolve_anchor_tick(spec, &anchors, &focus, ctx) {
        Ok(t) => t,
        Err(e) => {
            return fallback_plan(
                spec,
                None,
                None,
                Some(role_label),
                geometry_used,
                warnings,
                format!("camera {e}; falling back to POV"),
            );
        }
    };
    let tickrate = ctx.tickrate.max(1);
    let tr = tickrate as f64;
    let delay_ticks = (spec.start_delay_sec * tr).round().max(0.0) as u32;
    let duration_ticks = (spec.duration_sec * tr).round().max(1.0) as u32;
    let start = anchor_tick.saturating_add(delay_ticks);
    let mut end = start.saturating_add(duration_ticks);
    if let Some(next) = anchors.round.as_ref().and_then(|r| r.next_start_tick)
        && (next > start || spec.anchor != AnchorKind::Respawn)
    {
        end = end.min(next.saturating_sub(8));
    }
    if matches!(
        spec.anchor,
        AnchorKind::LastKill | AnchorKind::VictimDeath | AnchorKind::TargetDeath
    ) {
        end = end.min(ctx.clip_end);
    }
    let window = Some((start, end));
    if end <= start {
        return fallback_plan(
            spec,
            Some(anchor_tick),
            window,
            Some(role_label),
            geometry_used,
            warnings,
            format!(
                "camera window is empty after round/clip clamp (start {start}, end {end}); falling back to POV"
            ),
        );
    }
    let window_secs = (end - start) as f64 / tr;
    if window_secs + 1e-9 < MIN_WINDOW_SECS {
        return fallback_plan(
            spec,
            Some(anchor_tick),
            window,
            Some(role_label),
            geometry_used,
            warnings,
            format!(
                "camera window is too short after round/clip clamp ({window_secs:.2}s < {MIN_WINDOW_SECS:.2}s); falling back to POV"
            ),
        );
    }
    if let Some(gap) = focus.coverage_gap(start, end, tickrate) {
        return fallback_plan(
            spec,
            Some(anchor_tick),
            window,
            Some(role_label),
            geometry_used,
            warnings,
            format!("camera samples do not cover the camera window ({gap}); falling back to POV"),
        );
    }
    let xml = match build_camera_xml(
        spec,
        &focus,
        start,
        end,
        tickrate,
        anchors.step_ticks,
        game_time_offset,
    ) {
        Ok(xml) => xml,
        Err(e) => {
            return fallback_plan(
                spec,
                Some(anchor_tick),
                window,
                Some(role_label),
                geometry_used,
                warnings,
                format!("camera path planning failed ({e}); falling back to POV"),
            );
        }
    };
    let mut metadata = base_metadata(spec);
    metadata.used = true;
    metadata.anchor_tick = Some(anchor_tick);
    metadata.role = Some(role_label.to_string());
    metadata.window = Some(CameraWindow {
        start_tick: start,
        end_tick: end,
    });
    metadata.take = "insert".to_string();
    metadata.fallback = false;
    metadata.geometry_used = geometry_used;
    metadata.warnings = warnings.clone();
    metadata.plan_hash = plan_hash_string(
        spec,
        Some(anchor_tick),
        Some((start, end)),
        Some(role_label),
        Some(&xml),
        &warnings,
    );
    CameraPlan {
        metadata,
        insert: Some(PlannedInsert {
            kill: anchor_tick,
            from: start,
            to: end,
            xml,
            speed: spec.speed,
        }),
        warnings,
    }
}

/// Result of planning one clip's camera (single legacy phase or bounded multi-phase list).
#[derive(Debug, Clone)]
pub struct CameraBatchPlan {
    pub metadata: CameraMetadata,
    pub inserts: Vec<PlannedInsert>,
    pub warnings: Vec<String>,
}

/// Deterministic planner for legacy single-phase and bounded multi-phase camera specs.
/// Phases are planned independently; failed phases fail soft per phase, overlapping phase windows
/// are skipped with a warning, and accepted inserts are emitted in kill order for core splicing.
pub fn plan_clip_camera_batch(
    parsed: &CameraPlanSpec,
    anchors_raw: Option<&Value>,
    ctx: &CameraCtx<'_>,
) -> CameraBatchPlan {
    if !parsed.explicit_phases && parsed.phases.len() == 1 {
        let plan = plan_clip_camera(&parsed.phases[0], anchors_raw, ctx);
        let mut warnings = parsed.warnings.clone();
        warnings.extend(plan.warnings.iter().cloned());
        let mut metadata = plan.metadata;
        metadata.warnings = warnings.clone();
        return CameraBatchPlan {
            metadata,
            inserts: plan.insert.into_iter().collect(),
            warnings,
        };
    }
    if parsed.phases.is_empty() {
        let spec = CameraSpec::default();
        let mut metadata = base_metadata(&spec);
        let mut warnings = parsed.warnings.clone();
        warnings.push("camera phases list is empty; falling back to POV".to_string());
        metadata.fallback = true;
        metadata.take = "pov".to_string();
        metadata.warnings = warnings.clone();
        metadata.plan_hash = plan_hash_string(&spec, None, None, None, None, &warnings);
        return CameraBatchPlan {
            metadata,
            inserts: Vec::new(),
            warnings,
        };
    }
    let n = parsed.phases.len();
    let mut phase_plans: Vec<CameraPlan> = Vec::with_capacity(n);
    let mut phase_warnings_all: Vec<String> = Vec::new();
    for (idx, spec) in parsed.phases.iter().enumerate() {
        let plan = plan_clip_camera(spec, anchors_raw, ctx);
        let mut meta = plan.metadata;
        let mut prefixed = Vec::with_capacity(plan.warnings.len());
        for warning in &plan.warnings {
            let line = format!("camera phase {}: {warning}", idx + 1);
            prefixed.push(line);
        }
        meta.warnings = prefixed.clone();
        phase_warnings_all.extend(prefixed);
        phase_plans.push(CameraPlan {
            metadata: meta,
            insert: plan.insert,
            warnings: Vec::new(),
        });
    }
    let mut warnings = parsed.warnings.clone();
    warnings.extend(phase_warnings_all);
    let mut accepted: Vec<(usize, PlannedInsert)> = Vec::new();
    for (idx, plan) in phase_plans.iter_mut().enumerate() {
        let Some(insert) = plan.insert.clone() else {
            continue;
        };
        let overlaps = accepted
            .iter()
            .any(|(_, earlier)| insert.from < earlier.to && earlier.from < insert.to);
        if overlaps {
            let msg = format!(
                "camera phase {}: window [{}..{}] overlaps an earlier camera phase window; ignoring phase",
                idx + 1,
                insert.from,
                insert.to
            );
            warnings.push(msg.clone());
            plan.metadata.used = false;
            plan.metadata.fallback = true;
            plan.metadata.take = "pov".to_string();
            plan.metadata.warnings.push(msg);
            plan.insert = None;
        } else {
            accepted.push((idx, insert));
        }
    }
    accepted.sort_by_key(|(idx, ins)| (ins.kill, ins.from, ins.to, *idx));
    let inserts: Vec<PlannedInsert> = accepted.into_iter().map(|(_, ins)| ins).collect();
    let used = !inserts.is_empty();
    let rep_idx = phase_plans
        .iter()
        .position(|plan| plan.metadata.used)
        .unwrap_or(0);
    let mut metadata = phase_plans[rep_idx].metadata.clone();
    metadata.used = used;
    metadata.fallback = !used;
    metadata.take = if used {
        "insert".to_string()
    } else {
        "pov".to_string()
    };
    metadata.warnings = warnings.clone();
    metadata.phases = Some(phase_plans.iter().map(|p| p.metadata.clone()).collect());
    let mut canonical = format!("phases={n};");
    for warning in &parsed.warnings {
        canonical.push_str(&format!("parse={warning};"));
    }
    for plan in &phase_plans {
        canonical.push_str(&plan.metadata.plan_hash);
        canonical.push(';');
        for warning in &plan.metadata.warnings {
            canonical.push_str(&format!("warn={warning};"));
        }
    }
    metadata.plan_hash = format!("{:016x}", fnv1a64(canonical.as_bytes()));
    CameraBatchPlan {
        metadata,
        inserts,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base_anchors() -> Value {
        let mut victim_samples = Vec::new();
        let mut killer_samples = Vec::new();
        let mut pov_samples = Vec::new();
        for i in 0..=1100u32 {
            let tick = 900 + i * 2;
            let x = 0.0 + i as f64 * 2.0;
            victim_samples.push(json!([tick, x, 100.0, 0.0, 45.0, -5.0, tick < 1510, 0.0]));
            killer_samples.push(json!([tick, x - 200.0, 50.0, 0.0, 0.0, 0.0, true, 0.0]));
            pov_samples.push(json!([tick, x - 100.0, 75.0, 0.0, 180.0, 0.0, true, 0.5]));
        }
        json!({
            "version": 1,
            "anchor": {
                "killTick": 1500,
                "attackerSteamid": "76561198000000001",
                "victimSteamid": "76561198000000002",
                "attackerSlot": 2,
                "victimSlot": 5,
                "killIndex": 0
            },
            "round": {
                "startTick": 800,
                "freezeEndTick": 900,
                "endTick": 2000,
                "nextStartTick": 3000
            },
            "gameTimeOffset": 12.5,
            "stepTicks": 2,
            "players": [
                { "steamid": "76561198000000002", "slot": 5, "role": "victim", "samples": victim_samples },
                { "steamid": "76561198000000001", "slot": 2, "role": "killer", "samples": killer_samples },
                { "steamid": "76561198000000003", "slot": 3, "role": "pov", "samples": pov_samples }
            ]
        })
    }

    fn spec_from(value: Value) -> CameraSpec {
        parse_camera(Some(&json!({ "camera": value }))).expect("camera spec")
    }

    fn ctx() -> CameraCtx<'static> {
        CameraCtx {
            clip_start: 1000,
            clip_end: 2200,
            tickrate: 64,
            last_kill_tick: Some(1500),
            pov_steamid: Some("76561198000000003"),
            pov_slot: Some(3),
        }
    }

    #[test]
    fn parser_whitelists_enums_and_strips_unknown_keys() {
        assert!(parse_camera(None).is_none());
        assert!(parse_camera(Some(&json!(null))).is_none());
        assert!(parse_camera(Some(&json!({"effects": {"slowmo": true}}))).is_none());
        assert!(parse_camera(Some(&json!({"camera": "orbit"}))).is_none());
        assert!(parse_camera(Some(&json!({"camera": {"mode": "nope"}}))).is_none());
        let spec = spec_from(json!({
            "mode": " ORBIT ",
            "anchor": " VICTIM-DEATH ",
            "target": " KILLER ",
            "easing": " EASE-IN ",
            "startDelaySec": 0.2,
            "durationSec": 1.5,
            "distance": 100.0,
            "height": 30.0,
            "orbitDeg": -90.0,
            "yawOffsetDeg": 15.0,
            "panDeg": 60.0,
            "fovStart": 80,
            "fovEnd": 50,
            "speed": 0.5,
            "pushIn": 0.8,
            "xml": "<campath/>",
            "commands": ["quit"],
            "unknown": 1
        }));
        assert_eq!(spec.mode, CameraMode::Orbit);
        assert_eq!(spec.anchor, AnchorKind::VictimDeath);
        assert_eq!(spec.target, TargetKind::Killer);
        assert_eq!(spec.easing, Easing::EaseIn);
        assert_eq!(spec.distance, 100.0);
        // raw keys never make it into the generated XML
        let plan = plan_clip_camera(&spec, Some(&base_anchors()), &ctx());
        assert!(plan.metadata.used);
        let xml = plan.insert.expect("insert").xml;
        assert!(!xml.contains("quit"));
        assert!(!xml.contains("campath/>"));
        // effects parsing is separate from camera parsing
        assert!(parse_camera(Some(&json!({"effects": {"camera": {"mode": "orbit"}}}))).is_none());
    }

    #[test]
    fn parser_clamps_numbers_to_plan_bounds() {
        let spec = spec_from(json!({
            "mode": "chase",
            "startDelaySec": 99,
            "durationSec": 0.01,
            "distance": 1,
            "height": -20,
            "orbitDeg": 999,
            "yawOffsetDeg": -999,
            "panDeg": 5,
            "fovStart": 1,
            "fovEnd": 500,
            "speed": 0.01,
            "pushIn": 0.1
        }));
        assert_eq!(spec.start_delay_sec, 1.0);
        assert_eq!(spec.duration_sec, 0.4);
        assert_eq!(spec.distance, 40.0);
        assert_eq!(spec.height, 0.0);
        assert_eq!(spec.orbit_deg, 180.0);
        assert_eq!(spec.yaw_offset_deg, -90.0);
        assert_eq!(spec.pan_deg, 30.0);
        assert_eq!(spec.fov_start, 40.0);
        assert_eq!(spec.fov_end, 110.0);
        assert_eq!(spec.speed, 0.25);
        assert_eq!(spec.push_in, 0.7);
        // chase defaults to killer target
        assert_eq!(spec.target, TargetKind::Killer);
        // invalid types are stripped to defaults, not propagated as strings
        let spec = spec_from(json!({
            "mode": "orbit",
            "distance": "140",
            "height": true,
            "anchor": "nope",
            "target": "nope",
            "easing": "nope"
        }));
        assert_eq!(spec.distance, 140.0);
        assert_eq!(spec.height, 50.0);
        assert_eq!(spec.anchor, AnchorKind::LastKill);
        assert_eq!(spec.target, TargetKind::Victim);
        assert_eq!(spec.easing, Easing::EaseOut);
    }

    #[test]
    fn anchors_parser_accepts_schema_and_tolerates_extra_fields() {
        let mut raw = base_anchors();
        raw["extra"] = json!({"whatever": true});
        raw["players"][0]["extra"] = json!("ignored");
        raw["players"][0]["samples"][0] =
            json!([900, 0.0, 100.0, 0.0, 45.0, -5.0, 1, 2.0, "extra"]);
        let anchors = parse_camera_anchors(&raw).unwrap();
        assert_eq!(anchors.version, 1);
        assert_eq!(anchors.anchor.kill_tick, Some(1500));
        assert_eq!(anchors.anchor.victim_slot, Some(5));
        assert_eq!(anchors.round.as_ref().unwrap().next_start_tick, Some(3000));
        assert_eq!(anchors.game_time_offset, Some(12.5));
        assert_eq!(anchors.step_ticks, 2);
        assert_eq!(anchors.players.len(), 3);
        assert_eq!(anchors.players[0].samples[0].duck, 1.0);
        assert_eq!(anchors.players[0].samples[0].yaw, 45.0);
        assert_eq!(anchors.players[0].samples[0].pitch, -5.0);
        // missing/null nextStartTick (last round) is allowed
        let mut last = base_anchors();
        last["round"]["nextStartTick"] = Value::Null;
        assert_eq!(
            parse_camera_anchors(&last)
                .unwrap()
                .round
                .unwrap()
                .next_start_tick,
            None
        );
    }

    #[test]
    fn anchors_parser_rejects_bad_versions_numbers_and_sample_order() {
        let mut raw = base_anchors();
        raw["version"] = json!(2);
        assert!(parse_camera_anchors(&raw).unwrap_err().contains("version"));
        let mut raw = base_anchors();
        raw["anchor"]["killTick"] = json!("soon");
        assert!(parse_camera_anchors(&raw).is_err());
        let mut raw = base_anchors();
        raw["stepTicks"] = json!(0);
        assert!(
            parse_camera_anchors(&raw)
                .unwrap_err()
                .contains("stepTicks")
        );
        let mut raw = base_anchors();
        raw["gameTimeOffset"] = json!(null);
        assert_eq!(parse_camera_anchors(&raw).unwrap().game_time_offset, None);
        let mut raw = base_anchors();
        raw.as_object_mut().unwrap().remove("gameTimeOffset");
        assert_eq!(parse_camera_anchors(&raw).unwrap().game_time_offset, None);
        let mut raw = base_anchors();
        // duplicate/backwards tick: not monotonic
        raw["players"][0]["samples"][1][0] = json!(900);
        assert!(
            parse_camera_anchors(&raw)
                .unwrap_err()
                .contains("strictly increasing")
        );
        let mut raw = base_anchors();
        raw["players"][0]["samples"][0][1] = json!("x");
        assert!(parse_camera_anchors(&raw).is_err());
        let mut raw = base_anchors();
        raw["players"][0]["role"] = json!("observer");
        assert!(parse_camera_anchors(&raw).unwrap_err().contains("role"));
    }

    #[test]
    fn orbit_plan_is_deterministic_with_bounded_keyframes() {
        let spec = spec_from(json!({
            "mode": "orbit",
            "anchor": "last-kill",
            "target": "victim",
            "startDelaySec": 0.0,
            "durationSec": 1.0,
            "distance": 100.0,
            "height": 50.0,
            "orbitDeg": 90.0,
            "fovStart": 90.0,
            "fovEnd": 70.0,
            "easing": "linear",
            "pushIn": 0.8
        }));
        let a = plan_clip_camera(&spec, Some(&base_anchors()), &ctx());
        let b = plan_clip_camera(&spec, Some(&base_anchors()), &ctx());
        assert!(a.metadata.used && !a.metadata.fallback);
        assert_eq!(a.metadata.plan_hash, b.metadata.plan_hash);
        let ins = a.insert.clone().unwrap();
        assert_eq!(ins, b.insert.unwrap());
        assert_eq!(ins.kill, 1500);
        assert_eq!(ins.from, 1500);
        assert_eq!(ins.to, 1564);
        let win = a.metadata.window.as_ref().unwrap();
        assert_eq!((win.start_tick, win.end_tick), (1500, 1564));
        let xml = &ins.xml;
        assert!(xml.starts_with("<?xml version=\"1.0\""));
        assert!(xml.contains("<campath>\n<points>\n"));
        assert!(xml.ends_with("</points>\n</campath>\n"));
        let points: Vec<&str> = xml.lines().filter(|l| l.starts_with("<p ")).collect();
        // 2-tick cadence from 1500..=1564 -> 33 points
        assert_eq!(points.len(), 33);
        // time uses gameTimeOffset + tick / tickrate
        assert!(points[0].contains("t=\"35.93750\""), "{}", points[0]);
        assert!(points[1].contains("t=\"35.96875\""), "{}", points[1]);
        let val = |line: &str, key: &str| -> f64 {
            let needle = format!(" {key}=\"");
            let start = line.find(&needle).unwrap() + needle.len();
            line[start..start + line[start..].find('"').unwrap()]
                .parse()
                .unwrap()
        };
        // target victim at 1500: x=600, y=100, z=0 chest 46; orbit starts at yaw 45,
        // distance 100, height 50; fov ramps 90 -> 70.
        let first = points[0];
        let target = [600.0, 100.0, 46.0];
        let cam = [val(first, "x"), val(first, "y"), val(first, "z")];
        let horiz = ((cam[0] - target[0]).powi(2) + (cam[1] - target[1]).powi(2)).sqrt();
        assert!((horiz - 100.0).abs() < 0.1, "{horiz}");
        assert!((cam[2] - 50.0).abs() < 0.05);
        assert!((val(first, "fov") - 90.0).abs() < 0.01);
        let last = points[points.len() - 1];
        let cam_last = [val(last, "x"), val(last, "y"), val(last, "z")];
        let target_last = [664.0, 100.0, 46.0];
        let horiz_last = ((cam_last[0] - target_last[0]).powi(2)
            + (cam_last[1] - target_last[1]).powi(2))
        .sqrt();
        assert!((horiz_last - 80.0).abs() < 0.2, "{horiz_last}"); // pushIn 0.8
        assert!((val(last, "fov") - 70.0).abs() < 0.01);
        // planHash changes with parameters
        let mut other = spec.clone();
        other.orbit_deg = 120.0;
        let c = plan_clip_camera(&other, Some(&base_anchors()), &ctx());
        assert_ne!(a.metadata.plan_hash, c.metadata.plan_hash);
    }

    #[test]
    fn pan_zoom_static_and_chase_modes_generate_valid_paths() {
        let anchors = base_anchors();
        let pan = spec_from(json!({
            "mode": "pan", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0, "panDeg": 90.0,
            "fovStart": 90.0, "fovEnd": 90.0, "easing": "linear", "pushIn": 1.0
        }));
        let pan_plan = plan_clip_camera(&pan, Some(&anchors), &ctx());
        let pan_xml = pan_plan.insert.unwrap().xml;
        let pan_pts: Vec<&str> = pan_xml.lines().filter(|l| l.starts_with("<p ")).collect();
        let yaw_val = |line: &str| -> f64 {
            let s = &line[line.find(" rz=\"").unwrap() + 5..];
            s[..s.find('"').unwrap()].parse().unwrap()
        };
        assert_eq!(pan_pts.len(), 33);
        assert!((yaw_val(pan_pts[0]) - (yaw_val(pan_pts[pan_pts.len() - 1]) - 90.0)).abs() < 1.0);

        let zoom = spec_from(json!({
            "mode": "zoom", "anchor": "last-kill", "target": "killer",
            "startDelaySec": 0.0, "durationSec": 1.0,
            "fovStart": 90.0, "fovEnd": 50.0, "easing": "linear", "pushIn": 1.0
        }));
        let zoom_xml = plan_clip_camera(&zoom, Some(&anchors), &ctx())
            .insert
            .unwrap()
            .xml;
        let zoom_pts: Vec<&str> = zoom_xml.lines().filter(|l| l.starts_with("<p ")).collect();
        assert_eq!(zoom_pts.len(), 33);
        let fov_val = |line: &str| -> f64 {
            let s = &line[line.find(" fov=\"").unwrap() + 6..];
            s[..s.find('"').unwrap()].parse().unwrap()
        };
        assert!((fov_val(zoom_pts[0]) - 90.0).abs() < 0.01);
        assert!((fov_val(zoom_pts[zoom_pts.len() - 1]) - 50.0).abs() < 0.01);

        let static_spec = spec_from(json!({
            "mode": "static", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
        }));
        let static_xml = plan_clip_camera(&static_spec, Some(&anchors), &ctx())
            .insert
            .unwrap()
            .xml;
        let static_pts: Vec<&str> = static_xml
            .lines()
            .filter(|l| l.starts_with("<p "))
            .collect();
        let coord = |line: &str, key: &str| -> String {
            let needle = format!(" {key}=\"");
            let s = &line[line.find(&needle).unwrap() + needle.len()..];
            s[..s.find('"').unwrap()].to_string()
        };
        let first_xyz = (
            coord(static_pts[0], "x"),
            coord(static_pts[0], "y"),
            coord(static_pts[0], "z"),
        );
        for line in &static_pts {
            assert_eq!(
                (coord(line, "x"), coord(line, "y"), coord(line, "z")),
                first_xyz
            );
        }

        let chase = spec_from(json!({
            "mode": "chase", "anchor": "last-kill", "target": "world",
            "startDelaySec": 0.0, "durationSec": 1.0, "distance": 100.0,
            "height": 30.0, "yawOffsetDeg": 0.0, "pushIn": 1.0
        }));
        let chase_plan = plan_clip_camera(&chase, Some(&anchors), &ctx());
        assert!(chase_plan.metadata.used);
        assert_eq!(chase_plan.metadata.role.as_deref(), Some("killer"));
        let chase_xml = chase_plan.insert.unwrap().xml;
        let chase_pts: Vec<&str> = chase_xml.lines().filter(|l| l.starts_with("<p ")).collect();
        // killer track: x = 600 + 2*i - 200 = 400 at 1500, then moves +2/tick;
        // camera keeps the fixed relative offset (from yaw 0 behind) while following.
        let first = chase_pts[0];
        let last = chase_pts[chase_pts.len() - 1];
        let dx = coord(first, "x").parse::<f64>().unwrap() - 400.0;
        let dy = coord(first, "y").parse::<f64>().unwrap() - 50.0;
        assert!((dx + 100.0).abs() < 0.1 && dy.abs() < 0.1, "{dx} {dy}");
        let target_last_x = 464.0;
        let dx_last = coord(last, "x").parse::<f64>().unwrap() - target_last_x;
        assert!((dx_last + 100.0).abs() < 0.2, "{dx_last}");
    }

    #[test]
    fn anchors_resolve_for_all_anchor_kinds_and_world_target() {
        let anchors = base_anchors();
        for (anchor, target, want_tick) in [
            ("last-kill", "victim", 1500),
            ("victim-death", "victim", 1500),
            ("target-death", "victim", 1500),
            ("clip-end", "victim", 2200),
            ("round-end", "victim", 2000),
            ("respawn", "victim", 3000),
        ] {
            let spec = spec_from(json!({
                "mode": "orbit", "anchor": anchor, "target": target,
                "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
            }));
            let plan = plan_clip_camera(&spec, Some(&anchors), &ctx());
            assert!(plan.metadata.used, "{anchor}: {:?}", plan.warnings);
            assert!(!plan.metadata.fallback);
            assert_eq!(plan.metadata.anchor_tick, Some(want_tick), "{anchor}");
            let ins = plan.insert.unwrap();
            assert_eq!(ins.kill, want_tick);
            // respawn extends past the clip end; other post-clip anchors too
            assert!(ins.to > ins.from);
        }
        let world = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "world",
            "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
        }));
        let world_plan = plan_clip_camera(&world, Some(&anchors), &ctx());
        assert!(world_plan.metadata.used, "{:?}", world_plan.warnings);
        assert_eq!(world_plan.metadata.role.as_deref(), Some("world"));
        // target-death on a killer track uses the track's alive transition
        let mut with_death = base_anchors();
        for i in 0..=1100u32 {
            let tick = 900 + i * 2;
            let alive = !(tick >= 1600);
            if let Some(arr) = with_death["players"][1]["samples"][i as usize].as_array_mut() {
                arr[6] = json!(alive);
            }
        }
        let td = spec_from(json!({
            "mode": "orbit", "anchor": "target-death", "target": "killer",
            "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
        }));
        let td_plan = plan_clip_camera(&td, Some(&with_death), &ctx());
        assert!(td_plan.metadata.used, "{:?}", td_plan.warnings);
        assert_eq!(td_plan.metadata.anchor_tick, Some(1600));
    }

    #[test]
    fn missing_or_short_camera_data_falls_back_softly_with_warnings() {
        let spec = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "victim"
        }));
        // missing anchors entirely
        let no_anchors = plan_clip_camera(&spec, None, &ctx());
        assert!(!no_anchors.metadata.used);
        assert!(no_anchors.metadata.fallback);
        assert_eq!(no_anchors.metadata.take, "pov");
        assert!(no_anchors.insert.is_none());
        assert!(
            no_anchors
                .warnings
                .iter()
                .any(|w| w.contains("falling back to POV"))
        );
        // malformed anchors
        let bad = plan_clip_camera(&spec, Some(&json!({"version": 99})), &ctx());
        assert!(bad.metadata.fallback);
        assert!(
            bad.warnings
                .iter()
                .any(|w| w.contains("invalid camera anchors"))
        );
        // missing required target role
        let mut no_victim = base_anchors();
        no_victim["players"].as_array_mut().unwrap().remove(0);
        let missing_role = plan_clip_camera(&spec, Some(&no_victim), &ctx());
        assert!(missing_role.metadata.fallback);
        assert!(missing_role.warnings.iter().any(|w| w.contains("missing")));
        // last round has no respawn anchor
        let mut last_round = base_anchors();
        last_round["round"]["nextStartTick"] = Value::Null;
        let respawn = spec_from(json!({
            "mode": "orbit", "anchor": "respawn", "target": "victim"
        }));
        let no_respawn = plan_clip_camera(&respawn, Some(&last_round), &ctx());
        assert!(no_respawn.metadata.fallback);
        assert!(no_respawn.warnings.iter().any(|w| w.contains("respawn")));
        // clipped window shorter than 0.35 s
        let short = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0
        }));
        let short_ctx = CameraCtx {
            clip_start: 1000,
            clip_end: 1515,
            tickrate: 64,
            last_kill_tick: Some(1500),
            pov_steamid: None,
            pov_slot: None,
        };
        let short_plan = plan_clip_camera(&short, Some(&base_anchors()), &short_ctx);
        assert!(short_plan.metadata.fallback);
        assert!(short_plan.insert.is_none());
        assert!(short_plan.warnings.iter().any(|w| w.contains("too short")));
        // post-zoom was deferred and is not an accepted camera mode (unknown => POV-only parity)
        assert!(parse_camera(Some(&json!({ "camera": { "mode": "post-zoom" } }))).is_none());
    }

    #[test]
    fn missing_or_null_game_time_offset_fails_soft_to_pov() {
        let spec = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0
        }));
        for mutate in [None, Some(Value::Null)] {
            let mut raw = base_anchors();
            match mutate {
                None => {
                    raw.as_object_mut().unwrap().remove("gameTimeOffset");
                }
                Some(v) => raw["gameTimeOffset"] = v,
            }
            let plan = plan_clip_camera(&spec, Some(&raw), &ctx());
            assert!(
                !plan.metadata.used,
                "must not plan timed campath without offset"
            );
            assert!(plan.metadata.fallback);
            assert_eq!(plan.metadata.take, "pov");
            assert!(plan.insert.is_none());
            assert!(
                plan.warnings
                    .iter()
                    .any(|w| w.contains("gameTimeOffset") && w.contains("falling back to POV")),
                "{:?}",
                plan.warnings
            );
        }
    }

    #[test]
    fn target_death_victim_uses_track_death_when_kill_tick_is_absent() {
        let mut raw = base_anchors();
        raw["anchor"]["killTick"] = Value::Null;
        let mut ctx = ctx();
        ctx.last_kill_tick = None;
        let spec = spec_from(json!({
            "mode": "orbit", "anchor": "target-death", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
        }));
        let plan = plan_clip_camera(&spec, Some(&raw), &ctx);
        assert!(plan.metadata.used, "{:?}", plan.warnings);
        // base_anchors victim samples switch alive at 1508(true) -> 1510(false)
        assert_eq!(plan.metadata.anchor_tick, Some(1510));
        assert!(plan.insert.is_some());

        // no kill tick and no alive->dead transition: fail soft to POV with a warning
        let mut alive_only = raw.clone();
        for sample in alive_only["players"][0]["samples"].as_array_mut().unwrap() {
            sample[6] = json!(true);
        }
        let plan = plan_clip_camera(&spec, Some(&alive_only), &ctx);
        assert!(plan.metadata.fallback);
        assert!(plan.insert.is_none());
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("target-death") && w.contains("victim")),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn camera_track_samples_must_cover_window_or_fall_back_to_pov() {
        let spec = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
        }));
        let mut raw = base_anchors();
        // victim track ends at tick 1400, before the 1500..1564 camera window
        let kept: Vec<Value> = raw["players"][0]["samples"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s[0].as_u64().unwrap() <= 1400)
            .cloned()
            .collect();
        raw["players"][0]["samples"] = Value::Array(kept);
        let plan = plan_clip_camera(&spec, Some(&raw), &ctx());
        assert!(!plan.metadata.used);
        assert!(plan.metadata.fallback);
        assert_eq!(plan.metadata.take, "pov");
        assert!(plan.insert.is_none());
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("do not cover the camera window")),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn geometry_path_is_probed_read_only_with_warning_never_fetches() {
        let spec = spec_from(json!({
            "mode": "orbit", "anchor": "last-kill", "target": "victim",
            "startDelaySec": 0.0, "durationSec": 1.0
        }));
        let mut raw = base_anchors();
        raw["geometryPath"] = json!("/definitely/not/a/real/awmh.mesh");
        let plan = plan_clip_camera(&spec, Some(&raw), &ctx());
        assert!(plan.metadata.used);
        assert!(!plan.metadata.geometry_used);
        assert!(plan.warnings.iter().any(|w| w.contains("geometryPath")));

        let dir = std::env::temp_dir().join(format!("fl_camera_geo_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("de_dust2.mesh");
        std::fs::write(&path, b"mesh-stub").unwrap();
        raw["geometryPath"] = json!(path.to_string_lossy().to_string());
        let plan = plan_clip_camera(&spec, Some(&raw), &ctx());
        assert!(plan.metadata.used);
        assert!(plan.metadata.geometry_used);
        assert!(!plan.warnings.iter().any(|w| w.contains("geometryPath")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn camera_phases_parser_bounds_skips_and_warns() {
        // explicit phases: parsed with the same bounded bag rules, capped at 3 with warnings
        let parsed = parse_camera_phases(Some(&json!({
            "camera": {
                "mode": "static",
                "phases": [
                    { "mode": "orbit", "anchor": "last-kill", "target": "victim", "speed": 0.7, "xml": "<raw/>", "commands": ["quit"] },
                    { "mode": "static", "anchor": "clip-end", "target": "world" },
                    { "mode": "zoom", "anchor": "victim-death", "target": "killer" },
                    { "mode": "pan", "anchor": "last-kill" }
                ]
            }
        })))
        .expect("phases");
        assert!(parsed.explicit_phases);
        assert_eq!(parsed.phases.len(), 3);
        assert_eq!(parsed.phases[0].mode, CameraMode::Orbit);
        assert_eq!(parsed.phases[0].speed, 0.7);
        assert_eq!(parsed.phases[1].anchor, AnchorKind::ClipEnd);
        assert_eq!(parsed.phases[2].mode, CameraMode::Zoom);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.contains("at most 3 phases")),
            "{:?}",
            parsed.warnings
        );

        // invalid entries are skipped deterministically with per-entry warnings
        let parsed = parse_camera_phases(Some(&json!({
            "camera": { "phases": [
                { "mode": "orbit" },
                { "mode": "nope" },
                "bad"
            ] }
        })))
        .expect("valid phases");
        assert_eq!(parsed.phases.len(), 1);
        assert_eq!(parsed.phases[0].mode, CameraMode::Orbit);
        assert!(parsed.warnings.iter().any(|w| w.contains("phase 2")));
        assert!(parsed.warnings.iter().any(|w| w.contains("phase 3")));

        // empty/malformed phases fall back to the single top-level bag with a warning
        let parsed = parse_camera_phases(Some(&json!({
            "camera": { "mode": "orbit", "phases": [] }
        })))
        .expect("single fallback");
        assert!(!parsed.explicit_phases);
        assert_eq!(parsed.phases.len(), 1);
        assert_eq!(parsed.phases[0].mode, CameraMode::Orbit);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.contains("single camera bag"))
        );
        assert!(parse_camera_phases(Some(&json!({"camera": {"phases": []}}))).is_none());
        assert!(
            parse_camera_phases(Some(&json!({
                "camera": { "phases": [{ "mode": "nope" }] }
            })))
            .is_none()
        );
        // legacy single bag keeps explicit_phases false and no warnings
        let parsed = parse_camera_phases(Some(&json!({"camera": {"mode": "chase"}}))).unwrap();
        assert!(!parsed.explicit_phases);
        assert!(parsed.warnings.is_empty());
        assert_eq!(parsed.phases[0].target, TargetKind::Killer);
    }

    #[test]
    fn multi_phase_plan_is_deterministic_and_sorted_by_kill() {
        let parsed = parse_camera_phases(Some(&json!({
            "camera": { "phases": [
                {
                    "mode": "static", "anchor": "clip-end", "target": "victim",
                    "startDelaySec": 0.0, "durationSec": 0.5, "speed": 0.25
                },
                {
                    "mode": "orbit", "anchor": "last-kill", "target": "victim",
                    "startDelaySec": 0.0, "durationSec": 0.5, "speed": 0.7
                }
            ] }
        })))
        .unwrap();
        let a = plan_clip_camera_batch(&parsed, Some(&base_anchors()), &ctx());
        let b = plan_clip_camera_batch(&parsed, Some(&base_anchors()), &ctx());
        assert!(a.metadata.used);
        assert!(!a.metadata.fallback);
        assert_eq!(a.metadata.take, "insert");
        assert_eq!(a.metadata.plan_hash, b.metadata.plan_hash);
        assert_eq!(a.metadata.plan_hash.len(), 16);
        assert_eq!(a.inserts, b.inserts);
        // inserts are emitted in deterministic kill order even though phase 1 is clip-end (2200)
        assert_eq!(a.inserts.len(), 2);
        assert_eq!(a.inserts[0].kill, 1500);
        assert_eq!(a.inserts[0].speed, 0.7);
        assert_eq!(a.inserts[1].kill, 2200);
        assert_eq!(a.inserts[1].speed, 0.25);
        assert_ne!(a.inserts[0].xml, a.inserts[1].xml);
        let phases = a.metadata.phases.as_ref().expect("phases metadata");
        assert_eq!(phases.len(), 2);
        assert!(phases[0].used && phases[1].used);
        assert_eq!(phases[0].mode, "static");
        assert_eq!(phases[1].mode, "orbit");
        // top-level representative metadata is the first accepted phase in request order
        assert_eq!(a.metadata.mode, "static");
        assert_eq!(a.metadata.anchor_tick, Some(2200));
        let meta = serde_json::to_value(&a.metadata).unwrap();
        assert_eq!(meta["phases"].as_array().unwrap().len(), 2);
        assert_eq!(meta["phases"][0]["mode"], "static");
        assert_eq!(meta["phases"][1]["mode"], "orbit");
        assert_eq!(meta["used"], true);
    }

    #[test]
    fn multi_phase_missing_anchors_and_overlap_fail_soft_with_warnings() {
        let parsed = parse_camera_phases(Some(&json!({
            "camera": { "phases": [
                { "mode": "orbit", "anchor": "last-kill", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 },
                { "mode": "zoom", "anchor": "last-kill", "target": "victim", "startDelaySec": 0.0, "durationSec": 0.5 }
            ] }
        })))
        .unwrap();
        // missing anchors: both phases fall back to POV with phase-prefixed warnings
        let no_anchors = plan_clip_camera_batch(&parsed, None, &ctx());
        assert!(!no_anchors.metadata.used);
        assert!(no_anchors.metadata.fallback);
        assert_eq!(no_anchors.metadata.take, "pov");
        assert!(no_anchors.inserts.is_empty());
        assert_eq!(no_anchors.metadata.phases.as_ref().unwrap().len(), 2);
        assert!(
            no_anchors
                .warnings
                .iter()
                .any(|w| w.contains("camera phase 1:") && w.contains("falling back to POV"))
        );
        assert!(
            no_anchors
                .warnings
                .iter()
                .any(|w| w.contains("camera phase 2:") && w.contains("falling back to POV"))
        );
        assert_eq!(no_anchors.metadata.warnings, no_anchors.warnings);

        // overlapping windows: phase 2 is skipped with a warning, phase 1 remains usable
        let overlap = plan_clip_camera_batch(&parsed, Some(&base_anchors()), &ctx());
        assert!(overlap.metadata.used);
        assert!(!overlap.metadata.fallback);
        assert_eq!(overlap.inserts.len(), 1);
        assert_eq!(overlap.inserts[0].kill, 1500);
        assert_eq!(overlap.inserts[0].speed, CAMERA_SPEED_DEFAULT);
        let phases = overlap.metadata.phases.as_ref().unwrap();
        assert!(phases[0].used);
        assert!(!phases[1].used && phases[1].fallback);
        assert_eq!(phases[1].take, "pov");
        assert!(
            overlap
                .warnings
                .iter()
                .any(|w| w.contains("camera phase 2:") && w.contains("overlaps"))
        );

        // parse warnings from the bounded phase parser surface in plan metadata/warnings
        let capped = parse_camera_phases(Some(&json!({
            "camera": { "phases": [
                { "mode": "orbit", "anchor": "last-kill", "target": "victim" },
                { "mode": "pan", "anchor": "clip-end", "target": "victim" },
                { "mode": "zoom", "anchor": "round-end", "target": "victim" },
                { "mode": "static", "anchor": "respawn", "target": "victim" }
            ] }
        })))
        .unwrap();
        let plan = plan_clip_camera_batch(&capped, Some(&base_anchors()), &ctx());
        assert!(plan.warnings.iter().any(|w| w.contains("at most 3 phases")));
        assert!(
            plan.metadata
                .warnings
                .iter()
                .any(|w| w.contains("at most 3 phases"))
        );
    }

    #[test]
    fn single_phase_batch_keeps_legacy_metadata_and_insert_speed_default() {
        let parsed = parse_camera_phases(Some(&json!({
            "camera": {
                "mode": "orbit", "anchor": "last-kill", "target": "victim",
                "startDelaySec": 0.0, "durationSec": 1.0, "pushIn": 1.0
            }
        })))
        .unwrap();
        let legacy = plan_clip_camera(&parsed.phases[0], Some(&base_anchors()), &ctx());
        let batch = plan_clip_camera_batch(&parsed, Some(&base_anchors()), &ctx());
        assert_eq!(
            serde_json::to_value(&batch.metadata).unwrap(),
            serde_json::to_value(&legacy.metadata).unwrap()
        );
        assert!(
            serde_json::to_value(&batch.metadata)
                .unwrap()
                .get("phases")
                .is_none()
        );
        assert_eq!(batch.inserts, legacy.insert.into_iter().collect::<Vec<_>>());
        assert_eq!(batch.inserts[0].speed, CAMERA_SPEED_DEFAULT);
        assert_eq!(batch.warnings, legacy.warnings);
    }

    #[test]
    fn sample_interpolation_is_bounded_and_wraps_yaw() {
        let track = PlayerTrack {
            steamid: None,
            slot: Some(1),
            role: Role::Pov,
            samples: vec![
                Sample {
                    tick: 0,
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    yaw: 170.0,
                    pitch: 0.0,
                    alive: true,
                    duck: 0.0,
                },
                Sample {
                    tick: 10,
                    x: 10.0,
                    y: 10.0,
                    z: 0.0,
                    yaw: -170.0,
                    pitch: 0.0,
                    alive: true,
                    duck: 1.0,
                },
            ],
        };
        let mid = sample_at(&track, 5.0).unwrap();
        assert!((mid.x - 5.0).abs() < 1e-9 && (mid.duck - 0.5).abs() < 1e-9);
        // shortest arc through 180 degrees
        assert!((mid.yaw.abs() - 180.0).abs() < 1e-6, "{}", mid.yaw);
        assert_eq!(sample_at(&track, -10.0).unwrap().tick, 0);
        assert_eq!(sample_at(&track, 99.0).unwrap().tick, 10);
    }
}
