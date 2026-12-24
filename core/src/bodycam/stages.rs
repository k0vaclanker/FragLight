// Bodycam install stages that build assets from the user's own CS2 (install.rs decides what runs).
// Tools: Source 2 Viewer CLI (export from pak01), node (glTF merging), portable Blender (glTF -> FBX),
// UnrealEditor-Cmd with the project's python scripts (import). Heavy sources go to <project>/Saved/*_src,
// the small files scene.py reads (clip offsets) to <project>/Saved/clips/{viewmodel,agent}.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::util::no_window;

pub(crate) const BLENDER_VER: &str = "5.3.0";
const BLENDER_URL: &str = "https://download.blender.org/release/Blender5.3/blender-5.3.0-windows-x64.zip";
// CC0 Poly Haven textures for the "Cinema / after rain" style (hq_mats.py: ground and plaster)
const CC0: &[&str] = &["dense_sand", "beige_wall_002"];
const CC0_MAPS: &[&str] = &["diff", "nor_gl", "arm"];
// enemy models: a T agent holding a P90 plus movement clips (scene.py picks by speed and direction)
const AGENT_MODELS: &[&str] = &["agents/models/tm_leet/tm_leet_varianta.vmdl_c", "weapons/models/p90/weapon_smg_p90.vmdl_c"];
const AGENT_CLIPS: &[(&str, &str)] = &[
    ("idle_p90_na", "animation/anims/world/rifle/rifle_p90/idle_p90.vnmclip+non_additive.vnmclip_c"),
    ("idle_rifle", "animation/anims/world/rifle/_default_rifle/idle_rifle.vnmclip_c"),
    ("run_n_rifle", "animation/anims/world/rifle/_default_rifle/run_n_rifle.vnmclip_c"),
    ("run_ne_rifle", "animation/anims/world/rifle/_default_rifle/run_ne_rifle.vnmclip_c"),
    ("run_e_rifle", "animation/anims/world/rifle/_default_rifle/run_e_rifle.vnmclip_c"),
    ("run_se_rifle", "animation/anims/world/rifle/_default_rifle/run_se_rifle.vnmclip_c"),
    ("run_s_rifle", "animation/anims/world/rifle/_default_rifle/run_s_rifle.vnmclip_c"),
    ("run_sw_rifle", "animation/anims/world/rifle/_default_rifle/run_sw_rifle.vnmclip_c"),
    ("run_w_rifle", "animation/anims/world/rifle/_default_rifle/run_w_rifle.vnmclip_c"),
    ("run_nw_rifle", "animation/anims/world/rifle/_default_rifle/run_nw_rifle.vnmclip_c"),
    ("walk_n_rifle", "animation/anims/world/rifle/_default_rifle/walk_n_rifle.vnmclip_c"),
    ("walk_ne_rifle", "animation/anims/world/rifle/_default_rifle/walk_ne_rifle.vnmclip_c"),
    ("walk_e_rifle", "animation/anims/world/rifle/_default_rifle/walk_e_rifle.vnmclip_c"),
    ("walk_se_rifle", "animation/anims/world/rifle/_default_rifle/walk_se_rifle.vnmclip_c"),
    ("walk_s_rifle", "animation/anims/world/rifle/_default_rifle/walk_s_rifle.vnmclip_c"),
    ("walk_sw_rifle", "animation/anims/world/rifle/_default_rifle/walk_sw_rifle.vnmclip_c"),
    ("walk_w_rifle", "animation/anims/world/rifle/_default_rifle/walk_w_rifle.vnmclip_c"),
    ("walk_nw_rifle", "animation/anims/world/rifle/_default_rifle/walk_nw_rifle.vnmclip_c"),
    ("shoot_p90_na", "animation/anims/world/rifle/rifle_p90/shoot_p90.vnmclip+non_additive.vnmclip_c"),
    ("death_chest_a", "animation/anims/world/shared/death_chest_a.vnmclip_c"),
];
// viewmodels are imported into UE in batches: with 30+ guns in one run the editor runs out of memory
const VM_BATCH: usize = 5;

pub(crate) struct Ctx<'a> {
    pub proj: PathBuf,
    pub tools: PathBuf,
    pub csgo: PathBuf,
    pub engine: PathBuf,
    pub s2v: PathBuf,
    pub cancel: &'a AtomicBool,
    pub progress: &'a dyn Fn(u64, u64),
}

    // hand and agent clip offsets read by scene.py (Saved/clips/{viewmodel,agent}, per project)
pub(crate) fn clips_dir(proj: &Path, kind: &str) -> PathBuf {
    proj.join("Saved").join("clips").join(kind)
}

pub(crate) fn blender_exe(tools: &Path) -> PathBuf {
    tools.join(format!("blender-{BLENDER_VER}-windows-x64")).join("blender.exe")
}

impl Ctx<'_> {
    fn logs(&self) -> PathBuf {
        let d = self.proj.join("Saved").join("install_logs");
        let _ = fs::create_dir_all(&d);
        d
    }

    fn stopped(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::SeqCst) { Err(t!("setup stopped").into()) } else { Ok(()) }
    }

    // Process logging to install_logs/<log>.log; waits for it to finish and watches for cancel
    fn run(&self, mut cmd: Command, log: &str) -> Result<PathBuf, String> {
        self.stopped()?;
        let path = self.logs().join(format!("{log}.log"));
        let f = fs::File::create(&path).map_err(|e| e.to_string())?;
        cmd.stdout(Stdio::from(f.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(f));
        no_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| t!("couldn't start {log}: {e}", log, e))?;
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(t!("setup stopped").into());
            }
            match child.try_wait() {
                Ok(Some(_)) => return Ok(path),
                Ok(None) => std::thread::sleep(Duration::from_millis(500)),
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    // Export one resource from pak01 (or a map vpk) to glTF
    fn s2v(&self, vpk: &Path, file: &str, out: &Path, flags: &[&str], log: &str) -> Result<(), String> {
        let mut c = Command::new(&self.s2v);
        c.arg("-i").arg(vpk).arg("-f").arg(file).arg("-o").arg(out).arg("-d")
            .args(["--gltf_export_format", "gltf"]).args(flags)
            .arg("--game").arg(self.csgo.join("gameinfo.gi"));
        self.run(c, log).map(|_| ())
    }

    fn node(&self, script: &Path, args: &[&str], log: &str) -> Result<String, String> {
        let mut c = crate::node::exe();
        c.arg(script).args(args);
        let p = self.run(c, log)?;
        Ok(fs::read_to_string(p).unwrap_or_default())
    }

    fn blender(&self, script: &Path, env: &[(&str, String)], log: &str) -> Result<(), String> {
        let exe = blender_exe(&self.tools);
        if !exe.exists() { return Err(t!("no Blender: run the \"Downloading Blender\" stage first").into()); }
        let mut c = Command::new(exe);
        c.arg("-b").arg("-P").arg(script).envs(env.iter().map(|(k, v)| (*k, v.as_str())));
        self.run(c, log).map(|_| ())
    }

    // a project python script in UnrealEditor-Cmd; a Python error in the log fails the stage
    fn ue(&self, script: &str, env: &[(&str, String)], log: &str) -> Result<String, String> {
        if crate::util::process_running("UnrealEditor.exe") {
            return Err(t!("close the Unreal Engine editor: the install opens the project itself").into());
        }
        let mut c = Command::new(super::cmd_exe(&self.engine));
        c.arg(self.proj.join("CS2Cine.uproject"))
            .arg(format!("-ExecutePythonScript={}", self.proj.join("Scripts").join(script).display()))
            .args(["-unattended", "-nosplash", "-nopause", "-stdout", "-FullStdOutLogOutput"])
            .env("UE-LocalDataCachePath", self.proj.join("DerivedDataCache"))
            .envs(env.iter().map(|(k, v)| (*k, v.as_str())));
        let p = self.run(c, log)?;
        let text = fs::read(&p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
        if text.contains("Traceback (most recent call last)") {
            return Err(format!("{script}: {}", super::log_errors(&p)));
        }
        Ok(text)
    }

    fn content(&self, rel: &str) -> PathBuf {
        self.proj.join("Content").join(rel)
    }
}

fn name_of(res: &str) -> String {
    // weapons/.../weapon_rif_ak47.vmdl_c -> weapon_rif_ak47; idle_p90.vnmclip+non_additive.vnmclip_c -> as given separately
    let b = res.rsplit('/').next().unwrap_or(res);
    b.rsplit_once('.').map(|x| x.0).unwrap_or(b).to_string()
}

fn path_str(p: &Path) -> String {
    p.display().to_string().replace('\\', "/")
}

// ---- Blender: portable archive from blender.org into <install folder>/tools ----
pub(crate) fn blender(c: &Ctx) -> Result<(), String> {
    if blender_exe(&c.tools).exists() { return Ok(()); }
    fs::create_dir_all(&c.tools).map_err(|e| e.to_string())?;
    let zip = c.tools.join("blender.zip");
    let on = |d: f64, t: f64| (c.progress)(d as u64, t as u64);
    crate::rec::asset_net::download(BLENDER_URL, &zip, &on).map_err(|e| t!("couldn't download Blender: {e}", e))?;
    c.stopped()?;
    let mut cmd = Command::new("tar");
    cmd.arg("-xf").arg(&zip).arg("-C").arg(&c.tools);
    c.run(cmd, "blender_unzip")?;
    let _ = fs::remove_file(&zip);
    if blender_exe(&c.tools).exists() { Ok(()) } else { Err(t!("couldn't unpack Blender").into()) }
}

// ---- map: export, layer textures, glTF cleanup, import of the /Game/Maps/<lvl> level and two-layer materials ----
// map is the CS2 map (de_dust2), lvl the UE level (Dust2); 5 progress steps
pub(crate) fn map(c: &Ctx, map: &str, lvl: &str) -> Result<(), String> {
    let src = c.proj.join("Saved").join("map_src").join(map);
    fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let gltf = src.join(format!("{map}.gltf"));
    let prep = c.proj.join("Scripts").join("build").join("map").join("map_prep.cjs");
    (c.progress)(0, 5);
    if !gltf.exists() {
        let vpk = c.csgo.join("maps").join(format!("{map}.vpk"));
    if !vpk.exists() { return Err(t!("CS2 has no map {map}: verify the game files in Steam", map)); }
        c.s2v(&vpk, &format!("maps/{map}.vmap_c"), &gltf,
              &["--gltf_export_materials", "--gltf_textures_adapt"], &format!("{map}_s2v"))?;
    if !gltf.exists() { return Err(t!("Source 2 Viewer didn't export map {map} (log: install_logs/{map}_s2v.log)", map)); }
    }
    (c.progress)(1, 5);
    c.node(&prep, &["need", &path_str(&src), map], &format!("{map}_need"))?;
    let need = fs::read_to_string(src.join("need_textures.txt")).unwrap_or_default();
    if !need.trim().is_empty() {
        let mut cmd = Command::new(&c.s2v);
        cmd.arg("-i").arg(c.csgo.join("pak01_dir.vpk")).arg("-f").arg(need.trim()).arg("-d").arg("-o").arg(src.join("layers"));
        c.run(cmd, &format!("{map}_layers"))?;
    }
    (c.progress)(2, 5);
    let out = c.node(&prep, &["prep", &path_str(&src), map], &format!("{map}_prep"))?;
    if !src.join(format!("{map}_ue.gltf")).exists() { return Err(t!("map {map} wasn't prepared: {out}", map, out = out.trim())); }
    (c.progress)(3, 5);
    // rebuild from scratch: UE reuses the old level and map meshes instead of replacing them
    let _ = fs::remove_file(c.content(&format!("Maps/{lvl}.umap")));
    let _ = fs::remove_dir_all(c.content(lvl));
    let env = [("CF_MAPSRC", path_str(&src)), ("CF_MAP", map.to_string()), ("CF_MAPLEVEL", lvl.to_string())];
    c.ue("import_map.py", &env, &format!("{map}_import"))?;
    if !c.content(&format!("Maps/{lvl}.umap")).exists() { return Err(t!("level {lvl} wasn't created (log: install_logs/{map}_import.log)", lvl, map)); }
    (c.progress)(4, 5);
    c.ue("blend_mats.py", &env, &format!("{map}_blend"))?;
    (c.progress)(5, 5);
    Ok(())
}

// ---- hands with weapons (viewmodel): S2V -> merge.cjs -> Blender -> FBX -> UE; nades = grenades and C4 ----
fn plan(c: &Ctx) -> Result<Vec<serde_json::Value>, String> {
    let f = c.proj.join("Scripts").join("build").join("vm").join("weapons_plan.json");
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&f).map_err(|e| t!("missing {file}: {e}", file = f.display(), e))?)
        .map_err(|e| e.to_string())?;
    Ok(v["plan"].as_array().cloned().unwrap_or_default())
}

pub(crate) fn viewmodels(c: &Ctx, nades: bool) -> Result<(), String> {
    let vdir = c.proj.join("Saved").join("viewmodel_src");
    let run = clips_dir(&c.proj, "viewmodel");
    fs::create_dir_all(&vdir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&run).map_err(|e| e.to_string())?;
    let build = c.proj.join("Scripts").join("build").join("vm");
    let plan_file = build.join("weapons_plan.json");
    // the plan sits next to the clips: scene.py uses it to know which guns exist
    fs::copy(&plan_file, run.join("weapons_plan.json")).map_err(|e| e.to_string())?;
    let list: Vec<serde_json::Value> = plan(c)?.into_iter()
        .filter(|w| matches!(w["cls"].as_str(), Some("nade" | "c4")) == nades).collect();
    let pak = c.csgo.join("pak01_dir.vpk");
    // hands with skeleton and gloves shared by all guns; merge.cjs glues each weapon onto them
    for (n, r) in [("weapon_arms", "weapons/models/shared/arms/weapon_arms.vmdl_c"),
                   ("glove_fullfinger", "agents/models/shared/arms/glove_fullfinger/glove_fullfinger.vmdl_c")] {
        let out = vdir.join(format!("{n}.gltf"));
        if !out.exists() { c.s2v(&pak, r, &out, &["--gltf_export_materials", "--gltf_export_animations", "--gltf_textures_adapt"], &format!("vm_{n}"))?; }
        if !out.exists() { return Err(t!("Source 2 Viewer didn't export {r}", r)); }
    }
    let total = list.len() as u64 * 2;
    let (mut built, mut failed) = (vec![], vec![]);
    for (i, w) in list.iter().enumerate() {
        c.stopped()?;
        (c.progress)(i as u64, total);
        let key = w["key"].as_str().unwrap_or("");
        let model = w["model"].as_str().unwrap_or("");
        let vm = format!("vm_{key}");
        if vdir.join(format!("{vm}.fbx")).exists() && vdir.join(format!("{vm}_clips.json")).exists() {
            let _ = fs::copy(vdir.join(format!("{vm}_clips.json")), run.join(format!("{vm}_clips.json")));
            built.push(vm); continue;
        }
        let mut res = vec![model.to_string()];
        for k in ["idle", "draw", "shoot", "reload"] {
            if let Some(p) = w["paths"][k].as_str() { res.push(p.to_string()); }
        }
        let mut ok = true;
        for r in &res {
            let n = name_of(r);
            let out = vdir.join(format!("{n}.gltf"));
            if !out.exists() {
                c.s2v(&pak, r, &out, &["--gltf_export_materials", "--gltf_export_animations", "--gltf_textures_adapt"], &format!("vm_{n}"))?;
            }
            if !out.exists() { ok = false; break; }
        }
        if !ok { failed.push(key.to_string()); continue; }
        let wpn = name_of(model);
        let clips: Vec<String> = res[1..].iter().map(|r| name_of(r)).collect();
        let mut args = vec![path_str(&vdir), format!("{vm}.gltf"), "glove_fullfinger".into(), wpn.clone()];
        args.extend(clips.iter().cloned());
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        c.node(&build.join("merge.cjs"), &a, &format!("{vm}.merge"))?;
        if !vdir.join(format!("{vm}.gltf")).exists() {
            if key == "ak47" { return Err(t!("hands with the AK didn't merge (log: install_logs/{vm}.merge.log)", vm)); }
            failed.push(key.to_string()); continue;
        }
        // old models have no body_hd, then keep body_legacy
        let keep = if fs::read_to_string(vdir.join(format!("{wpn}.gltf"))).unwrap_or_default().contains("body_hd") { "" } else { "1" };
        c.blender(&build.join("to_fbx2.py"), &[("VMD", path_str(&vdir)), ("VMN", vm.clone()), ("VMCLIPS", clips.join(",")), ("VMKEEP", keep.into())], &format!("{vm}.fbx"))?;
        if !vdir.join(format!("{vm}.fbx")).exists() {
            if key == "ak47" { return Err(t!("Blender didn't build the AK hands (log: install_logs/{vm}.fbx.log)", vm)); }
            failed.push(key.to_string()); continue;
        }
        let _ = fs::copy(vdir.join(format!("{vm}_clips.json")), run.join(format!("{vm}_clips.json")));
        built.push(vm);
    }
    // import in batches
    let n = list.len() as u64;
    for (bi, chunk) in built.chunks(VM_BATCH).enumerate() {
        (c.progress)(n + (bi * VM_BATCH) as u64, total);
        c.ue("vm_import_batch.py", &[("CF_VMSRC", path_str(&vdir)), ("CF_VMLIST", chunk.join(","))], &format!("vm_import_{}{bi}", if nades { "n" } else { "w" }))?;
    }
    if nades {
        c.ue("nades_import.py", &[("CF_VMSRC", path_str(&vdir))], "nades_import")?;
    }
    let missing: Vec<&String> = built.iter().filter(|vm| !c.content(&format!("VM_{vm}/{vm}_Anim.uasset")).exists()).collect();
    if !nades && (failed.iter().any(|k| k == "ak47" || k == "knife") || missing.iter().any(|m| *m == "vm_ak47" || *m == "vm_knife")) {
        return Err(t!("hands with the AK or knife didn't build (logs: Saved/install_logs)").into());
    }
    if !failed.is_empty() || !missing.is_empty() {
        log::warn!("bodycam install: failed to build {failed:?}, not imported {missing:?}");
    }
    (c.progress)(total, total);
    Ok(())
}

// ---- enemy models ----
pub(crate) fn agents(c: &Ctx) -> Result<(), String> {
    let adir = c.proj.join("Saved").join("agent_src");
    fs::create_dir_all(&adir).map_err(|e| e.to_string())?;
    let pak = c.csgo.join("pak01_dir.vpk");
    let total = (AGENT_MODELS.len() + AGENT_CLIPS.len() + 3) as u64;
    let mut step = 0u64;
    for m in AGENT_MODELS {
        let n = name_of(m);
        let out = adir.join(format!("{n}.gltf"));
        if !out.exists() { c.s2v(&pak, m, &out, &["--gltf_export_materials", "--gltf_export_animations", "--gltf_textures_adapt"], &format!("ag_{n}"))?; }
        if !out.exists() { return Err(t!("Source 2 Viewer didn't export {r}", r = m)); }
        step += 1; (c.progress)(step, total);
    }
    for (n, p) in AGENT_CLIPS {
        let out = adir.join(format!("{n}.gltf"));
        if !out.exists() { c.s2v(&pak, p, &out, &["--gltf_export_animations"], &format!("ag_{n}"))?; }
        if !out.exists() { return Err(t!("Source 2 Viewer didn't export clip {n}", n)); }
        step += 1; (c.progress)(step, total);
    }
    let build = c.proj.join("Scripts").join("build").join("agent");
    let mut args = vec![path_str(&adir), "agent_t.gltf".into(), name_of(AGENT_MODELS[0]), "-".into(), name_of(AGENT_MODELS[1]), "thirdperson".into()];
    args.extend(AGENT_CLIPS.iter().map(|(n, _)| n.to_string()));
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    c.node(&build.join("merge2.cjs"), &a, "ag_merge")?;
    if !adir.join("agent_t.gltf").exists() { return Err(t!("the enemy model didn't merge (log: install_logs/ag_merge.log)").into()); }
    step += 1; (c.progress)(step, total);
    c.blender(&build.join("agent_fbx.py"), &[("AGD", path_str(&adir))], "ag_fbx")?;
    if !adir.join("agent_t.fbx").exists() { return Err(t!("Blender didn't build the enemy FBX (log: install_logs/ag_fbx.log)").into()); }
    step += 1; (c.progress)(step, total);
    c.ue("agent_import.py", &[("CF_AGSRC", path_str(&adir))], "ag_import")?;
    if !c.content("AgentT/agent_t_Anim.uasset").exists() { return Err(t!("the enemy model wasn't imported (log: install_logs/ag_import.log)").into()); }
    let run = clips_dir(&c.proj, "agent");
    fs::create_dir_all(&run).map_err(|e| e.to_string())?;
    fs::copy(adir.join("agent_t_clips.json"), run.join("agent_t_clips.json")).map_err(|e| e.to_string())?;
    (c.progress)(total, total);
    Ok(())
}

// CC0 Poly Haven textures for the "after rain" style (already downloaded ones are left alone); progress in steps 0..total
fn cc0_textures(c: &Ctx, total: u64) -> Result<PathBuf, String> {
    let tex = c.proj.join("Saved").join("cc0_tex");
    fs::create_dir_all(&tex).map_err(|e| e.to_string())?;
    let mut i = 0u64;
    for set in CC0 {
        for m in CC0_MAPS {
            c.stopped()?;
            let f = format!("{set}_{m}_2k.png");
            let dst = tex.join(&f);
            if !dst.exists() {
                let tmp = tex.join(format!("{f}.part"));
                let url = format!("https://dl.polyhaven.org/file/ph-assets/Textures/png/2k/{set}/{f}");
        crate::rec::asset_net::download(&url, &tmp, &|_, _| {}).map_err(|e| t!("couldn't download {f} from Poly Haven: {e}", f, e))?;
                fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
            }
            i += 1; (c.progress)(i, total);
        }
    }
    Ok(tex)
}

// copy of the <lvl>_HQ level with CC0 terrain, wet ground and "after rain" lighting
fn rain_copy(c: &Ctx, tex: &Path, map: &str, lvl: &str) -> Result<(), String> {
    let hq = super::rain_level(lvl);
    fs::copy(c.content(&format!("Maps/{lvl}.umap")), c.content(&format!("Maps/{hq}.umap"))).map_err(|e| t!("couldn't copy level {lvl}: {e}", lvl, e))?;
    let log = c.ue("hq_setup.py", &[("CF_CC0_TEX", path_str(tex)), ("CF_HQLEVEL", hq.clone()), ("CF_MAP", map.to_string())], &format!("{map}_rain"))?;
    if !log.contains("CF HQ done") { return Err(t!("the \"after rain\" style didn't build for {lvl} (log: install_logs/{map}_rain.log)", lvl, map)); }
    Ok(())
}

// ---- "Cinema / after rain" style for Dust2: CC0 textures, a Dust2_HQ level copy, materials and light ----
pub(crate) fn rain(c: &Ctx) -> Result<(), String> {
    let total = (CC0.len() * CC0_MAPS.len()) as u64 + 1;
    let tex = cc0_textures(c, total)?;
    rain_copy(c, &tex, "de_dust2", "Dust2")?;
    (c.progress)(total, total);
    Ok(())
}

// ---- a whole extra map (the "mirage" stage): level from CS2 + its "after rain" copy ----
// A separate stage so people who already have the bodycam only download the new map.
pub(crate) fn extra_map(c: &Ctx, map: &str, lvl: &str) -> Result<(), String> {
    let total = 7u64;
    let p5 = |d: u64, t: u64| (c.progress)(d.min(t), total);
    let sub = Ctx { proj: c.proj.clone(), tools: c.tools.clone(), csgo: c.csgo.clone(), engine: c.engine.clone(), s2v: c.s2v.clone(), cancel: c.cancel, progress: &p5 };
    self::map(&sub, map, lvl)?;
    let tex = cc0_textures(&Ctx { progress: &|_, _| {}, ..sub }, 1)?;
    (c.progress)(6, total);
    rain_copy(c, &tex, map, lvl)?;
    (c.progress)(total, total);
    Ok(())
}

// ---- shader warm-up: a test render of a couple of frames with a synthetic camera on Dust2 ----
// It also checks that everything built works together: scene, hands, level and the MRQ render.
pub(crate) fn shaders(c: &Ctx) -> Result<(), String> {
    let base = c.proj.join("Saved").join("install_warmup");
    let data = base.join("data");
    let frames = base.join("frames");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    fs::create_dir_all(&frames).map_err(|e| e.to_string())?;
    let (t0, t1) = (1000i64, 1064i64);
    // middle of Dust2 (near the mid exit), looking at mid
    let cam: Vec<serde_json::Value> = (t0..=t1).map(|t| serde_json::json!({"tick": t, "x": 1335.0, "y": 1362.0, "z": 60.0, "pitch": 2.0, "yaw": 97.0 + (t - t0) as f64 * 0.2, "zfov": 0})).collect();
    let ev = serde_json::json!({"weapon": (t0..=t1).map(|t| serde_json::json!([t, "AK-47"])).collect::<Vec<_>>(), "fires": [], "reloads": [], "throws": [], "plants": []});
    let w = |f: &str, v: &serde_json::Value| fs::write(data.join(f), v.to_string()).map_err(|e| e.to_string());
    w("cam.json", &serde_json::json!(cam))?;
    w("vm_events.json", &ev)?;
    w("players.json", &serde_json::json!([]))?;
    let scripts = c.proj.join("Scripts");
    let mut env = super::read_env(&scripts.join("look_bodycam.env"));
    let rain = c.content(&format!("Maps/{}.umap", super::rain_level("Dust2"))).exists() && scripts.join("look_rain.env").exists();
    if rain {
        for (k, v) in super::read_env(&scripts.join("look_rain.env")) { env.retain(|(a, _)| *a != k); env.push((k, v)); }
    }
    let d = |f: &str| path_str(&data.join(f));
    for (k, v) in [("CF_CAM", d("cam.json")), ("CF_VMEV", d("vm_events.json")), ("CF_PLAYERS", d("players.json")),
                   ("CF_T0", t0.to_string()), ("CF_T1", t1.to_string()), ("CF_FPS", "30".into()), ("CF_AGBAKE", "0".into()),
                   ("CF_OUT", path_str(&frames)), ("CF_RANGE", "10-13".into()), ("CF_RES", "1920x1080".into()), ("CF_SPATIAL", "1".into())] {
        env.retain(|(a, _)| a != k); env.push((k.into(), v));
    }
    let envr: Vec<(&str, String)> = env.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    (c.progress)(0, 2);
    let log = c.ue("scene.py", &envr, "warmup_scene")?;
    if !log.contains("CF scene done") { return Err(t!("the test scene didn't build (log: install_logs/warmup_scene.log)").into()); }
    (c.progress)(1, 2);
    let lvl = if rain { super::rain_level("Dust2") } else { "Dust2".to_string() };
    let mut cmd = Command::new(super::cmd_exe(&c.engine));
    cmd.arg(c.proj.join("CS2Cine.uproject")).arg(format!("/Game/Maps/{lvl}"))
        .args(["-game", "-MoviePipelineConfig=/Game/Seq/RenderCfg", "-LevelSequence=/Game/Seq/Shot", "-windowed", "-resX=1280", "-resY=720",
               "-RenderOffscreen", "-unattended", "-nosplash", "-NoTextureStreaming", "-log", "-stdout", "-FullStdOutLogOutput"])
        .env("UE-LocalDataCachePath", c.proj.join("DerivedDataCache"))
        .envs(envr.iter().map(|(k, v)| (*k, v.as_str())));
    c.run(cmd, "warmup_render")?;
    let n = fs::read_dir(&frames).map(|it| it.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
    if n == 0 { return Err(t!("the test render wrote no frames (log: install_logs/warmup_render.log)").into()); }
    (c.progress)(2, 2);
    Ok(())
}
