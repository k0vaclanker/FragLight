//! fraglight-engine: headless sidecar for the FragLight recording engine.
//! Protocol: newline-delimited JSON requests on stdin, responses/events on stdout, diagnostics on stderr.
//! Recording paths never use the network or auto-download/update: HLAE/FFmpeg/CS2 paths are
//! supplied by the caller. Only explicit `assets.check`/`assets.update` may use the network.
#![recursion_limit = "256"]
mod assets;
mod camera;
mod planner;
mod prep;
mod preset;
mod protocol;
mod request;

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use clipforge_core::rec::host::{Ev, Sink};
use serde_json::{Value, json};

use prep::PreparedRun;
use protocol::Request;
use request::RecordingRequest;

type SharedTemp = Arc<Mutex<prep::TempCleanup>>;
type ActiveState = Arc<Mutex<Option<ActiveRun>>>;

#[derive(Clone)]
struct Emitter {
    out: Arc<Mutex<io::Stdout>>,
}

impl Emitter {
    fn new() -> Self {
        Emitter {
            out: Arc::new(Mutex::new(io::stdout())),
        }
    }

    // One complete JSON object per line, flushed immediately. Stdout is protocol-only.
    fn line(&self, value: &Value) {
        let line = match serde_json::to_string(value) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("fraglight-engine: cannot serialize protocol message: {e}");
                return;
            }
        };
        let mut out = match self.out.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        let res = (|| -> io::Result<()> {
            writeln!(&mut *out, "{line}")?;
            out.flush()
        })();
        if let Err(e) = res {
            eprintln!("fraglight-engine: stdout write failed: {e}");
        }
    }
}

struct GateState {
    open: bool,
    closed: bool,
    pending: Vec<Value>,
}

// Keeps events emitted during the synchronous start call queued until the response is written, and
// guarantees at most one terminal event and nothing after it.
#[derive(Clone)]
struct Gate {
    emitter: Emitter,
    state: Arc<Mutex<GateState>>,
}

impl Gate {
    fn new(emitter: Emitter) -> Self {
        Gate {
            emitter,
            state: Arc::new(Mutex::new(GateState {
                open: false,
                closed: false,
                pending: Vec::new(),
            })),
        }
    }

    fn send(&self, value: Value) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        if st.closed {
            return;
        }
        if st.open {
            self.emitter.line(&value);
        } else {
            st.pending.push(value);
        }
    }

    fn send_terminal(&self, value: Value) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        if st.closed {
            return;
        }
        st.closed = true;
        if st.open {
            self.emitter.line(&value);
        } else {
            st.pending.push(value);
        }
    }

    fn open(&self) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        st.open = true;
        let pending = std::mem::take(&mut st.pending);
        for value in pending {
            self.emitter.line(&value);
        }
    }
}

#[derive(Clone)]
struct ActiveRun {
    run_id: String,
    cancel: Arc<AtomicBool>,
    temp: SharedTemp,
}

struct RunContext {
    run_id: String,
    clips: Vec<request::ClipRef>,
    parts_dir: String,
    gate: Gate,
    terminal: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    warnings: Arc<Mutex<Vec<String>>>,
    temp: SharedTemp,
    active: ActiveState,
}

struct AppState {
    emitter: Emitter,
    active: ActiveState,
}

impl AppState {
    fn new() -> Self {
        AppState {
            emitter: Emitter::new(),
            active: Arc::new(Mutex::new(None)),
        }
    }
}

struct Outcome {
    response: Option<Value>,
    open_gate: Option<Gate>,
    exit: bool,
}

impl Outcome {
    fn response(response: Value) -> Self {
        Outcome {
            response: Some(response),
            open_gate: None,
            exit: false,
        }
    }
}

fn clear_active(active: &ActiveState, run_id: &str) {
    let mut guard = match active.lock() {
        Ok(g) => g,
        Err(poison) => poison.into_inner(),
    };
    if guard.as_ref().is_some_and(|r| r.run_id == run_id) {
        *guard = None;
    }
}

fn cleanup_shared_temp(temp: &SharedTemp) {
    let mut guard = match temp.lock() {
        Ok(g) => g,
        Err(poison) => poison.into_inner(),
    };
    prep::cleanup_temp(&mut guard);
}

enum Terminal {
    Done,
    Error(String),
}

// Builds the `record.done` clip entries in flattened request order. Files are looked up by the
// request flat index (`parts/part_NN.mp4`), which core maps from each clip's explicit `partIndex`
// even when the pass planner reordered or split recording passes.
fn collect_done_clips(parts_dir: &str, clips: &[request::ClipRef]) -> (Vec<Value>, Vec<String>) {
    let mut entries = Vec::with_capacity(clips.len());
    let mut missing = Vec::new();
    for c in clips {
        let path = std::path::Path::new(parts_dir)
            .join(clipforge_core::rec::render::part_file_name(c.index));
        let file_val = if path.is_file() {
            Value::String(path.to_string_lossy().into_owned())
        } else {
            missing.push(format!(
                "missing output for clip {} ({} / {}): {}",
                c.index,
                c.job_id,
                c.clip_id,
                path.display()
            ));
            Value::Null
        };
        entries.push(clip_result_entry(c, file_val));
    }
    (entries, missing)
}

// `record.done` clip entry: the stable {jobId, clipId, index, file} shape plus optional per-clip
// camera plan metadata when a camera preset resolved for the clip (omitted for POV-only clips).
fn clip_result_entry(c: &request::ClipRef, file: Value) -> Value {
    let mut entry = json!({
        "jobId": c.job_id.clone(),
        "clipId": c.clip_id.clone(),
        "index": c.index,
        "file": file,
    });
    if let Some(obj) = entry.as_object_mut() {
        if let Some(cam) = &c.camera {
            obj.insert("camera".into(), cam.clone());
        }
        if let Some(pass) = c.pass {
            obj.insert("pass".into(), json!(pass));
        }
        if let Some(reason) = &c.split_reason {
            obj.insert("splitReason".into(), json!(reason));
        }
    }
    entry
}

fn finish(ctx: &RunContext, terminal: Terminal) {
    if ctx
        .terminal
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    // Temporary demo links/copies are ours only; remove before emitting the terminal event.
    cleanup_shared_temp(&ctx.temp);
    clear_active(&ctx.active, &ctx.run_id);

    if ctx.cancel.load(Ordering::SeqCst) {
        let msg = match &terminal {
            Terminal::Error(m) if !m.trim().is_empty() => m.clone(),
            _ => "render stopped".to_string(),
        };
        ctx.gate
            .send_terminal(protocol::cancelled_event(&ctx.run_id, &msg));
        return;
    }

    match terminal {
        Terminal::Error(msg) => {
            if msg.trim() == "render stopped" {
                ctx.gate
                    .send_terminal(protocol::cancelled_event(&ctx.run_id, &msg));
            } else {
                ctx.gate
                    .send_terminal(protocol::error_event(&ctx.run_id, &msg, false));
            }
        }
        Terminal::Done => {
            let mut warnings = ctx
                .warnings
                .lock()
                .map(|g| (*g).clone())
                .unwrap_or_default();
            let (clips_json, missing_msgs) = collect_done_clips(&ctx.parts_dir, &ctx.clips);
            if !ctx.clips.is_empty() && missing_msgs.len() == ctx.clips.len() {
                ctx.gate.send_terminal(protocol::error_event(
                    &ctx.run_id,
                    "render finished without producing any clip files",
                    false,
                ));
                return;
            }
            for msg in &missing_msgs {
                warnings.push(msg.clone());
                ctx.gate.send(protocol::warning_event(&ctx.run_id, msg));
            }
            ctx.gate
                .send_terminal(protocol::done_event(&ctx.run_id, clips_json, warnings));
        }
    }
}

fn handle_ev(ctx: &RunContext, ev: Ev) {
    match ev {
        Ev::Progress(p) => ctx.gate.send(protocol::progress_event(&ctx.run_id, p)),
        Ev::Warning(msg) => {
            if let Ok(mut list) = ctx.warnings.lock() {
                list.push(msg.clone());
            }
            ctx.gate.send(protocol::warning_event(&ctx.run_id, &msg));
        }
        Ev::Error(msg) => finish(ctx, Terminal::Error(msg)),
        Ev::Done(_out) => finish(ctx, Terminal::Done),
        // Headless sidecar: no overlay window; other UI notifications map to log/warning lines.
        Ev::Overlay(_) => {}
        Ev::Toast(data) => {
            ctx.gate.send(protocol::log_event(
                &ctx.run_id,
                &format!("render finished: {} clip(s)", data.clips.len()),
            ));
        }
        Ev::Note(note) => {
            let msg = format!("{}: {} — {}", note.tag, note.title, note.sub);
            ctx.gate.send(protocol::warning_event(&ctx.run_id, &msg));
        }
        Ev::Download(name, done, total) => {
            ctx.gate.send(protocol::log_event(
                &ctx.run_id,
                &format!("unexpected engine download event: {name} {done:.1}/{total:.1} MB"),
            ));
        }
    }
}

fn start_record(state: &AppState, req: &Request) -> Outcome {
    let id = &req.id;
    let recording: RecordingRequest = match serde_json::from_value(req.params.clone()) {
        Ok(r) => r,
        Err(e) => {
            return Outcome::response(protocol::err(
                id,
                "invalid_request",
                &format!("invalid RecordingRequest: {e}"),
            ));
        }
    };
    if let Err(e) = request::validate_request(&recording) {
        return Outcome::response(protocol::err(id, "invalid_request", &e));
    }
    {
        let busy = match state.active.lock() {
            Ok(g) => g.is_some(),
            Err(poison) => poison.into_inner().is_some(),
        };
        if busy {
            return Outcome::response(protocol::err(
                id,
                "busy",
                "a recording run is already active",
            ));
        }
    }

    // Configure optional helpers (node/parser/pov/ffmpeg globals) before prepare_run, which may render
    // per-clip HUD frames through them when a preset asks for match HUD or the keys overlay.
    let helper_warnings = prep::configure_core_helpers(&recording);
    let mut prepared = match prep::prepare_run(&recording) {
        Ok(p) => p,
        Err(e) => return Outcome::response(protocol::err(id, "start_failed", &e)),
    };
    prepared.warnings.extend(helper_warnings);

    let PreparedRun {
        run_id,
        job_json,
        clips,
        parts_dir,
        temp: temp_cleanup,
        warnings: prep_warnings,
    } = prepared;
    let emitter = state.emitter.clone();
    let gate = Gate::new(emitter);
    let terminal = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let temp: SharedTemp = Arc::new(Mutex::new(temp_cleanup));

    let ctx = Arc::new(RunContext {
        run_id: run_id.clone(),
        clips,
        parts_dir,
        gate: gate.clone(),
        terminal,
        cancel: cancel.clone(),
        warnings,
        temp: temp.clone(),
        active: state.active.clone(),
    });

    // Queue these while the gate is closed: they are flushed after the response, before engine events.
    for w in prep_warnings {
        if let Ok(mut list) = ctx.warnings.lock() {
            list.push(w.clone());
        }
        ctx.gate.send(protocol::warning_event(&run_id, &w));
    }
    ctx.gate.send(protocol::log_event(
        &run_id,
        &format!("render started: {} clip(s)", ctx.clips.len()),
    ));

    // Close an existing CS2 first when allowed; otherwise core returns a clear "CS2 is already running" error.
    if recording.options.close_running_cs2
        && clipforge_core::rec::render::cs2_running()
        && let Err(e) = clipforge_core::rec::render::close_cs2()
    {
        cleanup_shared_temp(&temp);
        return Outcome::response(protocol::err(
            id,
            "start_failed",
            &format!("couldn't close running CS2: {e}"),
        ));
    }

    let active_run = ActiveRun {
        run_id: run_id.clone(),
        cancel: cancel.clone(),
        temp: temp.clone(),
    };
    {
        let mut guard = match state.active.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        *guard = Some(active_run);
    }

    let sink_ctx = ctx.clone();
    let sink: Sink = Arc::new(move |ev: Ev| handle_ev(sink_ctx.as_ref(), ev));
    if let Err(e) = clipforge_core::rec::render::start_render_json(sink, job_json) {
        clear_active(&state.active, &run_id);
        cleanup_shared_temp(&temp);
        return Outcome::response(protocol::err(id, "start_failed", &e));
    }

    Outcome {
        response: Some(protocol::ok(id, json!({ "runId": run_id }))),
        open_gate: Some(gate),
        exit: false,
    }
}

fn cancel_record(state: &AppState, req: &Request) -> Outcome {
    let wanted = req
        .params
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let matched = {
        let guard = match state.active.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        match guard.as_ref() {
            Some(active) if wanted.as_ref().is_none_or(|w| w == &active.run_id) => {
                let newly = !active.cancel.swap(true, Ordering::SeqCst);
                Some(newly)
            }
            _ => None,
        }
    };
    if let Some(newly) = matched {
        clipforge_core::rec::render::cancel_render();
        // Core's loop also closes CS2 on CANCEL; closing here as well is best-effort and off the response path.
        if newly {
            let _ = std::thread::Builder::new()
                .name("fraglight-cancel-cs2".into())
                .spawn(|| {
                    let _ = clipforge_core::rec::render::close_cs2();
                });
        }
        Outcome::response(protocol::ok(&req.id, json!({ "cancelled": true })))
    } else {
        Outcome::response(protocol::ok(&req.id, json!({ "cancelled": false })))
    }
}

fn dispatch(state: &AppState, req: Request) -> Outcome {
    match req.method.as_str() {
        "hello" => Outcome::response(protocol::ok(&req.id, protocol::hello_result())),
        "record.start" => start_record(state, &req),
        "record.cancel" => cancel_record(state, &req),
        "assets.status" => assets::status(&req),
        "assets.check" => assets::check(&req),
        "assets.update" => assets::update(state, &req),
        "shutdown" => Outcome {
            response: Some(protocol::ok(&req.id, json!({}))),
            open_gate: None,
            exit: true,
        },
        other => Outcome::response(protocol::err(
            &req.id,
            "unknown_method",
            &format!("unknown method: {other}"),
        )),
    }
}

fn shutdown_active(state: &AppState) {
    let active = {
        let mut guard = match state.active.lock() {
            Ok(g) => g,
            Err(poison) => poison.into_inner(),
        };
        guard.take()
    };
    if let Some(active) = active {
        active.cancel.store(true, Ordering::SeqCst);
        clipforge_core::rec::render::cancel_render();
        let _ = clipforge_core::rec::render::close_cs2();
        cleanup_shared_temp(&active.temp);
    }
}

fn main() {
    let state = AppState::new();
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        let next = lines.next();
        let Some(line_result) = next else { break };
        let line = match line_result {
            Ok(l) => l,
            Err(e) => {
                eprintln!("fraglight-engine: stdin read error: {e}");
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let resp = protocol::err(
                    &Value::Null,
                    "invalid_json",
                    &format!("invalid JSON request: {e}"),
                );
                state.emitter.line(&resp);
                continue;
            }
        };
        let outcome = dispatch(&state, req);
        if let Some(resp) = outcome.response {
            state.emitter.line(&resp);
        }
        if let Some(gate) = outcome.open_gate {
            gate.open();
        }
        if outcome.exit {
            break;
        }
    }
    shutdown_active(&state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn production(src: &str) -> &str {
        match src.find("\n#[cfg(test)]") {
            Some(i) => &src[..i],
            None => src,
        }
    }

    #[test]
    fn sidecar_record_path_never_calls_downloads_network_or_assets() {
        // Non-asset modules: no network, no download/ensure helpers, no core asset module calls.
        let sources = [
            include_str!("main.rs"),
            include_str!("protocol.rs"),
            include_str!("request.rs"),
            include_str!("prep.rs"),
            include_str!("preset.rs"),
            include_str!("camera.rs"),
            include_str!("planner.rs"),
        ];
        let forbidden = [
            "ensure_hlae",
            "ensure_ffmpeg",
            "ensure_reshade",
            "ureq",
            "reqwest",
            "download(",
            "fixdemo.cjs",
            "http://",
            "https://",
            "rec::assets",
            "core_assets",
        ];
        for src in sources {
            let prod = production(src);
            for word in forbidden {
                assert!(
                    !prod.contains(word),
                    "forbidden sidecar call/dependency: {word}"
                );
            }
        }
        // The record start/cancel/shutdown code itself never touches the asset module.
        let main_prod = production(include_str!("main.rs"));
        let start = main_prod.find("fn start_record").unwrap();
        let end = main_prod.find("fn dispatch").unwrap();
        let record_path = &main_prod[start..end];
        for word in ["assets::", "rec::assets", "download", "ensure_", "http"] {
            assert!(
                !record_path.contains(word),
                "record path must not call/mention {word}"
            );
        }
        // The asset module may call core asset functions, but has no HTTP client dependency or
        // direct download/ensure calls of its own.
        let assets_prod = production(include_str!("assets.rs"));
        for word in [
            "ensure_hlae",
            "ensure_ffmpeg",
            "ensure_reshade",
            "ureq",
            "reqwest",
            "download(",
            "fixdemo.cjs",
            "http://",
            "https://",
        ] {
            assert!(
                !assets_prod.contains(word),
                "forbidden sidecar asset call/dependency: {word}"
            );
        }
        // Core's render path is the record path; it never calls ensure/download or the asset module.
        let render_prod = production(include_str!("../../core/src/rec/render.rs"));
        for word in [
            "ensure_hlae(",
            "ensure_ffmpeg(",
            "ensure_reshade(",
            "rec::assets::",
            "ffmpeg::download(",
        ] {
            assert!(
                !render_prod.contains(word),
                "core render path must not call {word}"
            );
        }
        let cargo = include_str!("../Cargo.toml");
        assert!(!cargo.contains("ureq"));
        assert!(!cargo.contains("iced"));
        assert!(!cargo.contains("reqwest"));
        assert!(cargo.contains("clipforge-core"));
        assert!(cargo.contains("serde"));
        assert!(cargo.contains("serde_json"));
    }

    #[test]
    fn handshake_unknown_and_invalid_requests_do_not_start_a_render() {
        let state = AppState::new();
        let out = dispatch(
            &state,
            Request {
                id: json!(1),
                method: "hello".into(),
                params: json!({}),
            },
        );
        let resp = out.response.unwrap();
        assert_eq!(resp["id"], 1);
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["result"]["protocol"], 1);
        assert_eq!(resp["result"]["engine"], "fraglight-sidecar");
        assert_eq!(resp["result"]["version"], "0.28.0");
        assert!(out.open_gate.is_none());

        let out = dispatch(
            &state,
            Request {
                id: json!(2),
                method: "no.such.method".into(),
                params: json!({}),
            },
        );
        let resp = out.response.unwrap();
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "unknown_method");

        let out = dispatch(
            &state,
            Request {
                id: json!(3),
                method: "record.start".into(),
                params: json!({}),
            },
        );
        let resp = out.response.unwrap();
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["error"]["code"], "invalid_request");

        let out = dispatch(
            &state,
            Request {
                id: json!(4),
                method: "record.cancel".into(),
                params: json!({"runId": "x"}),
            },
        );
        let resp = out.response.unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["result"]["cancelled"], false);

        let out = dispatch(
            &state,
            Request {
                id: json!(5),
                method: "shutdown".into(),
                params: json!({}),
            },
        );
        assert!(out.exit);
        assert_eq!(out.response.unwrap()["ok"], true);
    }

    #[test]
    fn clip_result_entry_keeps_base_shape_and_adds_optional_camera() {
        let plain = request::ClipRef {
            job_id: "job-1".into(),
            clip_id: "clip-a".into(),
            index: 0,
            camera: None,
            pass: None,
            split_reason: None,
        };
        let entry = clip_result_entry(&plain, json!("/w/parts/part_00.mp4"));
        assert_eq!(
            entry,
            json!({
                "jobId": "job-1",
                "clipId": "clip-a",
                "index": 0,
                "file": "/w/parts/part_00.mp4"
            })
        );
        assert!(entry.get("camera").is_none());

        let with_camera = request::ClipRef {
            camera: Some(json!({ "mode": "orbit", "used": true, "planHash": "abc" })),
            ..plain.clone()
        };
        let entry = clip_result_entry(&with_camera, Value::Null);
        assert_eq!(entry["jobId"], "job-1");
        assert_eq!(entry["index"], 0);
        assert_eq!(entry["file"], Value::Null);
        assert_eq!(
            entry["camera"],
            json!({ "mode": "orbit", "used": true, "planHash": "abc" })
        );

        let with_pass = request::ClipRef {
            pass: Some(2),
            split_reason: Some("lead-in".into()),
            ..plain.clone()
        };
        let entry = clip_result_entry(&with_pass, json!("/w/parts/part_00.mp4"));
        assert_eq!(entry["pass"], 2);
        assert_eq!(entry["splitReason"], "lead-in");
        assert!(entry.get("camera").is_none());
    }

    #[test]
    fn done_clips_keep_flat_request_order_and_part_index_mapping() {
        let root = std::env::temp_dir().join(format!(
            "fraglight_done_clips_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let parts = root.join("parts");
        std::fs::create_dir_all(&parts).unwrap();
        // Recording order could have take 0 -> flat 1, take 1 -> flat 0; files are named by flat index.
        std::fs::write(parts.join("part_00.mp4"), b"zero").unwrap();
        std::fs::write(parts.join("part_01.mp4"), b"one").unwrap();
        let clips = vec![
            request::ClipRef {
                job_id: "job-1".into(),
                clip_id: "clip-a".into(),
                index: 0,
                camera: Some(json!({ "mode": "orbit" })),
                pass: Some(1),
                split_reason: Some("lead-in".into()),
            },
            request::ClipRef {
                job_id: "job-1".into(),
                clip_id: "clip-b".into(),
                index: 1,
                camera: None,
                pass: Some(0),
                split_reason: None,
            },
        ];
        let (entries, missing) = collect_done_clips(&parts.to_string_lossy(), &clips);
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(entries.len(), 2);
        // entries stay in flattened request order with camera/pass metadata attached per flat index
        assert_eq!(entries[0]["clipId"], "clip-a");
        assert_eq!(entries[0]["index"], 0);
        assert_eq!(
            entries[0]["file"],
            parts.join("part_00.mp4").to_string_lossy().as_ref()
        );
        assert_eq!(entries[0]["camera"], json!({ "mode": "orbit" }));
        assert_eq!(entries[0]["pass"], 1);
        assert_eq!(entries[0]["splitReason"], "lead-in");
        assert_eq!(entries[1]["clipId"], "clip-b");
        assert_eq!(entries[1]["index"], 1);
        assert_eq!(
            entries[1]["file"],
            parts.join("part_01.mp4").to_string_lossy().as_ref()
        );
        assert!(entries[1].get("camera").is_none());
        assert!(entries[1].get("splitReason").is_none());

        // missing expected output reports file:null and a warning (existing behavior)
        std::fs::remove_file(parts.join("part_01.mp4")).unwrap();
        let (entries, missing) = collect_done_clips(&parts.to_string_lossy(), &clips);
        assert_eq!(missing.len(), 1);
        assert!(missing[0].contains("clip 1"));
        assert_eq!(entries[1]["file"], Value::Null);
        let _ = std::fs::remove_dir_all(&root);
    }
}
