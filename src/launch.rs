//! Programı prefix'inin kendi wine'ıyla başlatma (`drip launch`, GUI "Run and watch"). İzleme runner.rs'te.
//!
//! Steam prefix'leri buradan başlatılmaz: Proton, Steam'in verdiği ortam olmadan oyunu düzgün açmaz → Steam başlatma
//! seçeneği önerilir. Proton/umu ile kurulmuş diğer prefix'lerde `umu-run` varsa o kullanılır (DXVK ve override'ları
//! o hazırlar), yoksa Proton'un wine'ı doğrudan.

use crate::install::{self, Runner, WineAge};
use crate::prefix::Prefix;
use crate::target::Target;
use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const STEAM_OPTION: &str = "drip run -- %command%";

#[derive(Debug)]
pub struct Launch {
    pub command: Vec<OsString>,
    pub env: Vec<(String, OsString)>,
    pub cwd: PathBuf,
    /// Geri alınamayan etki (daha yeni Wine prefix'i günceller): başlatmadan önce onay gerekir
    pub warning: Option<String>,
    /// Kullanıcının bilmesi gereken (engellemeyen) not
    pub note: Option<String>,
}

/// …/<Proton>/files/bin/wine → …/<Proton>
fn proton_root(wine: &Path) -> Option<PathBuf> {
    let files = wine.parent()?.parent()?;
    let root = files.parent()?;
    (files.file_name()? == "files" && root.join("proton").is_file()).then(|| root.to_path_buf())
}

pub fn plan(t: &Target, args: &[OsString]) -> Result<Launch> {
    if let Some(id) = install::steam_appid_of(&t.prefix) {
        bail!(
            "this program belongs to a Steam game (AppID {id}); Steam has to start it. In the game's Properties → \
             Launch options write: {STEAM_OPTION}   then start it from Steam and open DRIP's \"Last run\" page"
        );
    }
    let src = if t.wine.is_some() { "the Wine this program runs with" } else { "" };
    let runner = install::choose_runner(&t.prefix, t.wine.clone(), src)?;
    let prefix = Prefix::new(&t.prefix);
    let age = install::wine_age(&runner, &prefix);
    if age == Some(WineAge::Older) {
        bail!(
            "{} is older than the Wine that last updated this prefix; starting the program with it would downgrade the \
             prefix. Pass the newer one: drip launch --wine <wine> …",
            runner.describe()
        );
    }
    let Runner::Wine { wine, .. } = &runner else { bail!("no Wine found to start the program with; pass --wine") };
    let warning = (age == Some(WineAge::Newer)).then(|| {
        "This Wine is newer than the one that last updated the prefix. Starting the program will update the prefix's \
         Wine files, and a registry backup cannot undo that."
            .to_string()
    });
    let mut l = build(t, wine, install::which("umu-run"), args)?;
    l.warning = warning;
    if crate::gfx::launcher_managed(&t.prefix) && !l.env.iter().any(|(k, _)| k == "PROTONPATH") {
        l.note = Some(
            "a launcher manages this prefix; its own settings (DXVK, DLL overrides) are not applied here. If the program \
             behaves differently, start it from the launcher with 'drip run --' in front of the command"
                .into(),
        );
    }
    Ok(l)
}

fn build(t: &Target, wine: &Path, umu: Option<PathBuf>, args: &[OsString]) -> Result<Launch> {
    let cwd = t.exe.parent().context("the exe has no parent directory")?.to_path_buf();
    let mut env = vec![("WINEPREFIX".to_string(), t.prefix.clone().into_os_string())];
    let first = match (proton_root(wine), umu) {
        (Some(root), Some(umu)) => {
            env.push(("PROTONPATH".into(), root.into_os_string()));
            env.push(("GAMEID".into(), "umu-default".into()));
            umu
        }
        _ => {
            if let Some(ws) = install::wineserver_for(wine) {
                env.push(("WINESERVER".into(), ws.into_os_string()));
            }
            wine.to_path_buf()
        }
    };
    let mut command = vec![first.into_os_string(), t.exe.clone().into_os_string()];
    command.extend(args.iter().cloned());
    Ok(Launch { command, env, cwd, warning: None, note: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn target(prefix: &str) -> Target {
        Target { exe: "/games/demo/demo.exe".into(), prefix: prefix.into(), wine: None, note: None }
    }

    #[test]
    fn steam_games_are_left_to_steam() {
        let e = plan(&target("/lib/steamapps/compatdata/123/pfx"), &[]).unwrap_err().to_string();
        assert!(e.contains("AppID 123") && e.contains(STEAM_OPTION), "{e}");
    }

    #[test]
    fn plain_wine_and_umu() {
        let dir = std::env::temp_dir().join(format!("drip-launch-{}", std::process::id()));
        fs::create_dir_all(dir.join("GE/files/bin")).unwrap();
        fs::write(dir.join("GE/proton"), "").unwrap();
        let ge = dir.join("GE/files/bin/wine");
        let env = |l: &Launch, k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());

        let l = build(&target("/p"), Path::new("/usr/bin/wine"), Some("/usr/bin/umu-run".into()), &["-w".into()]).unwrap();
        assert_eq!(l.command, ["/usr/bin/wine", "/games/demo/demo.exe", "-w"]);
        assert_eq!(l.cwd, Path::new("/games/demo"));
        assert_eq!(env(&l, "WINEPREFIX").unwrap(), "/p");

        let l = build(&target("/p"), &ge, Some("/usr/bin/umu-run".into()), &[]).unwrap();
        assert_eq!(l.command[0], "/usr/bin/umu-run");
        assert_eq!(env(&l, "PROTONPATH").unwrap(), dir.join("GE").into_os_string());
        let l = build(&target("/p"), &ge, None, &[]).unwrap();
        assert_eq!(l.command[0], ge.as_os_str());
        let _ = fs::remove_dir_all(&dir);
    }
}
