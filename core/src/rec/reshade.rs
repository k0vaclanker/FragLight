// Cinematic RTX preset (Edit tab): records the demo through ReShade with the HLAE addon
// (ReShade_advancedfx), giving effects over the game's depth buffer: indirect light and corner shadows
// (MXAO with IL), reflections (SSR), Bloom, color grading (Lightroom), sharpening. Looks like ray
// tracing, but it's all screen-space.
//
// Nothing goes into the game folder: everything lives in %LOCALAPPDATA%\clipforge\reshade and HLAE
// loads ReShade into CS2 as a second DLL (after AfxHookSource2.dll), only while recording.
//
// Downloaded once: ReShade (the addon build, the only one that loads addons), ReShade_advancedfx and
// the qUINT shaders (free, github martymcmodding/qUINT). ReShade and addon versions are the ones
// HLAE calls tested (AfxHookSource2 changelog).
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn own_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("clipforge").join("reshade")
}

// ReShade named dxgi.dll: it picks the API to hook (DirectX 11) from the module name,
// and its base folder (ReShade.ini, addons) is the dll's own folder
pub fn dll() -> PathBuf { own_dir().join("dxgi.dll") }

fn shaders_dir() -> PathBuf { own_dir().join("reshade-shaders").join("Shaders") }

fn has_addon(dir: &Path) -> bool {
    fs::read_dir(dir).map(|rd| rd.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.ends_with(".addon") || n.ends_with(".addon64")
    })).unwrap_or(false)
}

fn ready() -> bool {
    dll().exists() && has_addon(&own_dir()) && shaders_dir().join("qUINT_mxao.fx").exists()
}

// ---- settings ----

// ReShade.ini: shaders and preset from our folder, depth from the HLAE addon (built-in Generic Depth
// off), depth values as in the ReShade_advancedfx wiki. The ReShade overlay draws nothing.
fn write_config(ultra: bool) -> Result<(), String> {
    let dir = own_dir();
    let d = dir.to_string_lossy();
    let preset = if ultra { "clipforge_ultra.ini" } else { "clipforge_cinematic.ini" };
    let ini = format!(
        "[ADDON]\r\nDisabledAddons=Generic Depth\r\n\r\n\
         [GENERAL]\r\nEffectSearchPaths={d}\\reshade-shaders\\Shaders\\**\r\nTextureSearchPaths={d}\\reshade-shaders\\Textures\\**\r\n\
         IntermediateCachePath={d}\\cache\r\nPresetPath={d}\\{preset}\r\n\
         PerformanceMode=1\r\nSkipLoadingDisabledEffects=1\r\nNoReloadOnInit=0\r\n\
         PreprocessorDefinitions=RESHADE_DEPTH_INPUT_IS_REVERSED=0,RESHADE_DEPTH_LINEARIZATION_FAR_PLANE=255,RESHADE_DEPTH_INPUT_IS_UPSIDE_DOWN=0,RESHADE_DEPTH_INPUT_IS_LOGARITHMIC=0\r\n\r\n\
         [OVERLAY]\r\nTutorialProgress=4\r\nShowFPS=0\r\nShowClock=0\r\nShowFrameTime=0\r\nShowPresetName=0\r\nShowPresetTransitionMessage=0\r\nShowScreenshotMessage=0\r\n"
    );
    fs::create_dir_all(dir.join("cache")).map_err(|e| e.to_string())?;
    fs::write(dir.join("ReShade.ini"), ini).map_err(|e| e.to_string())?;
    fs::write(dir.join("clipforge_cinematic.ini"), PRESET.replace('\n', "\r\n")).map_err(|e| e.to_string())?;
    fs::write(dir.join("clipforge_ultra.ini"), ULTRA.replace('\n', "\r\n")).map_err(|e| e.to_string())
}

// "Cinema": soft corner shadows and colored bounce light from walls (like RTX global illumination),
// reflections on floors and glass, warm glow on bright areas, contrast, slightly warm color, vignette
const PRESET: &str = "\
Techniques=MXAO@qUINT_mxao.fx,SSR@qUINT_ssr.fx,Bloom@qUINT_bloom.fx,Lightroom@qUINT_lightroom.fx,DELC_Sharpen@qUINT_sharp.fx
TechniqueSorting=MXAO@qUINT_mxao.fx,SSR@qUINT_ssr.fx,Bloom@qUINT_bloom.fx,Lightroom@qUINT_lightroom.fx,DELC_Sharpen@qUINT_sharp.fx

[qUINT_mxao.fx]
PreprocessorDefinitions=MXAO_ENABLE_IL=1,MXAO_SMOOTHNORMALS=1,MXAO_MIPLEVEL_IL=1
MXAO_GLOBAL_SAMPLE_QUALITY_PRESET=4
MXAO_SAMPLE_RADIUS=3.0
MXAO_GLOBAL_RENDER_SCALE=1.0
MXAO_SSAO_AMOUNT=1.35
MXAO_SSIL_AMOUNT=1.8
MXAO_SSIL_SATURATION=1.3
MXAO_BLEND_TYPE=0
MXAO_FADE_DEPTH_START=0.1
MXAO_FADE_DEPTH_END=0.6

[qUINT_ssr.fx]
SSR_FIELD_OF_VIEW=60.0
SSR_REFLECTION_INTENSITY=0.65
SSR_FRESNEL_EXP=4.0
SSR_FADE_DIST=0.6
SSR_RAY_INC=1.6
SSR_ACCEPT_RANGE=2.5
SSR_JITTER_AMOUNT=0.25
SSR_FILTER_SIZE=0.8
SSR_RELIEF_AMOUNT=0.05
SSR_RELIEF_SCALE=0.35

[qUINT_bloom.fx]
BLOOM_INTENSITY=0.9
BLOOM_CURVE=2.2
BLOOM_SAT=1.2
BLOOM_DIRT=0.0
BLOOM_LAYER_MULT_1=0.05
BLOOM_LAYER_MULT_2=0.05
BLOOM_LAYER_MULT_3=0.1
BLOOM_LAYER_MULT_4=0.2
BLOOM_LAYER_MULT_5=0.5
BLOOM_LAYER_MULT_6=0.2
BLOOM_LAYER_MULT_7=0.05
BLOOM_ADAPT_STRENGTH=0.4
BLOOM_ADAPT_EXPOSURE=0.0
BLOOM_ADAPT_SPEED=2.0
BLOOM_ADAPT_MODE=0
BLOOM_TONEMAP_COMPRESSION=3.0

[qUINT_lightroom.fx]
LIGHTROOM_GLOBAL_EXPOSURE=0.0
LIGHTROOM_GLOBAL_GAMMA=0.02
LIGHTROOM_GLOBAL_BLACKS_CURVE=-0.08
LIGHTROOM_GLOBAL_SHADOWS_CURVE=-0.12
LIGHTROOM_GLOBAL_MIDTONES_CURVE=0.0
LIGHTROOM_GLOBAL_HIGHLIGHTS_CURVE=0.08
LIGHTROOM_GLOBAL_WHITES_CURVE=0.05
LIGHTROOM_GLOBAL_CONTRAST=0.18
LIGHTROOM_GLOBAL_SATURATION=-0.05
LIGHTROOM_GLOBAL_VIBRANCE=0.15
LIGHTROOM_GLOBAL_TEMPERATURE=0.08
LIGHTROOM_GLOBAL_TINT=0.0
LIGHTROOM_ENABLE_VIGNETTE=1
LIGHTROOM_VIGNETTE_SHOW_RADII=0
LIGHTROOM_VIGNETTE_OFFS=0.0,0.0
LIGHTROOM_VIGNETTE_RADIUS_INNER=0.35
LIGHTROOM_VIGNETTE_RADIUS_OUTER=1.35
LIGHTROOM_VIGNETTE_AMOUNT=0.35
LIGHTROOM_VIGNETTE_CURVE=1.5

[qUINT_sharp.fx]
SHARP_STRENGTH=0.6
DEPTH_MASK_ENABLE=1
RMS_MASK_ENABLE=1
";

// "Mega quality": the same without grain and haze. No indirect light (MXAO IL is the main source of
// speckles on walls), only soft corner shadows; weaker reflections without ray jitter and with wider
// smoothing; barely visible glow on bright spots only; color is contrast and deep shadows without
// lifting the sky. No sharpening here: the build adds it after downscaling (render.rs).
const ULTRA: &str = "\
Techniques=MXAO@qUINT_mxao.fx,SSR@qUINT_ssr.fx,Bloom@qUINT_bloom.fx,Lightroom@qUINT_lightroom.fx
TechniqueSorting=MXAO@qUINT_mxao.fx,SSR@qUINT_ssr.fx,Bloom@qUINT_bloom.fx,Lightroom@qUINT_lightroom.fx

[qUINT_mxao.fx]
PreprocessorDefinitions=MXAO_ENABLE_IL=0,MXAO_SMOOTHNORMALS=1
MXAO_GLOBAL_SAMPLE_QUALITY_PRESET=4
MXAO_SAMPLE_RADIUS=2.5
MXAO_GLOBAL_RENDER_SCALE=1.0
MXAO_SSAO_AMOUNT=1.0
MXAO_BLEND_TYPE=0
MXAO_FADE_DEPTH_START=0.1
MXAO_FADE_DEPTH_END=0.5

[qUINT_ssr.fx]
SSR_FIELD_OF_VIEW=60.0
SSR_REFLECTION_INTENSITY=0.45
SSR_FRESNEL_EXP=5.0
SSR_FADE_DIST=0.5
SSR_RAY_INC=1.6
SSR_ACCEPT_RANGE=2.0
SSR_JITTER_AMOUNT=0.0
SSR_FILTER_SIZE=1.6
SSR_RELIEF_AMOUNT=0.0
SSR_RELIEF_SCALE=0.35

[qUINT_bloom.fx]
BLOOM_INTENSITY=0.35
BLOOM_CURVE=3.0
BLOOM_SAT=1.0
BLOOM_DIRT=0.0
BLOOM_LAYER_MULT_1=0.05
BLOOM_LAYER_MULT_2=0.05
BLOOM_LAYER_MULT_3=0.08
BLOOM_LAYER_MULT_4=0.12
BLOOM_LAYER_MULT_5=0.2
BLOOM_LAYER_MULT_6=0.1
BLOOM_LAYER_MULT_7=0.03
BLOOM_ADAPT_STRENGTH=0.2
BLOOM_ADAPT_EXPOSURE=0.0
BLOOM_ADAPT_SPEED=2.0
BLOOM_ADAPT_MODE=0
BLOOM_TONEMAP_COMPRESSION=4.0

[qUINT_lightroom.fx]
LIGHTROOM_GLOBAL_EXPOSURE=0.0
LIGHTROOM_GLOBAL_GAMMA=0.0
LIGHTROOM_GLOBAL_BLACKS_CURVE=-0.14
LIGHTROOM_GLOBAL_SHADOWS_CURVE=-0.1
LIGHTROOM_GLOBAL_MIDTONES_CURVE=0.0
LIGHTROOM_GLOBAL_HIGHLIGHTS_CURVE=-0.06
LIGHTROOM_GLOBAL_WHITES_CURVE=0.0
LIGHTROOM_GLOBAL_CONTRAST=0.24
LIGHTROOM_GLOBAL_SATURATION=0.0
LIGHTROOM_GLOBAL_VIBRANCE=0.2
LIGHTROOM_GLOBAL_TEMPERATURE=0.04
LIGHTROOM_GLOBAL_TINT=0.0
LIGHTROOM_ENABLE_VIGNETTE=1
LIGHTROOM_VIGNETTE_SHOW_RADII=0
LIGHTROOM_VIGNETTE_OFFS=0.0,0.0
LIGHTROOM_VIGNETTE_RADIUS_INNER=0.4
LIGHTROOM_VIGNETTE_RADIUS_OUTER=1.4
LIGHTROOM_VIGNETTE_AMOUNT=0.25
LIGHTROOM_VIGNETTE_CURVE=1.5
";

// ---- MSAA: the HLAE addon needs depth without MSAA (ReShade_advancedfx wiki) ----
// While recording, MSAA is switched off in cs2_video.txt of every account (CMAA2 instead); the old
// file sits next to it (.clipforge) and is restored after recording or on the next app launch.

const BACKUP_EXT: &str = "txt.clipforge";

fn video_cfgs() -> Vec<PathBuf> {
    let root = Path::new(&crate::steam::steam_root()).join("userdata");
    fs::read_dir(root).map(|rd| rd.flatten()
        .map(|e| e.path().join("730").join("local").join("cfg").join("cs2_video.txt"))
        .filter(|p| p.exists()).collect()).unwrap_or_default()
}

fn msaa_on(text: &str) -> bool {
    text.lines().any(|l| {
        let t = l.trim();
        t.starts_with("\"setting.msaa_samples\"") && !t.trim_end_matches('"').ends_with("\"0")
    })
}

fn set_setting(text: &str, key: &str, val: &str) -> String {
    let q = format!("\"{key}\"");
    text.split('\n').map(|l| {
        if l.trim().starts_with(&q) {
            let cr = if l.ends_with('\r') { "\r" } else { "" };
            let indent: String = l.chars().take_while(|c| c.is_whitespace()).collect();
            format!("{indent}{q}\t\t\"{val}\"{cr}")
        } else { l.to_string() }
    }).collect::<Vec<_>>().join("\n")
}

fn msaa_off() {
    for p in video_cfgs() {
        let Ok(text) = fs::read_to_string(&p) else { continue };
        if !msaa_on(&text) { continue; }
        let bak = p.with_extension(BACKUP_EXT);
        if !bak.exists() && fs::copy(&p, &bak).is_err() { continue; }
        let t = set_setting(&set_setting(&text, "setting.msaa_samples", "0"), "setting.r_csgo_cmaa_enable", "1");
        let _ = fs::write(&p, t);
    }
}

// restore video settings if a recording changed them (called after a render and on app start)
pub fn restore_video() {
    let root = Path::new(&crate::steam::steam_root()).join("userdata");
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let bak = e.path().join("730").join("local").join("cfg").join("cs2_video.txt.clipforge");
        if bak.exists() { let _ = fs::rename(&bak, bak.with_extension("txt")); }
    }
}

// before launching the game: everything's in place, settings written, MSAA off
pub fn prepare(ultra: bool) -> Result<PathBuf, String> {
    if !ready() { return Err(t!("ReShade for the Cinematic preset is not installed yet (automatic retrieval is disabled in this fork)").into()); }
    write_config(ultra)?;
    msaa_off();
    Ok(dll())
}

#[derive(Serialize)]
pub struct ReshadeStatus { ready: bool, msaa: bool }

pub fn reshade_status() -> ReshadeStatus {
    let msaa = video_cfgs().iter().any(|p| fs::read_to_string(p).map(|t| msaa_on(&t)).unwrap_or(false));
    ReshadeStatus { ready: ready(), msaa }
}

// Local-only check: automatic unpinned ReShade retrieval is disabled in the fork. The files must
// already exist under %LOCALAPPDATA%\clipforge\reshade (GUI feature out of scope for the sidecar).
pub fn require_reshade(_app: super::host::Sink) -> Result<(), String> {
    if ready() {
        Ok(())
    } else {
        Err(t!("ReShade files are missing (automatic retrieval is disabled in this fork)").into())
    }
}
