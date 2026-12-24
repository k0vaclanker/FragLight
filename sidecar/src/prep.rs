//! Filesystem/startup preparation: validate required paths, fresh work dir, ffmpeg.ini in the HLAE
//! folder, demo path prep (hardlink/copy under csgoDir/demolab_tmp) and cleanup of files we created.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::request::{self, ClipRef, RecordingRequest};

#[derive(Debug, Default)]
pub struct TempCleanup {
    pub files: Vec<PathBuf>,
    pub dir: Option<PathBuf>,
}

pub struct PreparedRun {
    pub run_id: String,
    pub job_json: Value,
    pub clips: Vec<ClipRef>,
    pub parts_dir: String,
    pub temp: TempCleanup,
    pub warnings: Vec<String>,
}

fn require_file(label: &str, path: &Path) -> Result<(), String> {
    if path.is_file() {
        Ok(())
    } else {
        Err(format!("{label} not found: {}", path.display()))
    }
}

fn require_dir(label: &str, path: &Path) -> Result<(), String> {
    if path.is_dir() {
        Ok(())
    } else {
        Err(format!("{label} not found: {}", path.display()))
    }
}

// Writes HLAE's ffmpeg.ini so core's ffmpeg lookup (and HLAE itself) finds the supplied executable.
pub fn write_ffmpeg_ini(hlae_dir: &Path, ffmpeg_path: &str) -> Result<(), String> {
    let dir = hlae_dir.join("ffmpeg");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let ini = dir.join("ffmpeg.ini");
    let body = format!("[Ffmpeg]\r\nPath={}\r\n", ffmpeg_path.trim());
    fs::write(&ini, body).map_err(|e| format!("cannot write {}: {e}", ini.display()))?;
    Ok(())
}

// Removes only files/links this sidecar created for the run; never touches user assets.
pub fn cleanup_temp(temp: &mut TempCleanup) {
    let files = std::mem::take(&mut temp.files);
    let dir = temp.dir.take();
    for file in files {
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("fraglight-engine: cleanup {}: {e}", file.display()),
        }
    }
    if let Some(dir) = dir {
        match fs::remove_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // non-empty (another demo/run still there) or busy: leave it
            Err(_) => {}
        }
    }
}

pub fn prepare_run(req: &RecordingRequest) -> Result<PreparedRun, String> {
    let mut temp = TempCleanup::default();
    match prepare_run_inner(req, &mut temp) {
        Ok(mut prepared) => {
            prepared.temp = temp;
            Ok(prepared)
        }
        Err(e) => {
            cleanup_temp(&mut temp);
            Err(e)
        }
    }
}

fn prepare_run_inner(
    req: &RecordingRequest,
    temp: &mut TempCleanup,
) -> Result<PreparedRun, String> {
    request::validate_request(req)?;

    let hlae_exe = PathBuf::from(req.hlae.exe.trim());
    let hlae_dir = PathBuf::from(req.hlae.dir.trim());
    let ffmpeg = PathBuf::from(req.ffmpeg.path.trim());
    let cs2_root = PathBuf::from(req.cs2.dir.trim());
    let cs2_exe = cs2_root
        .join("game")
        .join("bin")
        .join("win64")
        .join("cs2.exe");
    let csgo_dir = request::csgo_dir(req);

    require_file("HLAE.exe", &hlae_exe)?;
    require_dir("HLAE folder", &hlae_dir)?;
    if !hlae_dir.join("x64").join("AfxHookSource2.dll").is_file()
        && !hlae_dir.join("AfxHookSource2.dll").is_file()
    {
        return Err(format!(
            "AfxHookSource2.dll not found next to HLAE: {}",
            hlae_dir.display()
        ));
    }
    require_file("ffmpeg", &ffmpeg)?;
    require_file("cs2.exe", &cs2_exe)?;
    require_dir("csgo folder", &csgo_dir)?;

    // Fresh run/work dir: create it and clear stale parts from an earlier attempt.
    let work_dir = PathBuf::from(req.work_dir.trim());
    fs::create_dir_all(&work_dir)
        .map_err(|e| format!("cannot create workDir {}: {e}", work_dir.display()))?;
    let parts_dir = work_dir.join("parts");
    if parts_dir.is_dir() {
        fs::remove_dir_all(&parts_dir)
            .map_err(|e| format!("cannot clear parts dir {}: {e}", parts_dir.display()))?;
    }
    fs::create_dir_all(&parts_dir)
        .map_err(|e| format!("cannot create parts dir {}: {e}", parts_dir.display()))?;
    let raw_dir = work_dir.join("raw");
    if req.options.keep_raw && raw_dir.is_dir() {
        fs::remove_dir_all(&raw_dir)
            .map_err(|e| format!("cannot clear raw dir {}: {e}", raw_dir.display()))?;
    }

    write_ffmpeg_ini(&hlae_dir, req.ffmpeg.path.trim())?;

    // Demo paths: inside csgoDir use relative playdemo path; outside link/copy into csgoDir/demolab_tmp.
    let csgo_canon = fs::canonicalize(&csgo_dir)
        .map_err(|e| format!("cannot resolve csgo folder {}: {e}", csgo_dir.display()))?;
    let csgo_canon_s = csgo_canon.to_string_lossy().into_owned();
    let tmp_dir = csgo_dir.join("demolab_tmp");
    let mut demos: HashMap<String, String> = HashMap::new();
    let mut prepared_by_canon: HashMap<String, String> = HashMap::new();
    let mut created_seen: HashSet<PathBuf> = HashSet::new();

    for job in &req.jobs {
        if demos.contains_key(&job.demo_path) {
            continue;
        }
        let demo_path = PathBuf::from(&job.demo_path);
        require_file("demo", &demo_path)?;
        let demo_canon = fs::canonicalize(&demo_path)
            .map_err(|e| format!("cannot resolve demo {}: {e}", demo_path.display()))?;

        let demo_canon_s = demo_canon.to_string_lossy().into_owned();
        if let Some(play) = request::relative_inside_csgo(&csgo_canon_s, &demo_canon_s) {
            demos.insert(job.demo_path.clone(), play);
            continue;
        }

        let canonical_key = demo_canon.to_string_lossy().into_owned();
        if let Some(play) = prepared_by_canon.get(&canonical_key) {
            demos.insert(job.demo_path.clone(), play.clone());
            continue;
        }

        fs::create_dir_all(&tmp_dir)
            .map_err(|e| format!("cannot create {}: {e}", tmp_dir.display()))?;
        temp.dir = Some(tmp_dir.clone());
        // Run-owned filename: never delete or replace a pre-existing file at a deterministic path.
        let base_name = request::temp_demo_filename_for_run(&job.demo_path, &req.run_id);
        let base_stem = base_name.strip_suffix(".dem").unwrap_or(&base_name);
        let mut created: Option<(String, PathBuf)> = None;
        for attempt in 1..=64u32 {
            let filename = if attempt == 1 {
                base_name.clone()
            } else {
                format!("{base_stem}-{attempt}.dem")
            };
            let target = tmp_dir.join(&filename);
            if fs::symlink_metadata(&target).is_ok() {
                continue;
            }
            match fs::hard_link(&demo_path, &target) {
                Ok(()) => {
                    created = Some((filename, target));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => {
                    let mut src = fs::File::open(&demo_path)
                        .map_err(|e| format!("cannot open demo {}: {e}", demo_path.display()))?;
                    let mut dst = match fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                    {
                        Ok(f) => f,
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(e) => {
                            return Err(format!(
                                "cannot copy demo {} to {}: {e}",
                                demo_path.display(),
                                target.display()
                            ));
                        }
                    };
                    if let Err(e) = std::io::copy(&mut src, &mut dst) {
                        let _ = fs::remove_file(&target);
                        return Err(format!(
                            "cannot copy demo {} to {}: {e}",
                            demo_path.display(),
                            target.display()
                        ));
                    }
                    created = Some((filename, target));
                    break;
                }
            }
        }
        let Some((filename, target)) = created else {
            return Err(format!(
                "cannot find a free temporary demo path for {} in {} (owned files are never overwritten)",
                Path::new(&job.demo_path).display(),
                tmp_dir.display()
            ));
        };
        if created_seen.insert(target.clone()) {
            temp.files.push(target.clone());
        }
        let play = request::temp_demo_play_path(&filename);
        prepared_by_canon.insert(canonical_key, play.clone());
        demos.insert(job.demo_path.clone(), play);
    }

    let stamp = request::sanitize_stamp(&req.run_id);
    let mut mapped = request::build_engine_job(req, &demos, &stamp)?;
    let mut warnings = std::mem::take(&mut mapped.warnings);
    apply_pov_fallback(req, &mut mapped.job, &mut warnings);
    prepare_hud_frames(req, &mut mapped.job, &mut warnings);
    Ok(PreparedRun {
        run_id: req.run_id.clone(),
        job_json: mapped.job,
        clips: mapped.clips,
        parts_dir: mapped.parts_dir,
        temp: TempCleanup::default(),
        warnings,
    })
}

fn clip_mut(job: &mut Value, idx: usize) -> Option<&mut Value> {
    job.get_mut("clips")?.as_array_mut()?.get_mut(idx)
}

// Maps request-flat clip indexes to their position in the engine job's recording-ordered clips.
// Clips carry `partIndex` from the pass planner; synthetic/legacy jobs without it fall back to
// the array position (identity mapping, preserving old behavior).
fn flat_clip_positions(job: &Value, flat_count: usize) -> Vec<usize> {
    let mut pos: Vec<Option<usize>> = vec![None; flat_count];
    if let Some(clips) = job.get("clips").and_then(Value::as_array) {
        for (idx, clip) in clips.iter().enumerate() {
            let flat = clip
                .get("partIndex")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(idx);
            if flat < flat_count && pos[flat].is_none() {
                pos[flat] = Some(idx);
            }
        }
    }
    pos.into_iter()
        .enumerate()
        .map(|(flat, p)| p.unwrap_or(flat))
        .collect()
}

fn set_clip_fx(clip: &mut Value, key: &str, value: Value) {
    let Some(obj) = clip.as_object_mut() else {
        return;
    };
    let fx = obj.entry("fx".to_string()).or_insert_with(|| json!({}));
    if !fx.is_object() {
        *fx = json!({});
    }
    if let Some(f) = fx.as_object_mut() {
        f.insert(key.to_string(), value);
    }
}

fn effective_hud(job: &Value, idx: usize) -> String {
    job["clips"][idx]["fx"]["hud"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| job["hud"].as_str().unwrap_or("full").to_string())
}

fn effective_keys(job: &Value, idx: usize) -> bool {
    job["clips"][idx]["fx"]["keys"]
        .as_bool()
        .unwrap_or_else(|| job["keys"].as_bool().unwrap_or(false))
}

fn fallback_hud_keys(job: &mut Value, positions: &[usize], flat: usize) {
    let pos = positions.get(flat).copied().unwrap_or(flat);
    let hud = effective_hud(job, pos);
    let keys = effective_keys(job, pos);
    if let Some(clip) = clip_mut(job, pos) {
        if hud == "match" {
            set_clip_fx(clip, "hud", json!("full"));
        }
        if keys {
            set_clip_fx(clip, "keys", json!(false));
        }
    }
}

// "As in game" HUD needs the patched HLAE hook; never use the network for it. Degrade to full HUD with a warning.
fn apply_pov_fallback(req: &RecordingRequest, job: &mut Value, warnings: &mut Vec<String>) {
    let reason = match clipforge_core::rec::pov::availability() {
        Ok(_) => return,
        Err(e) => e,
    };
    let flat_count = req.jobs.iter().map(|j| j.clips.len()).sum::<usize>();
    let positions = flat_clip_positions(job, flat_count);
    let mut idx = 0usize;
    for rj in &req.jobs {
        for rc in &rj.clips {
            let pos = positions.get(idx).copied().unwrap_or(idx);
            if effective_hud(job, pos) == "game" {
                warnings.push(format!(
                    "job {} clip {}: hud \"game\" needs the patched HLAE hook with mirv_pov (pov/AfxHookSource2.dll) ({reason}); falling back to \"full\" HUD",
                    rj.id, rc.id
                ));
                if let Some(clip) = clip_mut(job, pos) {
                    set_clip_fx(clip, "hud", json!("full"));
                }
            }
            idx += 1;
        }
    }
    // no clip uses the game HUD hook anymore: keep the job-wide baseline away from it too
    if job["hud"].as_str() == Some("game") {
        job["hud"] = json!("full");
    }
}

// Clips with match HUD or the keys overlay need frames from scripts/hud.cjs (optional Node/parser helper).
// If the helper is missing or fails, fall back explicitly instead of silently recording the wrong HUD.
fn prepare_hud_frames(req: &RecordingRequest, job: &mut Value, warnings: &mut Vec<String>) {
    let width = req.hlae.width;
    let height = req.hlae.height;
    let flat_count = req.jobs.iter().map(|j| j.clips.len()).sum::<usize>();
    let positions = flat_clip_positions(job, flat_count);
    let work = Path::new(req.work_dir.trim())
        .join(".clipforge_tmp")
        .join(request::sanitize_stamp(&req.run_id));
    let mut base = 0usize;
    for rj in &req.jobs {
        let count = rj.clips.len();
        let start_idx = base;
        base += count;
        let needing: Vec<usize> = (start_idx..start_idx + count)
            .filter(|&i| {
                let pos = positions.get(i).copied().unwrap_or(i);
                effective_hud(job, pos) == "match" || effective_keys(job, pos)
            })
            .collect();
        if needing.is_empty() {
            continue;
        }
        let steamid = rj
            .player
            .steamid
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string();
        let mut failure: Option<String> = None;
        let mut states: Vec<Value> = Vec::new();
        if steamid.is_empty() {
            failure = Some("player.steamid is missing".into());
        } else {
            let mut modes: Vec<&str> = Vec::new();
            if needing.iter().any(|&i| {
                let pos = positions.get(i).copied().unwrap_or(i);
                effective_hud(job, pos) == "match"
            }) {
                modes.push("hud");
            }
            if needing.iter().any(|&i| {
                let pos = positions.get(i).copied().unwrap_or(i);
                effective_keys(job, pos)
            }) {
                modes.push("keys");
            }
            let ranges: Vec<[u32; 2]> = needing
                .iter()
                .map(|&i| {
                    let c = &rj.clips[i - start_idx];
                    [c.start_tick, c.end_tick]
                })
                .collect();
            let ranges_json = serde_json::to_string(&ranges).unwrap_or_else(|_| "[]".into());
            match clipforge_core::rec::render::parse_hud(
                rj.demo_path.clone(),
                steamid,
                ranges_json,
                Some(modes.join(",")),
            ) {
                Ok(raw) => match serde_json::from_str::<Vec<Value>>(&raw) {
                    Ok(v) if v.len() >= needing.len() => states = v,
                    Ok(v) => {
                        failure = Some(format!(
                            "HUD helper returned {} states for {} clips",
                            v.len(),
                            needing.len()
                        ));
                    }
                    Err(e) => failure = Some(format!("HUD response parse failed: {e}")),
                },
                Err(e) => failure = Some(e.trim().to_string()),
            }
        }
        if let Some(reason) = failure {
            warnings.push(format!(
                "job {}: HUD/keys helper unavailable or failed ({reason}); falling back from match HUD to full HUD and disabling keys for {} clip(s)",
                rj.id,
                needing.len()
            ));
            for &i in &needing {
                fallback_hud_keys(job, &positions, i);
            }
            continue;
        }
        for (k, &i) in needing.iter().enumerate() {
            let rel = i - start_idx;
            let clip_spec = &rj.clips[rel];
            let pos = positions.get(i).copied().unwrap_or(i);
            let mut state = states.get(k).cloned().unwrap_or(Value::Null);
            let hud = effective_hud(job, pos);
            let keys = effective_keys(job, pos);
            if !keys && let Some(o) = state.as_object_mut() {
                o.insert("keys".into(), Value::Null);
            }
            // HUD frames are named by request-flat index; core reads them via clip.partIndex.
            let dir = work.join(format!("hud_{i}"));
            let _ = fs::remove_dir_all(&dir);
            let end = Some(clip_spec.end_tick.saturating_sub(clip_spec.start_tick) as f64 / 64.0);
            let panels = hud == "match";
            if let Err(err) = clipforge_core::hud::render_frames(
                &state,
                clip_spec.start_tick as i64,
                width,
                height,
                &dir,
                end,
                panels,
                &|| false,
            ) {
                warnings.push(format!(
                    "job {} clip {}: HUD frame rendering failed ({err}); falling back from match HUD to full HUD and disabling keys",
                    rj.id, clip_spec.id
                ));
                let _ = fs::remove_dir_all(&dir);
                fallback_hud_keys(job, &positions, i);
            }
        }
    }
}

// Registers the packaged `pov/` hook next to the sidecar executable (core falls back to dev
// `res/pov` when this is absent). Local-only; never uses the network.
pub fn configure_pov_dir() {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        let pov = dir.join("pov");
        if pov.is_dir() {
            clipforge_core::rec::pov::set_pov_dir(pov);
        }
    }
}

// Applies request-specific helper paths to core globals; all are optional and never required for POV.
pub fn configure_core_helpers(req: &RecordingRequest) -> Vec<String> {
    let mut warnings = Vec::new();
    let ffmpeg = PathBuf::from(req.ffmpeg.path.trim());
    clipforge_core::rec::ffmpeg::set_explicit_path(Some(ffmpeg));

    let mut node_exe: Option<PathBuf> = None;
    let mut parser_dir: Option<PathBuf> = None;
    if let Some(node) = &req.node {
        if let Some(p) = node
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let exe = PathBuf::from(p);
            if exe.is_file() {
                node_exe = Some(exe);
            } else {
                warnings.push(format!(
                    "node helper not found, ignoring: {}",
                    exe.display()
                ));
            }
        }
        if let Some(p) = node
            .parser_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let dir = PathBuf::from(p);
            if dir.join("scripts").is_dir() {
                parser_dir = Some(dir);
            } else {
                warnings.push(format!(
                    "parser helper folder not usable, ignoring: {}",
                    dir.display()
                ));
            }
        }
    }
    clipforge_core::rec::render::set_node_exe(node_exe);
    match parser_dir {
        Some(dir) => clipforge_core::rec::render::set_parser_dir(dir),
        None => clipforge_core::rec::render::clear_parser_dir(),
    }
    // POV hook resources are optional (only needed for hud="game"/camera features); use them only when present.
    configure_pov_dir();
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fraglight_engine_{name}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct Env {
        root: PathBuf,
        hlae_exe: PathBuf,
        hlae_dir: PathBuf,
        ffmpeg: PathBuf,
        cs2_dir: PathBuf,
        csgo_dir: PathBuf,
        inside_demo: PathBuf,
        outside_demo: PathBuf,
        work_dir: PathBuf,
    }

    impl Env {
        fn new(name: &str) -> Env {
            let root = temp_root(name);
            let hlae_dir = root.join("hlae");
            fs::create_dir_all(hlae_dir.join("x64")).unwrap();
            let hlae_exe = hlae_dir.join("HLAE.exe");
            fs::write(&hlae_exe, b"hlae").unwrap();
            fs::write(hlae_dir.join("x64").join("AfxHookSource2.dll"), b"dll").unwrap();
            let ffmpeg = root.join("ffmpeg.exe");
            fs::write(&ffmpeg, b"ffmpeg").unwrap();
            let cs2_dir = root.join("cs2");
            let win64 = cs2_dir.join("game").join("bin").join("win64");
            fs::create_dir_all(&win64).unwrap();
            fs::write(win64.join("cs2.exe"), b"cs2").unwrap();
            let csgo_dir = cs2_dir.join("game").join("csgo");
            fs::create_dir_all(csgo_dir.join("demos")).unwrap();
            let inside_demo = csgo_dir.join("demos").join("inside demo.dem");
            fs::write(&inside_demo, b"inside").unwrap();
            let outside_dir = root.join("demos");
            fs::create_dir_all(&outside_dir).unwrap();
            let outside_demo = outside_dir.join("outside demo.dem");
            fs::write(&outside_demo, b"outside").unwrap();
            let work_dir = root.join("work");
            Env {
                root,
                hlae_exe,
                hlae_dir,
                ffmpeg,
                cs2_dir,
                csgo_dir,
                inside_demo,
                outside_demo,
                work_dir,
            }
        }

        fn request_json(&self) -> Value {
            let steamid = (request::STEAM64_BASE + 42).to_string();
            json!({
                "runId": "run-1",
                "workDir": self.work_dir.to_string_lossy(),
                "hlae": {
                    "exe": self.hlae_exe.to_string_lossy(),
                    "dir": self.hlae_dir.to_string_lossy(),
                    "width": 1280, "height": 960, "fps": 60
                },
                "ffmpeg": { "path": self.ffmpeg.to_string_lossy() },
                "cs2": {
                    "dir": self.cs2_dir.to_string_lossy(),
                    "csgoDir": self.csgo_dir.to_string_lossy()
                },
                "options": {
                    "autoStart": true, "closeRunningCs2": false, "hud": "full", "xray": true,
                    "setupCommands": ["cl_drawhud 1"]
                },
                "jobs": [
                    {
                        "id": "job-1",
                        "demoPath": self.inside_demo.to_string_lossy(),
                        "player": {
                            "steamid": "76561198000000000", "name": "Alpha", "slot": 3, "accountId": 123
                        },
                        "clips": [
                            { "id": "clip-a", "round": 7, "startTick": 1000, "endTick": 2000,
                              "killTicks": [1200] },
                            { "id": "clip-b", "round": 8, "startTick": 3000, "endTick": 4000,
                              "kills": [{ "tick": 3200 }] }
                        ]
                    },
                    {
                        "id": "job-2",
                        "demoPath": self.outside_demo.to_string_lossy(),
                        "player": { "steamid": steamid, "name": "KÁZSÉ♿♿", "slot": 0 },
                        "clips": [
                            { "id": "clip-c", "round": 1, "startTick": 500, "endTick": 900 }
                        ]
                    }
                ]
            })
        }
    }

    #[test]
    fn prepares_ini_work_dir_and_demo_paths() {
        let env = Env::new("prep");
        let req: RecordingRequest = serde_json::from_value(env.request_json()).unwrap();
        let mut prepared = prepare_run(&req).unwrap();

        // ffmpeg.ini is written into the HLAE folder from the supplied ffmpeg path
        let ini = fs::read_to_string(env.hlae_dir.join("ffmpeg").join("ffmpeg.ini")).unwrap();
        assert_eq!(
            ini,
            format!("[Ffmpeg]\r\nPath={}\r\n", env.ffmpeg.to_string_lossy())
        );
        assert!(env.work_dir.join("parts").is_dir());

        // job mapping: multi-job flattening, partsDir, paths
        let job = &prepared.job_json;
        let want_parts = env.work_dir.join("parts").to_string_lossy().into_owned();
        let want_out = env.work_dir.to_string_lossy().into_owned();
        assert_eq!(job["partsDir"].as_str(), Some(want_parts.as_str()));
        assert_eq!(job["out"].as_str(), Some(want_out.as_str()));
        assert_eq!(job["merge"], false);
        assert_eq!(job["autoStart"], true);
        assert_eq!(job["fixDemo"], false);
        assert_eq!(job["setupCommands"], json!(["cl_drawhud 1"]));
        let clips = job["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 3);
        // first job's demo lives inside csgoDir -> relative, no .dem, forward slashes
        assert_eq!(clips[0]["demo"], "demos/inside demo");
        assert_eq!(clips[1]["demo"], "demos/inside demo");
        assert_eq!(job["demo"], "demos/inside demo");
        // second job's demo was linked/copied into demolab_tmp with a deterministic playdemo path
        let outside_play = clips[2]["demo"].as_str().unwrap();
        assert!(
            outside_play.starts_with("demolab_tmp/outside_demo-"),
            "{outside_play}"
        );
        assert!(!outside_play.ends_with(".dem"));
        assert_eq!(prepared.temp.files.len(), 1);
        let linked = prepared.temp.files[0].clone();
        assert!(linked.is_file());
        assert_eq!(
            linked,
            env.csgo_dir.join("demolab_tmp").join(format!(
                "{}.dem",
                outside_play.trim_start_matches("demolab_tmp/")
            ))
        );
        let expected_tmp_dir = env.csgo_dir.join("demolab_tmp");
        assert_eq!(
            prepared.temp.dir.as_deref(),
            Some(expected_tmp_dir.as_path())
        );
        assert_eq!(
            prepared.clips.iter().map(|c| c.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(
            prepared.parts_dir,
            env.work_dir.join("parts").to_string_lossy().into_owned()
        );
        assert_eq!(job["clips"][2]["accountId"], 42);
        assert_eq!(job["clips"][2]["slot"], 0);

        // terminal cleanup removes only the link/copy the sidecar made and the now-empty temp dir
        cleanup_temp(&mut prepared.temp);
        assert!(!linked.exists());
        assert!(!env.csgo_dir.join("demolab_tmp").exists());
        assert!(env.inside_demo.exists());
        let _ = fs::remove_dir_all(&env.root);
    }

    #[test]
    fn rejects_missing_required_files_with_clear_errors() {
        let env = Env::new("missing");
        let mut req: RecordingRequest = serde_json::from_value(env.request_json()).unwrap();
        req.hlae.exe = env.root.join("no_hlae.exe").to_string_lossy().into_owned();
        let err = prepare_run(&req).err().expect("must fail");
        assert!(err.contains("HLAE.exe not found"), "{err}");

        req.hlae.exe = env.hlae_exe.to_string_lossy().into_owned();
        req.ffmpeg.path = env
            .root
            .join("no_ffmpeg.exe")
            .to_string_lossy()
            .into_owned();
        let err = prepare_run(&req).err().expect("must fail");
        assert!(err.contains("ffmpeg not found"), "{err}");

        req.ffmpeg.path = env.ffmpeg.to_string_lossy().into_owned();
        req.cs2.dir = env.root.join("no_cs2").to_string_lossy().into_owned();
        let err = prepare_run(&req).err().expect("must fail");
        assert!(err.contains("cs2.exe not found"), "{err}");

        req.cs2.dir = env.cs2_dir.to_string_lossy().into_owned();
        req.jobs[0].demo_path = env.root.join("no_demo.dem").to_string_lossy().into_owned();
        let err = prepare_run(&req).err().expect("must fail");
        assert!(err.contains("demo not found"), "{err}");
        let _ = fs::remove_dir_all(&env.root);
    }

    #[test]
    fn hud_helper_fallback_sets_full_hud_disables_keys_and_warns() {
        let req: RecordingRequest = serde_json::from_value(json!({
            "runId": "hud-fallback",
            "workDir": "/tmp/w",
            "hlae": { "exe": "h", "dir": "d", "width": 1280, "height": 960, "fps": 60 },
            "ffmpeg": { "path": "f" },
            "cs2": { "dir": "c" },
            "jobs": [{
                "id": "job-1",
                "demoPath": "x.dem",
                "player": { "name": "A", "slot": 1 },
                "clips": [
                    { "id": "clip-a", "round": 1, "startTick": 10, "endTick": 20,
                      "preset": { "effects": { "hud": "match", "keys": true } } },
                    { "id": "clip-b", "round": 2, "startTick": 30, "endTick": 40,
                      "preset": { "effects": { "hud": "killfeed" } } }
                ]
            }]
        }))
        .unwrap();
        // missing player.steamid forces the helper-failure path without spawning Node
        let mut job = json!({
            "hud": "full", "keys": false,
            "clips": [
                { "fx": { "hud": "match", "keys": true } },
                { "fx": { "hud": "killfeed" } }
            ]
        });
        let mut warnings = Vec::new();
        prepare_hud_frames(&req, &mut job, &mut warnings);
        assert_eq!(job["clips"][0]["fx"]["hud"], "full");
        assert_eq!(job["clips"][0]["fx"]["keys"], false);
        assert_eq!(job["clips"][1]["fx"]["hud"], "killfeed");
        assert!(job["clips"][1]["fx"].get("keys").is_none());
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("HUD/keys helper unavailable or failed")),
            "{warnings:?}"
        );
    }

    #[test]
    fn hud_fallback_uses_part_index_after_planner_reorder() {
        let req: RecordingRequest = serde_json::from_value(json!({
            "runId": "hud-reorder",
            "workDir": "/tmp/w",
            "hlae": { "exe": "h", "dir": "d", "width": 1280, "height": 960, "fps": 60 },
            "ffmpeg": { "path": "f" },
            "cs2": { "dir": "c" },
            "jobs": [{
                "id": "job-1",
                "demoPath": "x.dem",
                "player": { "name": "A", "slot": 1 },
                "clips": [
                    { "id": "clip-a", "round": 1, "startTick": 10, "endTick": 20,
                      "preset": { "effects": { "hud": "match", "keys": true } } },
                    { "id": "clip-b", "round": 2, "startTick": 30, "endTick": 40,
                      "preset": { "effects": { "hud": "killfeed" } } }
                ]
            }]
        }))
        .unwrap();
        // recording order is reordered by the pass planner: flat 1 first, then flat 0
        let mut job = json!({
            "hud": "full", "keys": false,
            "clips": [
                { "partIndex": 1, "fx": { "hud": "killfeed" } },
                { "partIndex": 0, "fx": { "hud": "match", "keys": true } }
            ]
        });
        let mut warnings = Vec::new();
        prepare_hud_frames(&req, &mut job, &mut warnings);
        assert_eq!(job["clips"][0]["fx"]["hud"], "killfeed");
        assert!(job["clips"][0]["fx"].get("keys").is_none());
        assert_eq!(job["clips"][1]["fx"]["hud"], "full");
        assert_eq!(job["clips"][1]["fx"]["keys"], false);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("HUD/keys helper unavailable or failed")),
            "{warnings:?}"
        );
    }

    #[test]
    fn hud_none_clean_plate_needs_no_helper_and_keeps_clean_on_keys_fallback() {
        let req: RecordingRequest = serde_json::from_value(json!({
            "runId": "hud-none",
            "workDir": "/tmp/w",
            "hlae": { "exe": "h", "dir": "d", "width": 1280, "height": 960, "fps": 60 },
            "ffmpeg": { "path": "f" },
            "cs2": { "dir": "c" },
            "jobs": [{
                "id": "job-1",
                "demoPath": "x.dem",
                "player": { "name": "A", "slot": 1 },
                "clips": [
                    { "id": "clip-a", "round": 1, "startTick": 10, "endTick": 20,
                      "preset": { "effects": { "hud": "none" } } },
                    { "id": "clip-b", "round": 2, "startTick": 30, "endTick": 40,
                      "preset": { "effects": { "hud": "none", "keys": true } } }
                ]
            }]
        }))
        .unwrap();
        // missing player.steamid forces the helper-failure path for the keys clip only
        let mut job = json!({
            "hud": "full", "keys": false,
            "clips": [
                { "clean": true, "fx": { "hud": "none" } },
                { "clean": true, "fx": { "hud": "none", "keys": true } }
            ]
        });
        let mut warnings = Vec::new();
        prepare_hud_frames(&req, &mut job, &mut warnings);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("HUD/keys helper unavailable or failed")
                && warnings[0].contains("1 clip(s)"),
            "{warnings:?}"
        );
        // hud:"none" is preserved (never rewritten to full) and the clean flag stays set
        assert_eq!(job["clips"][0]["fx"]["hud"], "none");
        assert!(job["clips"][0]["fx"].get("keys").is_none());
        assert_eq!(job["clips"][0]["clean"], true);
        assert_eq!(job["clips"][1]["fx"]["hud"], "none");
        assert_eq!(job["clips"][1]["fx"]["keys"], false);
        assert_eq!(job["clips"][1]["clean"], true);
    }

    #[test]
    fn prepared_run_plans_passes_keeps_flat_association_and_cleans_temp_links() {
        let env = Env::new("planner");
        let mut req: RecordingRequest = serde_json::from_value(env.request_json()).unwrap();
        // overlap two same-demo clips requested out of start order; clip-a keeps a camera fallback warning
        req.jobs[0].clips[0].start_tick = 3000;
        req.jobs[0].clips[0].end_tick = 5000;
        req.jobs[0].clips[1].start_tick = 3500;
        req.jobs[0].clips[1].end_tick = 4500;
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "death-orbit",
            "camera": { "mode": "orbit", "anchor": "last-kill", "target": "victim" }
        }));
        let mut prepared = prepare_run(&req).unwrap();
        let clips = prepared.job_json["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 3);
        // clip-a (flat 0, pass 0) then clip-b (flat 1, pass 1 overlap), then outside demo clip-c (flat 2, pass 2)
        assert_eq!(clips[0]["partIndex"], 0);
        assert_eq!(clips[0]["pass"], 0);
        assert!(clips[0].get("inserts").is_none());
        assert_eq!(clips[1]["partIndex"], 1);
        assert_eq!(clips[1]["pass"], 1);
        assert_eq!(clips[1]["splitReason"], "overlap");
        assert_eq!(clips[2]["partIndex"], 2);
        assert_eq!(clips[2]["pass"], 2);
        // result refs stay request-flat and camera metadata stays associated with clip-a
        assert_eq!(
            prepared.clips.iter().map(|c| c.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(prepared.clips[0].clip_id, "clip-a");
        assert!(prepared.clips[0].camera.is_some());
        assert_eq!(prepared.clips[0].pass, Some(0));
        assert_eq!(prepared.clips[1].clip_id, "clip-b");
        assert!(prepared.clips[1].camera.is_none());
        assert_eq!(prepared.clips[1].split_reason.as_deref(), Some("overlap"));
        assert_eq!(prepared.clips[2].pass, Some(2));
        assert!(
            prepared.warnings.iter().any(|w| w.contains("pass planner")
                && w.contains("clip-b")
                && w.contains("overlap")),
            "{:?}",
            prepared.warnings
        );
        assert!(
            prepared
                .warnings
                .iter()
                .any(|w| w.contains("job-1 clip clip-a") && w.contains("falling back to POV")),
            "{:?}",
            prepared.warnings
        );
        // temp demo link and cleanup behavior unchanged after planning
        assert_eq!(prepared.temp.files.len(), 1);
        let linked = prepared.temp.files[0].clone();
        assert!(linked.is_file());
        cleanup_temp(&mut prepared.temp);
        assert!(!linked.exists());
        assert!(!env.csgo_dir.join("demolab_tmp").exists());
        assert!(env.inside_demo.exists());
        let _ = fs::remove_dir_all(&env.root);
    }

    #[test]
    fn camera_fallback_warning_surfaces_in_prepared_run() {
        let env = Env::new("camera-warn");
        let mut req: RecordingRequest = serde_json::from_value(env.request_json()).unwrap();
        req.jobs[0].clips[0].preset = Some(json!({
            "id": "death-orbit",
            "camera": { "mode": "orbit", "anchor": "last-kill", "target": "victim" }
        }));
        // no cameraAnchors: plan fails soft, the warning is carried into the run warnings and metadata
        let prepared = prepare_run(&req).unwrap();
        assert!(
            prepared
                .warnings
                .iter()
                .any(|w| w.contains("job-1 clip clip-a") && w.contains("falling back to POV")),
            "{:?}",
            prepared.warnings
        );
        assert!(prepared.job_json["clips"][0].get("inserts").is_none());
        let cam = prepared.clips[0].camera.as_ref().expect("camera metadata");
        assert_eq!(cam["used"], false);
        assert_eq!(cam["fallback"], true);
        assert_eq!(cam["take"], "pov");
        assert!(cam["warnings"].as_array().is_some_and(|w| !w.is_empty()));
        let _ = fs::remove_dir_all(&env.root);
    }

    #[test]
    fn pov_hook_hash_mismatch_is_reported_unavailable_with_warning() {
        let root = temp_root("pov-hash");
        let bad = root.join("AfxHookSource2.dll");
        fs::write(&bad, b"tampered").unwrap();
        let err = clipforge_core::rec::pov::verify_hook_file(&bad).unwrap_err();
        assert!(err.contains("doesn't match assets/PINS.json"), "{err}");
        let st = clipforge_core::rec::pov::status_at(&bad);
        assert!(!st.available);
        assert!(st.path.is_none());
        assert!(
            st.warning
                .as_deref()
                .is_some_and(|w| w.contains("doesn't match"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_temp_demo_file_is_not_deleted_and_owned_copy_uses_alternate_name() {
        let env = Env::new("temp-own");
        let tmp_dir = env.csgo_dir.join("demolab_tmp");
        fs::create_dir_all(&tmp_dir).unwrap();
        let foreign_name =
            request::temp_demo_filename_for_run(&env.outside_demo.to_string_lossy(), "run-1");
        let foreign = tmp_dir.join(&foreign_name);
        fs::write(&foreign, b"foreign-run").unwrap();

        let req: RecordingRequest = serde_json::from_value(env.request_json()).unwrap();
        let mut prepared = prepare_run(&req).unwrap();
        // foreign file is untouched
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "foreign-run");
        // sidecar created a different run-owned copy (suffix -2) and tracks only its own path
        assert_eq!(prepared.temp.files.len(), 1);
        let owned = prepared.temp.files[0].clone();
        assert_ne!(owned, foreign);
        assert!(owned.is_file());
        let outside_play = prepared
            .clips
            .iter()
            .find(|c| c.clip_id == "clip-c")
            .map(|_| {
                prepared.job_json["clips"][2]["demo"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .unwrap();
        assert!(
            outside_play.starts_with("demolab_tmp/outside_demo-"),
            "{outside_play}"
        );
        assert_ne!(
            outside_play,
            format!("demolab_tmp/{}", foreign_name.trim_end_matches(".dem"))
        );

        cleanup_temp(&mut prepared.temp);
        assert!(!owned.exists());
        assert!(foreign.exists());
        assert!(tmp_dir.exists(), "dir with foreign file stays");
        let _ = fs::remove_dir_all(&env.root);
    }

    #[test]
    fn write_ffmpeg_ini_creates_ffmpeg_folder_and_crlf_body() {
        let root = temp_root("ini");
        let hlae = root.join("hlae");
        fs::create_dir_all(&hlae).unwrap();
        write_ffmpeg_ini(&hlae, " C:\\tools\\ffmpeg.exe ").unwrap();
        let got = fs::read_to_string(hlae.join("ffmpeg").join("ffmpeg.ini")).unwrap();
        assert_eq!(got, "[Ffmpeg]\r\nPath=C:\\tools\\ffmpeg.exe\r\n");
        let _ = fs::remove_dir_all(&root);
    }
}
