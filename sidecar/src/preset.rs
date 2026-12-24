//! DemoLab `clip.preset` effects: a small whitelisted bag of declarative look/render toggles.
//! Unknown keys and invalid values are ignored deterministically; no raw HLAE commands ever pass
//! through here. Missing/empty presets resolve to the Slice 1 parity behaviour (`pov-only`).
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresetEffects {
    pub slowmo: Option<bool>,
    pub damage: Option<bool>,
    pub xray: Option<bool>,
    pub hud: Option<String>,
    pub keys: Option<bool>,
    pub cam_victim: Option<bool>,
    pub replay_mark: Option<bool>,
    pub replay_voice: Option<bool>,
    pub voice_tail: Option<bool>,
    pub kill_flash: Option<bool>,
    pub flash_color: Option<String>,
    pub hs_zoom: Option<bool>,
    pub edit_fx: Option<bool>,
    pub voice: Option<String>,
    pub fov: Option<u32>,
    pub potato: Option<bool>,
    pub motion_blur: Option<String>,
    pub viewmodel_fov: Option<u32>,
}

pub const HUD_MODES: [&str; 5] = ["full", "killfeed", "match", "game", "none"];
pub const FLASH_COLORS: [&str; 3] = ["pink", "white", "gold"];
pub const VOICE_MODES: [&str; 4] = ["none", "all", "team", "enemy"];
pub const MOTION_BLUR_MODES: [&str; 3] = ["off", "smooth", "cinematic"];
pub const VIEWMODEL_FOV_MIN: u32 = 54;
pub const VIEWMODEL_FOV_MAX: u32 = 68;

fn as_bool(value: &Value) -> Option<bool> {
    value.as_bool()
}

fn as_enum(value: &Value, allowed: &[&str]) -> Option<String> {
    let raw = value.as_str()?.trim().to_ascii_lowercase();
    if allowed.contains(&raw.as_str()) {
        Some(raw)
    } else {
        None
    }
}

// fov must be a JSON integer in 60..=120; floats, strings and out-of-range values are ignored.
fn as_fov(value: &Value) -> Option<u32> {
    let n = value.as_u64()?;
    (60..=120).contains(&n).then_some(n as u32)
}

// viewmodelFov: a JSON number rounded to the nearest integer and clamped to 54..=68; strings,
// booleans, null and non-finite values are ignored.
fn as_viewmodel_fov(value: &Value) -> Option<u32> {
    let n = value.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    Some((n.round() as i64).clamp(VIEWMODEL_FOV_MIN as i64, VIEWMODEL_FOV_MAX as i64) as u32)
}

pub fn parse_effects(preset: Option<&Value>) -> PresetEffects {
    let mut effects = PresetEffects::default();
    let Some(bag) = preset
        .and_then(Value::as_object)
        .and_then(|p| p.get("effects"))
        .and_then(Value::as_object)
    else {
        return effects;
    };
    if let Some(v) = bag.get("slowmo") {
        effects.slowmo = as_bool(v);
    }
    if let Some(v) = bag.get("damage") {
        effects.damage = as_bool(v);
    }
    if let Some(v) = bag.get("xray") {
        effects.xray = as_bool(v);
    }
    if let Some(v) = bag.get("hud") {
        effects.hud = as_enum(v, &HUD_MODES);
    }
    if let Some(v) = bag.get("keys") {
        effects.keys = as_bool(v);
    }
    if let Some(v) = bag.get("camVictim") {
        effects.cam_victim = as_bool(v);
    }
    if let Some(v) = bag.get("replayMark") {
        effects.replay_mark = as_bool(v);
    }
    if let Some(v) = bag.get("replayVoice") {
        effects.replay_voice = as_bool(v);
    }
    if let Some(v) = bag.get("voiceTail") {
        effects.voice_tail = as_bool(v);
    }
    if let Some(v) = bag.get("killFlash") {
        effects.kill_flash = as_bool(v);
    }
    if let Some(v) = bag.get("flashColor") {
        effects.flash_color = as_enum(v, &FLASH_COLORS);
    }
    if let Some(v) = bag.get("hsZoom") {
        effects.hs_zoom = as_bool(v);
    }
    if let Some(v) = bag.get("editFx") {
        effects.edit_fx = as_bool(v);
    }
    if let Some(v) = bag.get("voice") {
        effects.voice = as_enum(v, &VOICE_MODES);
    }
    if let Some(v) = bag.get("fov") {
        effects.fov = as_fov(v);
    }
    if let Some(v) = bag.get("potato") {
        effects.potato = as_bool(v);
    }
    if let Some(v) = bag.get("motionBlur") {
        effects.motion_blur = as_enum(v, &MOTION_BLUR_MODES);
    }
    if let Some(v) = bag.get("viewmodelFov") {
        effects.viewmodel_fov = as_viewmodel_fov(v);
    }
    // Unknown keys (raw HLAE commands, random options) are never copied through.
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_or_empty_preset_is_parity_default() {
        assert_eq!(parse_effects(None), PresetEffects::default());
        assert_eq!(parse_effects(Some(&json!(null))), PresetEffects::default());
        assert_eq!(
            parse_effects(Some(&json!("pov-only"))),
            PresetEffects::default()
        );
        assert_eq!(
            parse_effects(Some(&json!({"id": "pov-only", "effects": {}}))),
            PresetEffects::default()
        );
        assert_eq!(
            parse_effects(Some(&json!({"id": "x"}))),
            PresetEffects::default()
        );
        assert_eq!(
            parse_effects(Some(&json!({"effects": []}))),
            PresetEffects::default()
        );
    }

    #[test]
    fn parses_every_whitelisted_effect() {
        let parsed = parse_effects(Some(&json!({
            "id": "frag-pop",
            "version": 1,
            "effects": {
                "slowmo": true,
                "damage": true,
                "xray": true,
                "hud": "killfeed",
                "keys": true,
                "camVictim": true,
                "replayMark": true,
                "replayVoice": true,
                "voiceTail": true,
                "killFlash": true,
                "flashColor": "GOLD",
                "hsZoom": true,
                "editFx": true,
                "voice": " Team ",
                "fov": 120,
                "potato": true,
                "motionBlur": " Cinematic ",
                "viewmodelFov": 60
            },
            "camera": { "mode": "orbit" }
        })));
        assert_eq!(
            parsed,
            PresetEffects {
                slowmo: Some(true),
                damage: Some(true),
                xray: Some(true),
                hud: Some("killfeed".into()),
                keys: Some(true),
                cam_victim: Some(true),
                replay_mark: Some(true),
                replay_voice: Some(true),
                voice_tail: Some(true),
                kill_flash: Some(true),
                flash_color: Some("gold".into()),
                hs_zoom: Some(true),
                edit_fx: Some(true),
                voice: Some("team".into()),
                fov: Some(120),
                potato: Some(true),
                motion_blur: Some("cinematic".into()),
                viewmodel_fov: Some(60),
            }
        );
    }

    #[test]
    fn strips_unknown_and_invalid_fields_deterministically() {
        let parsed = parse_effects(Some(&json!({
            "effects": {
                "slowmo": "yes",
                "damage": 1,
                "xray": true,
                "hud": "cinema",
                "keys": null,
                "camVictim": 0,
                "replayMark": true,
                "replayVoice": "true",
                "voiceTail": false,
                "killFlash": false,
                "flashColor": "blue",
                "hsZoom": true,
                "editFx": "yes",
                "voice": "everyone",
                "fov": 59,
                "potato": "yes",
                "motionBlur": "ultra",
                "viewmodelFov": "60",
                "mirv_pov": true,
                "rawCommands": ["quit"],
                "camera": {"mode": "orbit"}
            }
        })));
        assert_eq!(
            parsed,
            PresetEffects {
                xray: Some(true),
                replay_mark: Some(true),
                voice_tail: Some(false),
                kill_flash: Some(false),
                hs_zoom: Some(true),
                ..PresetEffects::default()
            }
        );
    }

    #[test]
    fn hud_none_is_whitelisted_alongside_existing_modes() {
        assert_eq!(
            parse_effects(Some(&json!({"effects": {"hud": " NONE "}})))
                .hud
                .as_deref(),
            Some("none")
        );
        for good in ["full", "killfeed", "match", "game", "none"] {
            let parsed = parse_effects(Some(&json!({"effects": {"hud": good}})));
            assert_eq!(parsed.hud.as_deref(), Some(good));
        }
        for bad in [json!("clean"), json!("off"), json!(false), json!(null)] {
            assert_eq!(
                parse_effects(Some(&json!({"effects": {"hud": &bad}}))).hud,
                None,
                "{bad}"
            );
        }
    }

    #[test]
    fn motion_blur_and_potato_accept_only_whitelisted_values() {
        for good in ["off", "smooth", "cinematic"] {
            let parsed = parse_effects(Some(&json!({
                "effects": { "motionBlur": format!(" {good} "), "potato": false }
            })));
            assert_eq!(parsed.motion_blur.as_deref(), Some(good));
            assert_eq!(parsed.potato, Some(false));
        }
        for bad in [
            json!("fast"),
            json!("on"),
            json!(true),
            json!(3),
            json!(null),
        ] {
            let parsed = parse_effects(Some(&json!({
                "effects": { "motionBlur": &bad, "potato": "yes" }
            })));
            assert_eq!(parsed.motion_blur, None, "{bad}");
            assert_eq!(parsed.potato, None, "{bad}");
        }
    }

    #[test]
    fn viewmodel_fov_rounds_and_clamps_to_54_68() {
        for (raw, want) in [
            (json!(54), 54),
            (json!(68), 68),
            (json!(60), 60),
            (json!(54.4), 54),
            (json!(54.6), 55),
            (json!(60.5), 61),
            (json!(68.6), 68),
            (json!(10), 54),
            (json!(100), 68),
            (json!(-5), 54),
        ] {
            let parsed = parse_effects(Some(&json!({"effects": {"viewmodelFov": raw}})));
            assert_eq!(parsed.viewmodel_fov, Some(want), "{raw}");
        }
        for bad in [json!("60"), json!(true), json!(null), json!([60])] {
            assert_eq!(
                parse_effects(Some(&json!({"effects": {"viewmodelFov": &bad}}))).viewmodel_fov,
                None,
                "{bad}"
            );
        }
    }

    #[test]
    fn fov_must_be_integer_60_to_120() {
        for good in [60u64, 90, 120] {
            assert_eq!(
                parse_effects(Some(&json!({"effects": {"fov": good}}))).fov,
                Some(good as u32)
            );
        }
        for bad in [
            json!(59),
            json!(121),
            json!(0),
            json!(-90),
            json!(90.5),
            json!(90.0),
            json!("90"),
        ] {
            assert_eq!(
                parse_effects(Some(&json!({"effects": {"fov": &bad}}))).fov,
                None,
                "{bad}"
            );
        }
    }
}
