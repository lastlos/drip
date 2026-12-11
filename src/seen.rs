//! Çalışırken görülen programlar: exe → prefix (+ onu çalıştıran wine).
//!
//! Başlatıcıdan bağımsız: Steam, Lutris, Heroic, Bottles, umu ya da elle açılan wine — program bir kez
//! çalışırken görüldüyse (Running sayfası, `drip ps`, `drip run`) prefix'i sonradan exe'den bulunur.
//! Kanıt doğrudan sürecin kendisidir, tahmin değil. Prefix'in içindeki exe'ler ve Wine'ın kendi
//! programları (drive_c/windows) kaydedilmez: onların prefix'i zaten konumlarından belli.
//!
//! Dosya: `$XDG_STATE_HOME/depfinder/seen`, satır başına `exe<TAB>prefix<TAB>wine bin dizini`.

use crate::prefix::{Prefix, enclosing_prefix};
use crate::process::WineProcess;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// En fazla bu kadar program hatırlanır (en eskiler atılır).
const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub prefix: PathBuf,
    /// Programı çalıştıran wine kurulumunun bin dizini
    pub wine_bin_dir: Option<PathBuf>,
}

fn seen_path() -> Option<PathBuf> {
    crate::runner::state_dir().map(|d| d.join("seen"))
}

/// Kayıt sırası korunur (sona eklenen en yeni), bu yüzden Vec.
fn load(path: &Path) -> Vec<(PathBuf, Seen)> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            let exe = it.next().filter(|s| !s.is_empty())?;
            let prefix = it.next().filter(|s| !s.is_empty())?;
            let wine = it.next().filter(|s| !s.is_empty()).map(PathBuf::from);
            Some((PathBuf::from(exe), Seen { prefix: PathBuf::from(prefix), wine_bin_dir: wine }))
        })
        .collect()
}

fn save(path: &Path, entries: &[(PathBuf, Seen)]) -> std::io::Result<()> {
    let mut text = String::new();
    for (exe, s) in entries {
        let wine = s.wine_bin_dir.as_ref().map(|w| w.display().to_string()).unwrap_or_default();
        text.push_str(&format!("{}\t{}\t{wine}\n", exe.display(), s.prefix.display()));
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// Çalışan süreçlerden kaydedilecek (exe, Seen) çiftleri.
fn observations(procs: &[WineProcess]) -> Vec<(PathBuf, Seen)> {
    let mut out = Vec::new();
    for p in procs {
        let (Some(win), Some(prefix)) = (&p.windows_exe, &p.prefix) else { continue };
        if p.is_wineserver {
            continue;
        }
        let Some(exe) = Prefix::new(prefix).unix_path(win) else { continue };
        let Ok(exe) = fs::canonicalize(&exe) else { continue };
        let Ok(prefix) = fs::canonicalize(prefix) else { continue };
        // prefix içindeki programın prefix'i zaten konumundan bulunur; Wine'ın kendi programları gereksiz
        if exe.starts_with(&prefix) || enclosing_prefix(&exe).is_some() {
            continue;
        }
        if !exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            continue;
        }
        out.push((exe, Seen { prefix, wine_bin_dir: p.wine_bin_dir.clone() }));
    }
    out
}

/// Çalışan Wine programlarını hatırlar. Değişiklik yoksa dosyaya dokunmaz; hata sessizce yutulur
/// (hatırlamak yardımcı bir özellik, asıl işi durdurmamalı).
pub fn record(procs: &[WineProcess]) {
    if let Some(path) = seen_path() {
        let _ = record_in(&path, procs);
    }
}

fn record_in(path: &Path, procs: &[WineProcess]) -> std::io::Result<()> {
    let new = observations(procs);
    if new.is_empty() {
        return Ok(());
    }
    let mut entries = load(path);
    let mut changed = false;
    for (exe, s) in new {
        match entries.iter().position(|(e, _)| *e == exe) {
            Some(i) if entries[i].1 == s => {}
            Some(i) => {
                entries.remove(i);
                entries.push((exe, s));
                changed = true;
            }
            None => {
                entries.push((exe, s));
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(());
    }
    if entries.len() > MAX_ENTRIES {
        entries.drain(..entries.len() - MAX_ENTRIES);
    }
    save(path, &entries)
}

/// Bu prefix'te en son görülen programın wine'ı (bin/wine)
pub fn wine_for_prefix(prefix: &Path) -> Option<PathBuf> {
    let want = crate::backup::canonical_prefix(prefix);
    load(&seen_path()?)
        .into_iter()
        .rev()
        .filter(|(_, s)| crate::backup::canonical_prefix(&s.prefix) == want)
        .find_map(|(_, s)| s.wine_bin_dir.map(|d| d.join("wine")).filter(|w| w.is_file()))
}

/// Görülmüş, hâlâ geçerli prefix'ler (en son görülen önce, tekrarsız)
pub fn prefixes() -> Vec<PathBuf> {
    let Some(path) = seen_path() else { return Vec::new() };
    let mut out: Vec<PathBuf> = Vec::new();
    for (_, s) in load(&path).into_iter().rev() {
        let p = crate::backup::canonical_prefix(&s.prefix);
        if !out.contains(&p) && Prefix::looks_valid(&p) {
            out.push(p);
        }
    }
    out
}

/// Exe daha önce çalışırken görüldüyse prefix'i (hâlâ geçerliyse).
pub fn lookup(exe: &Path) -> Option<Seen> {
    lookup_in(&seen_path()?, exe)
}

fn lookup_in(path: &Path, exe: &Path) -> Option<Seen> {
    let exe = fs::canonicalize(exe).ok()?;
    let entries: BTreeMap<_, _> = load(path).into_iter().collect();
    let s = entries.get(&exe)?.clone();
    Prefix::looks_valid(&s.prefix).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(win: &str, prefix: &Path) -> WineProcess {
        WineProcess {
            pid: 1,
            loader: PathBuf::from("/usr/bin/wine"),
            windows_exe: Some(win.to_string()),
            prefix: Some(prefix.to_path_buf()),
            prefix_source: None,
            wine_bin_dir: Some(PathBuf::from("/opt/wine/bin")),
            steam_app_id: None,
            is_wineserver: false,
        }
    }

    #[test]
    fn remembers_exe_outside_the_prefix() {
        let t = std::env::temp_dir().join(format!("drip-seen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let pfx = t.join("prefixes/game");
        fs::create_dir_all(pfx.join("drive_c/windows")).unwrap();
        fs::write(pfx.join("system.reg"), "").unwrap();
        fs::create_dir_all(pfx.join("dosdevices")).unwrap();
        std::os::unix::fs::symlink("/", pfx.join("dosdevices/z:")).unwrap();
        std::os::unix::fs::symlink("../drive_c", pfx.join("dosdevices/c:")).unwrap();
        let game = t.join("Games/Some Game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("Game.exe"), b"MZ").unwrap();
        let win = format!("Z:{}", game.join("Game.exe").display()).replace('/', "\\");
        let db = t.join("state/seen");

        let procs = vec![
            proc(&win, &pfx),
            // Wine'ın kendi programı kaydedilmez
            proc("C:\\windows\\system32\\services.exe", &pfx),
        ];
        record_in(&db, &procs).unwrap();
        let s = lookup_in(&db, &game.join("Game.exe")).expect("hatırlanmalı");
        assert_eq!(s.prefix, fs::canonicalize(&pfx).unwrap());
        assert_eq!(s.wine_bin_dir, Some(PathBuf::from("/opt/wine/bin")));
        assert_eq!(load(&db).len(), 1);

        // aynı gözlem dosyayı değiştirmez; prefix silinince kayıt kullanılmaz
        let before = fs::metadata(&db).unwrap().modified().unwrap();
        record_in(&db, &procs).unwrap();
        assert_eq!(fs::metadata(&db).unwrap().modified().unwrap(), before);
        fs::remove_file(pfx.join("system.reg")).unwrap();
        assert!(lookup_in(&db, &game.join("Game.exe")).is_none());
        fs::remove_dir_all(&t).unwrap();
    }
}
