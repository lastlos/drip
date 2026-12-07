//! Kullanıcının verdiği hedef (exe yolu ya da PID) → (exe, prefix, sürecin wine'ı).
//! CLI ve GUI ortak kullanır.

use crate::prefix::Prefix;
use crate::{process, runner, scan, seen};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Target {
    pub exe: PathBuf,
    pub prefix: PathBuf,
    /// PID verildiyse o sürecin wine ikilisi
    pub wine: Option<PathBuf>,
    /// Prefix'in nereden bulunduğu (kullanıcıya gösterilir)
    pub note: Option<String>,
}

pub fn resolve(target: &str, prefix_arg: Option<PathBuf>) -> Result<Target> {
    let t = if let Ok(pid) = target.parse::<u32>() {
        let procs = process::find_wine_processes(true);
        seen::record(&procs);
        let p = procs
            .into_iter()
            .find(|p| p.pid == pid)
            .with_context(|| format!("PID {pid} is not a running Wine process (see drip ps)"))?;
        let win = p.windows_exe.clone().with_context(|| format!("PID {pid} is not a Windows program"))?;
        let pfx = prefix_arg.or(p.prefix.clone()).context("could not find the process's prefix; pass --prefix")?;
        let exe = Prefix::new(&pfx)
            .unix_path(&win)
            .with_context(|| format!("could not map {win} to a Linux path"))?;
        let wine = p.wine_bin_dir.map(|d| d.join("wine")).filter(|w| w.is_file());
        Target { exe, prefix: pfx, wine, note: None }
    } else {
        let exe = std::fs::canonicalize(target).with_context(|| format!("no such file: {target}"))?;
        let (prefix, note) = match prefix_arg {
            Some(p) => (p, None),
            None => {
                let guessed = scan::guess_prefix(&exe);
                let env = runner::prefix_from_env();
                let same = |a: &PathBuf, b: &PathBuf| std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok();
                match (guessed, env) {
                    // Belirsizlikte asla birini seçme: yanlış prefix'e kurulum geri alınamaz.
                    (Some((g, _)), Some(e)) if !same(&g, &e) => bail!(
                        "ambiguous prefix: the exe location points to {} but WINEPREFIX={}.\n\
                         Say which one with --prefix.",
                        g.display(),
                        e.display()
                    ),
                    (Some((g, src)), _) => {
                        let n = format!("prefix found ({src}): {}", g.display());
                        (g, Some(n))
                    }
                    (None, Some(e)) => {
                        let n = format!("prefix from environment: {}", e.display());
                        (e, Some(n))
                    }
                    (None, None) => {
                        let home = std::env::var_os("HOME").context("HOME is not set")?;
                        let d = PathBuf::from(home).join(".wine");
                        let n = format!("no prefix found, using the default: {}", d.display());
                        (d, Some(n))
                    }
                }
            }
        };
        // Program bu prefix'te çalışırken görüldüyse onu çalıştıran wine ile kurulsun
        let wine = seen::lookup(&exe)
            .filter(|s| std::fs::canonicalize(&s.prefix).ok() == std::fs::canonicalize(&prefix).ok())
            .and_then(|s| s.wine_bin_dir)
            .map(|d| d.join("wine"))
            .filter(|w| w.is_file());
        Target { exe, prefix, wine, note }
    };
    if !Prefix::looks_valid(&t.prefix) {
        bail!("{} is not a Wine prefix (no system.reg / drive_c)", t.prefix.display());
    }
    Ok(t)
}
