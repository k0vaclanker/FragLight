//! Explicit network helpers for the recording asset manager (`assets.update`) and the inherited
//! GUI download features. The record/render path never calls this module; the headless sidecar
//! only reaches it through explicit `assets.update` after validating a vetted target supplied by
//! the app (DemoLab `vendor/recording-assets/PIN.json`).
//!
//! Downloads use bounded timeouts so an explicit asset update cannot hang a protocol worker
//! indefinitely (the sidecar runs updates off its stdin loop and `shutdown` aborts the process).
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(900)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .build()
        .into()
}

pub(crate) fn download(
    url: &str,
    dst: &Path,
    on: &dyn Fn(f64, f64),
) -> Result<(), String> {
    let mut resp = download_agent()
        .get(url)
        .header("User-Agent", "clipforge")
        .call()
        .map_err(|e| e.to_string())?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = resp.body_mut().with_config().limit(1 << 31).reader();
    let mut f = fs::File::create(dst).map_err(|e| e.to_string())?;
    let (mut buf, mut done, mut last) = (vec![0u8; 1 << 16], 0u64, 0u64);
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if done - last > 1 << 20 {
            last = done;
            on(done as f64 / 1048576.0, total as f64 / 1048576.0);
        }
    }
    Ok(())
}
