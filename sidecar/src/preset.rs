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
}

pub const HUD_MODES: [&str; 4] = ["full", "killfeed", "match", "game"];
pub const FLASH_COLORS: [&str; 3] = ["pink", "white", "gold"];
pub const VOICE_MODES: [&str; 4] = ["none", "all", "team", "enemy"];

fn as_bool(value: &Value) -> Option<bool> {
    value.as_bool()
}

fn as_enum(value: &Value, allowed: &[&str]) -> Option<String> {
    let raw = value.as_str()?.trim().to_ascii_lowercase();
    if allowed.iter().any(|a| *a == raw.as_str()) {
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
                "fov": 120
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
