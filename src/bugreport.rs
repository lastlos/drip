//! Hata bildirimine yapıştırılacak özet (Markdown): sistem, ekran kartı/sürücü, Wine, prefix, bulgular.
//! Kişisel yollar `~` ile gizlenir. CLI `drip bugreport`, GUI "Copy report" aynı metni üretir.

use crate::check::HealthReport;
use crate::log::Report;
use crate::scan::{Certainty, Finding, ScanReport};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Raporun kaynağı: bir programın taraması, prefix sağlığı ya da bir çalıştırmanın logu
pub enum Subject<'a> {
    Scan(&'a ScanReport),
    Health(&'a HealthReport),
    Log { report: &'a Report, log: Option<&'a Path> },
}

/// Ev dizinini `~` yap (ve kullanıcı adını başka yerlerde de gizle).
pub fn redact(text: &str) -> String {
    let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned()).filter(|h| h.len() > 1) else {
        return text.to_string();
    };
    let mut out = text.replace(home.trim_end_matches('/'), "~");
    if let Some(user) = Path::new(&home).file_name().map(|u| u.to_string_lossy().into_owned())
        && user.len() >= 3
    {
        // Wine kullanıcı dizini: drive_c/users/<ad>
        out = out.replace(&format!("users/{user}"), "users/<user>").replace(&format!("users\\{user}"), "users\\<user>");
    }
    out
}

/// `wine --version` (zaman sınırlı; Proton'un wine'ı da yanıt verir)
pub fn wine_version(wine: &Path) -> Option<String> {
    let mut child = Command::new(wine).arg("--version").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
    let start = std::time::Instant::now();
    loop {
        if child.try_wait().ok()?.is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut s = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut s).ok()?;
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Prefix'i çalıştıran wine (verilmişse o; değilse başlatıcı kaydı / PATH)
pub fn wine_for(prefix: &Path, hint: Option<&Path>) -> Option<PathBuf> {
    hint.map(Path::to_path_buf)
        .or_else(|| crate::launchers::wine_for_prefix(prefix).map(|d| d.wine))
        .or_else(|| crate::seen::wine_for_prefix(prefix))
        .or_else(|| crate::wineinst::which("wine"))
}

fn findings_md(out: &mut String, findings: &[Finding]) {
    if findings.is_empty() {
        out.push_str("- none\n");
        return;
    }
    for f in findings {
        let tag = match (f.problem, f.certainty) {
            (true, _) => "problem",
            (false, Certainty::Certain) => "required",
            (false, Certainty::Likely) => "maybe",
        };
        let what = f.component.map(|c| format!("**{}** — ", c.name)).unwrap_or_default();
        let _ = writeln!(out, "- [{tag}] {what}{}", f.reason);
    }
}

pub fn markdown(subject: &Subject, prefix: &Path, wine_hint: Option<&Path>) -> String {
    let mut o = String::new();
    o.push_str("### System\n");
    let _ = writeln!(o, "- DRIP {}", env!("CARGO_PKG_VERSION"));
    let (_, distro) = crate::host::distro();
    let _ = writeln!(o, "- OS: {distro}, kernel {}", crate::host::kernel());
    let flags = crate::cpu::flags();
    let avx2 = if flags.iter().any(|f| f == "avx2") { "AVX2: yes" } else { "AVX2: no" };
    let ram = crate::host::memory_gb().map(|g| format!(", RAM {g:.0} GB")).unwrap_or_default();
    let _ = writeln!(o, "- CPU: {} ({avx2}){ram}", crate::host::cpu_model());
    let gpus = crate::gfx::gpus();
    if gpus.is_empty() {
        o.push_str("- GPU: vulkaninfo not available\n");
    }
    for g in gpus.iter().filter(|g| !g.software()) {
        let _ = writeln!(o, "- GPU: {} — Vulkan {}.{}, driver {}", g.name, g.api.0, g.api.1, if g.driver.is_empty() { "?" } else { &g.driver });
    }
    let wine = wine_for(prefix, wine_hint);
    let wv = wine.as_deref().and_then(wine_version).unwrap_or_else(|| "unknown".into());
    let _ = writeln!(o, "- Wine: {wv}{}", wine.map(|w| format!(" (`{}`)", w.display())).unwrap_or_default());

    o.push_str("\n### Prefix\n");
    let p = crate::prefix::Prefix::new(prefix);
    let _ = writeln!(o, "- `{}` ({}-bit)", prefix.display(), if p.is_64bit() { 64 } else { 32 });
    if let Some(v) = p.global_winver() {
        let _ = writeln!(o, "- Windows version: {v}");
    }
    let launcher = crate::gfx::launcher_managed(prefix);
    let _ = writeln!(o, "- Managed by a launcher (Steam/Proton, Lutris …): {}", if launcher { "yes" } else { "no" });

    match subject {
        Subject::Scan(r) => {
            o.push_str("\n### Program\n");
            let _ = writeln!(o, "- `{}` ({}-bit)", r.exe.display(), if r.is_64 { 64 } else { 32 });
            for layer in crate::gfx::Layer::ALL {
                if let Some((v, _)) = crate::gfx::effective(layer, &p, &r.exe, r.is_64) {
                    let _ = writeln!(o, "- {}: {}", layer.name(), v.as_deref().unwrap_or("version unknown"));
                }
            }
            o.push_str("\n### Findings (drip scan)\n");
            findings_md(&mut o, &r.findings);
        }
        Subject::Health(h) => {
            o.push_str("\n### Findings (drip check)\n");
            findings_md(&mut o, &h.findings);
        }
        Subject::Log { report, log } => {
            if let Some(l) = log {
                let _ = writeln!(o, "\n### Last run\n- log: `{}` ({} lines read)", l.display(), report.lines_read);
            }
            o.push_str("\n### Findings (log)\n");
            if report.detections.is_empty() && report.problems.is_empty() && report.unknown.is_empty() {
                o.push_str("- none\n");
            }
            for d in &report.detections {
                let ev: Vec<String> = d.evidence.iter().take(3).map(|e| crate::report::symptom_text(&e.symptom)).collect();
                let _ = writeln!(o, "- **{}** — {}", d.component.name, ev.join("; "));
            }
            for e in report.problems.iter().chain(&report.unknown) {
                let _ = writeln!(o, "- {}", crate::report::symptom_text(&e.symptom));
            }
            if !report.messages.is_empty() {
                o.push_str("\n### Error dialogs\n");
                for m in report.messages.iter().take(10) {
                    let _ = writeln!(o, "- {}", crate::report::one_line(&crate::report::symptom_text(&m.symptom)));
                }
            }
        }
    }
    redact(&o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_home_and_wine_user() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.len() < 2 {
            return;
        }
        let user = Path::new(&home).file_name().unwrap().to_string_lossy().into_owned();
        let t = format!("{home}/.wine/drive_c/users/{user}/AppData and C:\\users\\{user}\\x");
        let r = redact(&t);
        assert!(!r.contains(&home), "{r}");
        assert!(r.starts_with("~/.wine/drive_c/users/<user>/AppData"), "{r}");
        if user.len() >= 3 {
            assert!(r.contains("users\\<user>\\x"), "{r}");
        }
    }
}
