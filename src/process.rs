//! Çalışan Wine süreçlerini /proc üzerinden bulur ve her birinin prefix'ini,
//! kullandığı Wine kurulumunu ve çalıştırdığı Windows programını çıkarır.
//!
//! Ortamdan bağımsızdır: Steam/Proton, Lutris, Bottles, Heroic, düz wine fark etmez.
//! Prefix tespit sırası:
//!   1. WINEPREFIX ortam değişkeni
//!   2. STEAM_COMPAT_DATA_PATH/pfx (Proton)
//!   3. wineserver socket'i (/run/user/UID/wine/ veya /tmp/.wine-UID/ altında
//!      server-<dev>-<inode>) → aynı dev/inode'a
//!      sahip dizin, sürecin açık dosyaları ve cwd'si üzerinden aranır
//!   4. $HOME/.wine (wine'ın varsayılanı)

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrefixSource {
    WinePrefixEnv,
    SteamCompatData,
    ServerSocket,
    DefaultHome,
}

impl PrefixSource {
    pub fn label(&self) -> &'static str {
        match self {
            PrefixSource::WinePrefixEnv => "WINEPREFIX",
            PrefixSource::SteamCompatData => "Proton",
            PrefixSource::ServerSocket => "wineserver",
            PrefixSource::DefaultHome => "default",
        }
    }
}

#[derive(Debug, Clone)]
pub struct WineProcess {
    pub pid: u32,
    /// Linux tarafındaki ikili dosya (wine64-preloader, wineserver ...)
    pub loader: PathBuf,
    /// Windows tarafındaki program yolu (örn. C:\Games\x\game.exe); wineserver için None
    pub windows_exe: Option<String>,
    pub prefix: Option<PathBuf>,
    pub prefix_source: Option<PrefixSource>,
    /// Wine kurulumunun bin dizini (Proton ise .../files/bin)
    pub wine_bin_dir: Option<PathBuf>,
    pub steam_app_id: Option<String>,
    pub is_wineserver: bool,
}

/// /proc'taki tüm süreçleri tarar, Wine'a ait olanları döndürür.
///
/// `use_env = false` ortam değişkenlerini yok sayar (socket yöntemini test etmek için).
pub fn find_wine_processes(use_env: bool) -> Vec<WineProcess> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return out;
    };
    let my_uid = current_uid();
    let sockets = wineserver_sockets(my_uid);

    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if let Some(p) = inspect_process(pid, &sockets, use_env) {
            out.push(p);
        }
    }
    out.sort_by_key(|p| p.pid);
    out
}

fn inspect_process(
    pid: u32,
    sockets: &HashMap<(u64, u64), PathBuf>,
    use_env: bool,
) -> Option<WineProcess> {
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    // Başka kullanıcıların süreçlerine erişemeyiz; sessizce atla.
    let loader = fs::read_link(proc_dir.join("exe")).ok()?;
    let loader_name = loader.file_name()?.to_string_lossy().to_string();
    if !is_wine_binary(&loader_name) {
        return None;
    }
    let is_wineserver = loader_name.starts_with("wineserver");

    let env = if use_env { read_environ(&proc_dir) } else { HashMap::new() };
    let cmdline = read_cmdline(&proc_dir);

    let windows_exe = if is_wineserver {
        None
    } else {
        cmdline.first().filter(|s| looks_like_windows_path(s)).cloned()
    };

    let (prefix, prefix_source) = detect_prefix(&proc_dir, &env, sockets);

    let wine_bin_dir = env
        .get("WINELOADER")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| loader.parent().map(Path::to_path_buf))
        .map(|d| normalize_wine_dir(&d));

    // umu "default" gibi sayısal olmayan değerler koyabilir
    let steam_app_id = env
        .get("SteamAppId")
        .or_else(|| env.get("SteamGameId"))
        .filter(|s| !s.is_empty() && s.as_str() != "0" && s.chars().all(|c| c.is_ascii_digit()))
        .cloned();

    Some(WineProcess {
        pid,
        loader,
        windows_exe,
        prefix,
        prefix_source,
        wine_bin_dir,
        steam_app_id,
        is_wineserver,
    })
}

/// Yeni wine/Proton'da süreç `<kök>/lib/wine/x86_64-unix/wine-preloader`'dan çalışır;
/// kurulum için gereken `wine` ise `<kök>/bin/wine`. Böyle bir dizini bin'e çevirir.
/// (Dikkat: `lib/wine/x86_64-unix/` içinde de `wine` adlı bir dosya var; önce bin'e bakılır.)
pub fn normalize_wine_dir(dir: &Path) -> PathBuf {
    for a in dir.ancestors() {
        let n = a.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if (n == "lib" || n == "lib64" || n == "lib32" || n.ends_with("-linux-gnu"))
            && let Some(root) = a.parent() {
                let bin = root.join("bin");
                if bin.join("wine").is_file() {
                    return bin;
                }
            }
    }
    dir.to_path_buf()
}

/// wine, wine64, wine-preloader, wine64-preloader, wineserver ...
/// winecfg/winetricks gibi araçlar da "wine" ile başlar ama onlar zaten
/// wine-preloader üzerinden çalışır, exe linki preloader'ı gösterir.
fn is_wine_binary(name: &str) -> bool {
    matches!(
        name,
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "wineserver" | "wineserver64"
    )
}

fn looks_like_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || s.starts_with("\\\\")
}

fn detect_prefix(
    proc_dir: &Path,
    env: &HashMap<String, String>,
    sockets: &HashMap<(u64, u64), PathBuf>,
) -> (Option<PathBuf>, Option<PrefixSource>) {
    if let Some(p) = env.get("WINEPREFIX").filter(|s| !s.is_empty()) {
        return (Some(PathBuf::from(p)), Some(PrefixSource::WinePrefixEnv));
    }
    if let Some(c) = env.get("STEAM_COMPAT_DATA_PATH").filter(|s| !s.is_empty()) {
        let pfx = Path::new(c).join("pfx");
        if pfx.is_dir() {
            return (Some(pfx), Some(PrefixSource::SteamCompatData));
        }
    }
    if let Some(p) = prefix_from_open_paths(proc_dir, sockets) {
        return (Some(p), Some(PrefixSource::ServerSocket));
    }
    if let Some(home) = env.get("HOME") {
        let p = Path::new(home).join(".wine");
        if p.is_dir() {
            return (Some(p), Some(PrefixSource::DefaultHome));
        }
    }
    (None, None)
}

/// Sürecin cwd'si ve açık dosyalarının üst dizinlerinde, bir wineserver
/// socket'iyle aynı (dev, inode) çiftine sahip dizini arar.
fn prefix_from_open_paths(
    proc_dir: &Path,
    sockets: &HashMap<(u64, u64), PathBuf>,
) -> Option<PathBuf> {
    if sockets.is_empty() {
        return None;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = fs::read_link(proc_dir.join("cwd")) {
        candidates.push(cwd);
    }
    if let Ok(fds) = fs::read_dir(proc_dir.join("fd")) {
        for fd in fds.flatten() {
            if let Ok(target) = fs::read_link(fd.path())
                && target.is_absolute() {
                    candidates.push(target);
                }
        }
    }
    for c in candidates {
        for dir in c.ancestors() {
            if let Ok(md) = fs::metadata(dir)
                && sockets.contains_key(&(md.dev(), md.ino())) {
                    return Some(dir.to_path_buf());
                }
        }
    }
    None
}

/// server-<dev hex>-<inode hex> dizinlerini (dev, inode) → yol eşlemesine çevirir.
/// Her dizin bir prefix'e ait wineserver'ı temsil eder. Yeni wine sürümleri
/// /run/user/UID/wine altını, eskileri /tmp/.wine-UID altını kullanır.
pub fn wineserver_sockets(uid: u32) -> HashMap<(u64, u64), PathBuf> {
    let mut map = HashMap::new();
    let bases = [
        PathBuf::from(format!("/run/user/{uid}/wine")),
        PathBuf::from(format!("/tmp/.wine-{uid}")),
    ];
    for base in bases {
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(key) = parse_server_dir_name(&name) {
                map.insert(key, e.path());
            }
        }
    }
    map
}

fn parse_server_dir_name(name: &str) -> Option<(u64, u64)> {
    let rest = name.strip_prefix("server-")?;
    let (dev, ino) = rest.split_once('-')?;
    Some((
        u64::from_str_radix(dev, 16).ok()?,
        u64::from_str_radix(ino, 16).ok()?,
    ))
}

fn read_environ(proc_dir: &Path) -> HashMap<String, String> {
    let Ok(raw) = fs::read(proc_dir.join("environ")) else {
        return HashMap::new();
    };
    raw.split(|b| *b == 0)
        .filter_map(|kv| {
            let s = String::from_utf8_lossy(kv);
            let (k, v) = s.split_once('=')?;
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

fn read_cmdline(proc_dir: &Path) -> Vec<String> {
    let Ok(raw) = fs::read(proc_dir.join("cmdline")) else {
        return Vec::new();
    };
    raw.split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_string())
        .collect()
}

fn current_uid() -> u32 {
    fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_dir_name_parses_hex() {
        assert_eq!(
            parse_server_dir_name("server-811-1aa370d"),
            Some((0x811, 0x1aa370d))
        );
        assert_eq!(parse_server_dir_name("server-x"), None);
        assert_eq!(parse_server_dir_name("other"), None);
    }

    #[test]
    fn windows_path_detection() {
        assert!(looks_like_windows_path("C:\\windows\\system32\\notepad.exe"));
        assert!(looks_like_windows_path("Z:\\home\\a\\game.exe"));
        assert!(!looks_like_windows_path("/usr/bin/wine"));
    }

    #[test]
    fn proton_lib_dir_maps_to_bin() {
        let tmp = std::env::temp_dir().join(format!("depfinder-wd-{}", std::process::id()));
        fs::create_dir_all(tmp.join("files/bin")).unwrap();
        fs::create_dir_all(tmp.join("files/lib/wine/x86_64-unix")).unwrap();
        fs::write(tmp.join("files/bin/wine"), b"").unwrap();
        fs::write(tmp.join("files/lib/wine/x86_64-unix/wine"), b"").unwrap();
        assert_eq!(normalize_wine_dir(&tmp.join("files/lib/wine/x86_64-unix")), tmp.join("files/bin"));
        assert_eq!(normalize_wine_dir(&tmp.join("files/bin")), tmp.join("files/bin"));
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn wine_binary_names() {
        assert!(is_wine_binary("wine64-preloader"));
        assert!(is_wine_binary("wineserver"));
        assert!(!is_wine_binary("winetricks"));
        assert!(!is_wine_binary("steam"));
    }
}
