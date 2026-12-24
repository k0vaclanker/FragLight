//! Fork: inherited upstream app self-update is disabled. `check` never touches the network and
//! returns no release; `download`/`install` fail clearly. Installer/release publication belongs to
//! the fork's own pinned release process, not the upstream BeanDx channel.
use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use std::path::PathBuf;

/// public key the upstream installers were signed with (kept only for local verification tests)
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZGMDFFMUIxMTJBOUJFMEIKUldRTHZxa1NzZUVCYjRPUzBWYzR4UnBQMmVGcWdoRFdxdVNUSVpsVXA0VGxMdGJRdDV0R1o1cEQK";

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub notes: String,
    #[allow(dead_code)]
    url: String,
    #[allow(dead_code)]
    signature: String,
}

fn parse_ver(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.trim().trim_start_matches('v').split(['.', '-', '+']).map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

/// Whether `v` is newer than the running version
pub fn newer(v: &str) -> bool {
    match (parse_ver(v), parse_ver(env!("CARGO_PKG_VERSION"))) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Disabled in this fork: never contacts upstream release endpoints or offers self-updates.
pub fn check() -> Result<Option<Release>, String> {
    Ok(None)
}

fn b64(s: &str) -> Result<String, String> {
    let raw = base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| e.to_string())?;
    String::from_utf8(raw).map_err(|e| e.to_string())
}

/// Checks an installer against a signature (no network; local verification helper only)
pub fn verify(data: &[u8], signature: &str) -> Result<(), String> {
    let key = PublicKey::decode(&b64(PUBKEY)?).map_err(|e| e.to_string())?;
    let sig = Signature::decode(&b64(signature)?).map_err(|e| e.to_string())?;
    key.verify(data, &sig, true).map_err(|_| t!("the update's signature doesn't match, it wasn't installed").to_string())
}

/// Disabled in this fork: upstream self-update download is not allowed.
pub fn download(_rel: &Release, _on: &dyn Fn(f64, f64)) -> Result<PathBuf, String> {
    Err("the inherited upstream self-update is disabled in this fork".to_string())
}

/// Disabled in this fork: upstream self-update install is not allowed.
pub fn install(_setup: &PathBuf) -> Result<(), String> {
    Err("the inherited upstream self-update is disabled in this fork".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(parse_ver("v1.2.3") == Some((1, 2, 3)));
        assert!(!newer("0.0.1"));
        assert!(newer("999.0.0"));
    }

    // a built installer against its .sig: CLIPFORGE_SETUP=<setup.exe> cargo test --lib update -- --ignored
    #[test]
    #[ignore]
    fn signed_installer() {
        let setup = std::env::var("CLIPFORGE_SETUP").unwrap();
        let data = std::fs::read(&setup).unwrap();
        let sig = std::fs::read_to_string(format!("{setup}.sig")).unwrap();
        verify(&data, &sig).unwrap();
        let mut broken = data.clone();
        broken[1000] ^= 1;
        assert!(verify(&broken, &sig).is_err());
    }
}
