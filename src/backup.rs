//! Kurulum öncesi prefix yedeği ve geri alma.
//!
//! Yalnızca registry dosyaları (system.reg, user.reg, userdef.reg) yedeklenir: drive_c GB'larca
//! tutabilir. Ayrıca system32/syswow64/winsxs dosya listesi saklanır; geri almada sonradan eklenen
//! dosyalar raporlanır (silinmez — DLL override'ları registry ile geri döndüğü için wine
//! çoğunlukla yine builtin'i kullanır).
//!
//! Yerleşim: `$XDG_STATE_HOME/depfinder/yedekler/<unix-ts>-<prefix adı>/`
//!   bilgi            key=value: prefix, tarih, sebep
//!   system.reg ...   kopyalar
//!   dosyalar.txt     "system32/x.dll" satırları
//!   yedek-dosyalar.txt  isteğe bağlı: kurulumun DEĞİŞTİRECEĞİ dosyalar (DXVK DLL'leri). Satır:
//!                    "<mutlak yol>\tfile\t<saklanan ad>" | "\tlink\t<hedef>" | "\tnone\t" (yoktu → geri almada silinir)
//!   dosya/           saklanan kopyalar
//!   prefix.tar.zst   yalnız TAM yedekte (`bilgi`de tur=tam): prefix dizininin tamamı (zstd yoksa prefix.tar.gz).
//!                    Geri almada mevcut prefix silinmez, yanına `.<ad>.drip-old-<ts>` olarak taşınır.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const REG_FILES: &[&str] = &["system.reg", "user.reg", "userdef.reg"];
const LISTED_DIRS: &[&str] = &["system32", "syswow64", "winsxs"];
/// Prefix başına tutulacak yedek sayısı (eskiler silinir)
const KEEP_PER_PREFIX: usize = crate::config::DEFAULT_BACKUPS_PER_PREFIX;
/// Tam yedekler büyük: prefix başına en fazla bu kadar (normal yedeklerden ayrı sayılır)
const KEEP_FULL_PER_PREFIX: usize = 2;
const ARCHIVES: &[&str] = &["prefix.tar.zst", "prefix.tar.gz"];

#[derive(Debug, Clone)]
pub struct Backup {
    pub dir: PathBuf,
    pub prefix: PathBuf,
    /// unix saniye
    pub time: u64,
    pub reason: String,
    /// Tam yedekse prefix arşivi
    pub archive: Option<PathBuf>,
}

impl Backup {
    pub fn name(&self) -> String {
        self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn is_full(&self) -> bool {
        self.archive.is_some()
    }
}

/// Dizin boyutu (bağlar izlenmez)
pub fn dir_size(p: &Path) -> u64 {
    let Ok(m) = fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    fs::read_dir(p).into_iter().flatten().flatten().map(|e| dir_size(&e.path())).sum()
}

/// unix saniye → "2026-12-07 14:05" (yerel saat)
pub fn local_time(ts: u64) -> String {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return ts.to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// Ayar yoksa kullanılan dizin.
pub fn default_backups_dir() -> Option<PathBuf> {
    crate::runner::state_dir().map(|d| d.join("yedekler"))
}

/// Yeni yedeklerin yazıldığı dizin (ayar: backup_dir).
pub fn backups_dir() -> Option<PathBuf> {
    crate::config::Config::load().backup_dir.or_else(default_backups_dir)
}

/// Karşılaştırma için prefix yolunu sadeleştir (sondaki /, symlink).
pub fn canonical_prefix(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.components().collect())
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect()
}

/// Prefix'i adlandır: `.../compatdata/244210/pfx` → `244210-pfx`, `~/.wine` → `.wine`
fn prefix_label(p: &Path) -> String {
    let parts: Vec<String> = p
        .components()
        .rev()
        .take(2)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    match parts.as_slice() {
        [last, parent] if last == "pfx" => sanitize(&format!("{parent}-pfx")),
        [last, ..] => sanitize(last),
        [] => "prefix".into(),
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn list_windows_files(prefix: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for d in LISTED_DIRS {
        if let Ok(rd) = fs::read_dir(prefix.join("drive_c/windows").join(d)) {
            for e in rd.flatten() {
                out.insert(format!("{d}/{}", e.file_name().to_string_lossy().to_lowercase()));
            }
        }
    }
    out
}

/// Prefix'in registry dosyalarını `root` altına yedekler.
pub fn create_in(root: &Path, prefix: &Path, reason: &str) -> Result<Backup> {
    create_in_keep(root, prefix, reason, KEEP_PER_PREFIX)
}

fn create_in_keep(root: &Path, prefix: &Path, reason: &str, keep: usize) -> Result<Backup> {
    let b = create_dir(root, prefix, reason)?;
    prune_in(root, &b.prefix, keep, false);
    Ok(b)
}

/// Yedek dizini + registry kopyaları (budamadan)
fn create_dir(root: &Path, prefix: &Path, reason: &str) -> Result<Backup> {
    let prefix = canonical_prefix(prefix);
    if !prefix.join("system.reg").is_file() {
        bail!("{} has no system.reg, nothing to back up", prefix.display());
    }
    let time = now();
    // Aynı saniyede iki yedek: sonek ekle
    let base = format!("{time}-{}", prefix_label(&prefix));
    let mut dir = root.join(&base);
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = root.join(format!("{base}-{n}"));
    }
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    for f in REG_FILES {
        let src = prefix.join(f);
        if src.is_file() {
            fs::copy(&src, dir.join(f)).with_context(|| format!("could not copy {}", src.display()))?;
        }
    }
    let files: Vec<String> = list_windows_files(&prefix).into_iter().collect();
    fs::write(dir.join("dosyalar.txt"), files.join("\n"))?;
    let reason_line = reason.replace('\n', " ");
    fs::write(
        dir.join("bilgi"),
        format!("prefix={}\ntarih={time}\nsebep={reason_line}\n", prefix.display()),
    )?;
    Ok(Backup { dir, prefix, time, reason: reason_line, archive: None })
}

/// TAM yedek: registry + prefix dizininin tamamı (tar; zstd varsa .tar.zst). Prefix'te Wine çalışmamalı
/// (çağıran denetler). Prefix başına en fazla KEEP_FULL_PER_PREFIX tam yedek tutulur.
pub fn create_full(prefix: &Path, reason: &str) -> Result<Backup> {
    let root = backups_dir().context("HOME is not set, no backup directory")?;
    create_full_in(&root, prefix, reason)
}

pub fn create_full_in(root: &Path, prefix: &Path, reason: &str) -> Result<Backup> {
    let mut b = create_dir(root, prefix, reason)?;
    let (Some(parent), Some(name)) = (b.prefix.parent(), b.prefix.file_name()) else {
        bail!("cannot archive {}", b.prefix.display());
    };
    let zstd = crate::wineinst::which("zstd").is_some();
    let archive = b.dir.join(if zstd { ARCHIVES[0] } else { ARCHIVES[1] });
    let mut tar = std::process::Command::new("tar");
    tar.arg("-C").arg(parent).arg(if zstd { "--zstd" } else { "-z" }).arg("-cf").arg(&archive).arg(name);
    let st = tar.status().context("could not run tar")?;
    if !st.success() {
        let _ = fs::remove_dir_all(&b.dir);
        bail!("tar could not archive the prefix (code {:?}); is the disk full?", st.code());
    }
    let info = b.dir.join("bilgi");
    let mut text = fs::read_to_string(&info).unwrap_or_default();
    text.push_str("tur=tam\n");
    fs::write(&info, text)?;
    b.archive = Some(archive);
    prune_in(root, &b.prefix, KEEP_FULL_PER_PREFIX, true);
    Ok(b)
}

pub fn create(prefix: &Path, reason: &str) -> Result<Backup> {
    let cfg = crate::config::Config::load();
    let root = cfg.backup_dir.or_else(default_backups_dir).context("HOME is not set, no backup directory")?;
    create_in_keep(&root, prefix, reason, cfg.backups_per_prefix.max(1))
}

fn read_backup(dir: &Path) -> Option<Backup> {
    let text = fs::read_to_string(dir.join("bilgi")).ok()?;
    let mut prefix = None;
    let mut time = 0;
    let mut reason = String::new();
    for l in text.lines() {
        match l.split_once('=') {
            Some(("prefix", v)) => prefix = Some(PathBuf::from(v)),
            Some(("tarih", v)) => time = v.parse().unwrap_or(0),
            Some(("sebep", v)) => reason = v.to_string(),
            _ => {}
        }
    }
    let prefix = prefix?;
    let full = text.lines().any(|l| l == "tur=tam");
    let archive = full.then(|| ARCHIVES.iter().map(|a| dir.join(a)).find(|a| a.is_file())).flatten();
    if full && archive.is_none() {
        return None; // yarım kalmış tam yedek
    }
    dir.join("system.reg").is_file().then(|| Backup { dir: dir.to_path_buf(), prefix, time, reason, archive })
}

/// Yedekler, en yeni önce.
pub fn list_in(root: &Path) -> Vec<Backup> {
    let mut v: Vec<Backup> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_backup(&e.path()))
        .collect();
    v.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.name().cmp(&a.name())));
    v
}

/// Ayarlanan dizindeki ve varsayılan dizindeki yedekler (dizin değiştirilince eskiler kaybolmasın).
pub fn list() -> Vec<Backup> {
    let mut dirs: Vec<PathBuf> = backups_dir().into_iter().chain(default_backups_dir()).collect();
    dirs.dedup_by(|a, b| canonical_prefix(a) == canonical_prefix(b));
    let mut v: Vec<Backup> = dirs.iter().flat_map(|d| list_in(d)).collect();
    v.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.name().cmp(&a.name())));
    v
}

fn prune_in(root: &Path, prefix: &Path, keep: usize, full: bool) {
    for old in list_in(root).into_iter().filter(|b| b.prefix == prefix && b.is_full() == full).skip(keep) {
        let _ = fs::remove_dir_all(&old.dir);
    }
}

/// Yedekten bu yana system32/syswow64/winsxs'e eklenen dosyalar.
pub fn added_files(b: &Backup) -> Vec<String> {
    let before: BTreeSet<String> = fs::read_to_string(b.dir.join("dosyalar.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    list_windows_files(&b.prefix).into_iter().filter(|f| !before.contains(f)).collect()
}

const FILE_MANIFEST: &str = "yedek-dosyalar.txt";

/// Kurulumun değiştireceği dosyaları yedeğe ekler (geri almada eski hallerine döner; yoksa silinir).
pub fn save_files(b: &Backup, files: &[PathBuf]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let store = b.dir.join("dosya");
    fs::create_dir_all(&store)?;
    let mut lines: Vec<String> = fs::read_to_string(b.dir.join(FILE_MANIFEST))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    for (i, f) in files.iter().enumerate() {
        let path = f.display().to_string();
        if path.contains('\t') || path.contains('\n') || lines.iter().any(|l| l.split('\t').next() == Some(path.as_str())) {
            continue;
        }
        let line = if f.is_symlink() {
            format!("{path}\tlink\t{}", fs::read_link(f)?.display())
        } else if f.is_file() {
            let name = format!("{}-{}", lines.len() + i, f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            fs::copy(f, store.join(&name)).with_context(|| format!("could not back up {}", f.display()))?;
            format!("{path}\tfile\t{name}")
        } else {
            format!("{path}\tnone\t")
        };
        lines.push(line);
    }
    fs::write(b.dir.join(FILE_MANIFEST), lines.join("\n") + "\n")?;
    Ok(())
}

/// Yedekteki dosya kayıtlarının yolları (geri almadan önce mevcut hallerini saklamak için).
pub fn saved_file_paths(b: &Backup) -> Vec<PathBuf> {
    fs::read_to_string(b.dir.join(FILE_MANIFEST))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split('\t').next().filter(|p| !p.is_empty()).map(PathBuf::from))
        .collect()
}

fn restore_files(b: &Backup) -> Result<()> {
    let Ok(text) = fs::read_to_string(b.dir.join(FILE_MANIFEST)) else { return Ok(()) };
    for l in text.lines() {
        let mut it = l.splitn(3, '\t');
        let (Some(path), Some(kind), Some(data)) = (it.next(), it.next(), it.next()) else { continue };
        let dst = PathBuf::from(path);
        let Some(dir) = dst.parent() else { continue };
        if !dir.is_dir() {
            continue;
        }
        let remove = || -> Result<()> {
            if dst.is_symlink() || dst.exists() {
                fs::remove_file(&dst).with_context(|| format!("could not remove {}", dst.display()))?;
            }
            Ok(())
        };
        match kind {
            "file" => {
                let tmp = dir.join(format!(".{}.depfinder-tmp", dst.file_name().unwrap_or_default().to_string_lossy()));
                fs::copy(b.dir.join("dosya").join(data), &tmp).with_context(|| format!("could not write {}", tmp.display()))?;
                if dst.is_symlink() {
                    fs::remove_file(&dst)?;
                }
                fs::rename(&tmp, &dst).with_context(|| format!("could not replace {}", dst.display()))?;
            }
            "link" => {
                remove()?;
                std::os::unix::fs::symlink(data, &dst).with_context(|| format!("could not relink {}", dst.display()))?;
            }
            "none" => remove()?,
            _ => {}
        }
    }
    Ok(())
}

/// Registry dosyalarını prefix'e geri yazar. Çağıran, prefix'te wineserver çalışmadığından
/// emin olmalı (yoksa wineserver kapanırken kendi kopyasını diske yazar ve geri alma kaybolur).
pub fn restore(b: &Backup) -> Result<Option<PathBuf>> {
    if let Some(archive) = &b.archive {
        return restore_full(b, archive).map(Some);
    }
    restore_registry(b).map(|_| None)
}

/// Tam yedekten: arşivi prefix'in yanına açar, mevcut prefix'i `.<ad>.drip-old-<ts>` yapar, yenisini yerine koyar.
/// Dönen: eski prefix'in taşındığı yer (kullanıcı her şey yolundaysa siler; DRIP silmez).
fn restore_full(b: &Backup, archive: &Path) -> Result<PathBuf> {
    let (Some(parent), Some(name)) = (b.prefix.parent(), b.prefix.file_name()) else {
        bail!("cannot restore into {}", b.prefix.display());
    };
    let name = name.to_string_lossy();
    let ts = now();
    let tmp = parent.join(format!(".{name}.drip-restore-{ts}"));
    fs::create_dir_all(&tmp).with_context(|| format!("could not create {}", tmp.display()))?;
    let mut tar = std::process::Command::new("tar");
    if archive.extension().is_some_and(|e| e == "zst") {
        tar.arg("--zstd");
    } else {
        tar.arg("-z");
    }
    let st = tar.arg("-xf").arg(archive).arg("-C").arg(&tmp).status().context("could not run tar")?;
    let unpacked = tmp.join(&*name);
    if !st.success() || !unpacked.join("system.reg").is_file() {
        let _ = fs::remove_dir_all(&tmp);
        bail!("could not unpack {} (is the disk full?)", archive.display());
    }
    let old = parent.join(format!(".{name}.drip-old-{ts}"));
    if b.prefix.exists() {
        fs::rename(&b.prefix, &old).with_context(|| format!("could not move the current prefix to {}", old.display()))?;
    }
    if let Err(e) = fs::rename(&unpacked, &b.prefix) {
        // geri koy
        let _ = fs::rename(&old, &b.prefix);
        let _ = fs::remove_dir_all(&tmp);
        bail!("could not put the restored prefix in place: {e}");
    }
    let _ = fs::remove_dir_all(&tmp);
    Ok(old)
}

fn restore_registry(b: &Backup) -> Result<()> {
    if !b.prefix.join("drive_c").is_dir() {
        bail!("{} is no longer a Wine prefix", b.prefix.display());
    }
    for f in REG_FILES {
        let src = b.dir.join(f);
        if !src.is_file() {
            continue;
        }
        // Önce geçici dosyaya, sonra rename: yarım yazılmış registry kalmasın.
        let dst = b.prefix.join(f);
        let tmp = b.prefix.join(format!(".{f}.depfinder-tmp"));
        fs::copy(&src, &tmp).with_context(|| format!("could not write {}", tmp.display()))?;
        fs::rename(&tmp, &dst).with_context(|| format!("could not replace {}", dst.display()))?;
    }
    restore_files(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_prefix(root: &Path, name: &str) -> PathBuf {
        let p = root.join(name).join("pfx");
        fs::create_dir_all(p.join("drive_c/windows/system32")).unwrap();
        fs::write(p.join("system.reg"), "WINE REGISTRY v1\nA\n").unwrap();
        fs::write(p.join("user.reg"), "U1\n").unwrap();
        fs::write(p.join("drive_c/windows/system32/kernel32.dll"), "x").unwrap();
        p
    }

    #[test]
    fn create_list_restore_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("depfinder-backup-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let pfx = fake_prefix(&tmp, "244210");
        let root = tmp.join("yedekler");

        let b = create_in(&root, &pfx, "test").unwrap();
        assert!(b.name().ends_with("244210-pfx"), "{}", b.name());
        assert_eq!(list_in(&root).len(), 1);

        // kurulum taklidi: registry değişir, DLL eklenir
        fs::write(pfx.join("system.reg"), "DEĞİŞTİ\n").unwrap();
        fs::write(pfx.join("userdef.reg"), "yeni\n").unwrap();
        fs::write(pfx.join("drive_c/windows/system32/MSVCR90.dll"), "x").unwrap();
        assert_eq!(added_files(&b), vec!["system32/msvcr90.dll".to_string()]);

        restore(&b).unwrap();
        assert_eq!(fs::read_to_string(pfx.join("system.reg")).unwrap(), "WINE REGISTRY v1\nA\n");
        assert_eq!(fs::read_to_string(pfx.join("user.reg")).unwrap(), "U1\n");
        // yedekte olmayan dosyaya dokunulmaz
        assert_eq!(fs::read_to_string(pfx.join("userdef.reg")).unwrap(), "yeni\n");

        // budama: aynı prefix için en fazla KEEP_PER_PREFIX
        for _ in 0..KEEP_PER_PREFIX + 2 {
            create_in(&root, &pfx, "x").unwrap();
        }
        assert_eq!(list_in(&root).len(), KEEP_PER_PREFIX);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn file_backup_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("depfinder-filebackup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let pfx = fake_prefix(&tmp, "x");
        let game = tmp.join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("d3d11.dll"), "old").unwrap();
        std::os::unix::fs::symlink("/nowhere/dxgi.dll", game.join("dxgi.dll")).unwrap();
        let b = create_in(&tmp.join("yedekler"), &pfx, "dxvk").unwrap();
        let files = [game.join("d3d11.dll"), game.join("dxgi.dll"), game.join("d3d9.dll")];
        save_files(&b, &files).unwrap();
        assert_eq!(saved_file_paths(&b).len(), 3);
        // kurulum taklidi
        fs::write(game.join("d3d11.dll"), "new").unwrap();
        fs::remove_file(game.join("dxgi.dll")).unwrap();
        fs::write(game.join("dxgi.dll"), "new").unwrap();
        fs::write(game.join("d3d9.dll"), "new").unwrap();
        restore(&b).unwrap();
        assert_eq!(fs::read_to_string(game.join("d3d11.dll")).unwrap(), "old");
        assert_eq!(fs::read_link(game.join("dxgi.dll")).unwrap(), PathBuf::from("/nowhere/dxgi.dll"));
        assert!(!game.join("d3d9.dll").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn full_backup_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("depfinder-full-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let pfx = fake_prefix(&tmp, "game");
        fs::create_dir_all(pfx.join("drive_c/users/u/Saved")).unwrap();
        fs::write(pfx.join("drive_c/users/u/Saved/save.dat"), "v1").unwrap();
        std::os::unix::fs::symlink("drive_c", pfx.join("dosdevices-c")).unwrap();
        let root = tmp.join("yedekler");
        let b = create_full_in(&root, &pfx, "full").unwrap();
        assert!(b.is_full());
        // normal yedekler tam yedeği budamaz, tam yedekler ayrı sayılır
        for _ in 0..KEEP_PER_PREFIX + 1 {
            create_in(&root, &pfx, "x").unwrap();
        }
        assert_eq!(list_in(&root).iter().filter(|b| b.is_full()).count(), 1);
        // değişiklik: dosya silinir, yeni dosya eklenir
        fs::write(pfx.join("drive_c/users/u/Saved/save.dat"), "v2").unwrap();
        fs::write(pfx.join("drive_c/new.txt"), "x").unwrap();
        let b = list_in(&root).into_iter().find(|b| b.is_full()).unwrap();
        let old = restore(&b).unwrap().unwrap();
        assert_eq!(fs::read_to_string(pfx.join("drive_c/users/u/Saved/save.dat")).unwrap(), "v1");
        assert!(!pfx.join("drive_c/new.txt").exists());
        assert_eq!(fs::read_link(pfx.join("dosdevices-c")).unwrap(), PathBuf::from("drive_c"));
        // önceki hâl silinmez
        assert_eq!(fs::read_to_string(old.join("drive_c/users/u/Saved/save.dat")).unwrap(), "v2");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn labels() {
        assert_eq!(prefix_label(Path::new("/s/steamapps/compatdata/244210/pfx")), "244210-pfx");
        assert_eq!(prefix_label(Path::new("/home/u/.wine")), ".wine");
        assert_eq!(prefix_label(Path::new("/p/Oyun Adı")), "Oyun_Ad_");
    }
}
