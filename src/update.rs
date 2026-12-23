//! Yeni sürüm denetimi: GitHub'daki son sürümün etiketine bakar, en çok günde bir kez (`check_updates` ayarı kapatır).
//! İndirme ya da kurma YOK; yalnızca haber verir. Sonuç `$XDG_STATE_HOME/depfinder/son-surum`'de (zaman\tetiket).

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const API: &str = "https://api.github.com/repos/lastlos/drip/releases/latest";
pub const PAGE: &str = "https://github.com/lastlos/drip/releases/latest";
const EVERY: u64 = 24 * 60 * 60;

fn state_file() -> Option<PathBuf> {
    Some(crate::runner::state_dir()?.join("son-surum"))
}

/// "v1.10.0" → [1, 10, 0]; sürüm biçiminde değilse None
fn parse(tag: &str) -> Option<Vec<u32>> {
    let v: Option<Vec<u32>> = tag.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect();
    v.filter(|v| v.len() >= 2)
}

pub fn is_newer(tag: &str, than: &str) -> bool {
    matches!((parse(tag), parse(than)), (Some(a), Some(b)) if a > b)
}

fn read_state(path: &Path, now: u64) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let (t, tag) = text.trim().split_once('\t')?;
    let age = now.checked_sub(t.parse().ok()?)?;
    (age < EVERY).then(|| tag.to_string())
}

fn fetch() -> Result<String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "8", "-H", "Accept: application/vnd.github+json", "-A", "drip", API])
        .output()
        .context("could not run curl")?;
    if !out.status.success() {
        bail!("could not reach GitHub: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).context("unexpected answer from GitHub")?;
    let tag = v["tag_name"].as_str().context("unexpected answer from GitHub")?;
    if parse(tag).is_none() {
        bail!("unexpected version '{tag}'");
    }
    Ok(tag.to_string())
}

/// Bu sürümden yenisi varsa numarası ("0.6.0"). `force`: günlük sınırı yok say (elle denetim).
pub fn check(force: bool) -> Result<Option<String>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let file = state_file().context("HOME is not set")?;
    let tag = match read_state(&file, now).filter(|_| !force) {
        Some(t) => t,
        None => {
            let t = fetch()?;
            if let Some(d) = file.parent() {
                let _ = fs::create_dir_all(d);
            }
            let _ = fs::write(&file, format!("{now}\t{t}\n"));
            t
        }
    };
    Ok(is_newer(&tag, env!("CARGO_PKG_VERSION")).then(|| tag.trim_start_matches('v').to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_daily_limit() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.4.0", "0.4.0") && !is_newer("v0.3.1", "0.4.0") && !is_newer("nightly", "0.4.0"));
        let f = std::env::temp_dir().join(format!("drip-update-{}", std::process::id()));
        fs::write(&f, "1000\tv0.5.0\n").unwrap();
        assert_eq!(read_state(&f, 1000 + 60).as_deref(), Some("v0.5.0"));
        assert_eq!(read_state(&f, 1000 + EVERY), None);
        assert_eq!(read_state(&f, 10), None); // saat geri alınmış
        let _ = fs::remove_file(&f);
    }
}
