//! Filesystem/startup preparation: validate required paths, fresh work dir, ffmpeg.ini in the HLAE
//! folder, demo path prep (hardlink/copy under csgoDir/demolab_tmp) and cleanup of files we created.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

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
        let filename = request::temp_demo_filename(&job.demo_path);
        let target = tmp_dir.join(&filename);
        if fs::symlink_metadata(&target).is_ok() {
            let _ = fs::remove_file(&target);
        }
        if fs::hard_link(&demo_path, &target).is_err() {
            fs::copy(&demo_path, &target).map_err(|e| {
                format!(
                    "cannot copy demo {} to {}: {e}",
                    demo_path.display(),
                    target.display()
                )
            })?;
        }
        if created_seen.insert(target.clone()) {
            temp.files.push(target.clone());
        }
        let play = request::temp_demo_play_path(&filename);
        prepared_by_canon.insert(canonical_key, play.clone());
        demos.insert(job.demo_path.clone(), play);
    }

    let stamp = request::sanitize_stamp(&req.run_id);
    let mapped = request::build_engine_job(req, &demos, &stamp)?;
    Ok(PreparedRun {
        run_id: req.run_id.clone(),
        job_json: mapped.job,
        clips: mapped.clips,
        parts_dir: mapped.parts_dir,
        temp: TempCleanup::default(),
        warnings: Vec::new(),
    })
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
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        let pov = dir.join("pov");
        if pov.is_dir() {
            clipforge_core::rec::pov::set_pov_dir(pov);
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
