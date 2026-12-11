//! Wine prefix'i hakkında sorular: bir DLL gerçek (native) mi, wine'ın kendi
//! (builtin) kopyası mı, yok mu; registry değerleri; kurulu runtime'lar.
//!
//! Dikkat (doğrulandı): Wine Mono, `NET Framework Setup\NDP\v4\Full` anahtarını
//! "Release=4.8.1" olarak yazar. Bu anahtar gerçek .NET'in kanıtı DEĞİLDİR;
//! gerçek .NET Framework dosya sisteminden (clr.dll / mscorwks.dll) anlaşılır.

use crate::pe;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DllState {
    /// Gerçek Windows DLL'i (winetricks veya oyun kurucusu koymuş)
    Native(PathBuf),
    /// Wine'ın kendi gerçeklemesi
    Builtin(PathBuf),
    Absent,
}

pub struct Prefix {
    pub root: PathBuf,
    registry: OnceLock<Registry>,
    winsxs: OnceLock<Vec<PathBuf>>,
}

/// system.reg'in anahtar → (değer adı → ham değer) tablosu; hepsi küçük harf.
#[derive(Default)]
pub struct Registry {
    keys: HashMap<String, HashMap<String, String>>,
}

impl Registry {
    pub fn parse(text: &str) -> Registry {
        let mut keys: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut current: Option<String> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix('[') {
                // [Software\\Microsoft\\X] 1752327303
                current = rest.rfind(']').map(|i| unescape_reg(&rest[..i]).to_ascii_lowercase());
                if let Some(k) = &current {
                    keys.entry(k.clone()).or_default();
                }
                continue;
            }
            let Some(k) = &current else { continue };
            let Some(rest) = line.strip_prefix('"') else { continue };
            // "ad"=değer — ad içinde \" kaçışı olabilir
            let mut name = String::new();
            let mut chars = rest.char_indices();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => {
                        if let Some((_, n)) = chars.next() {
                            name.push(n);
                        }
                    }
                    '"' => {
                        end = Some(i);
                        break;
                    }
                    _ => name.push(c),
                }
            }
            let Some(end) = end else { continue };
            let Some(value) = rest[end + 1..].strip_prefix('=') else { continue };
            let value = match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                Some(s) => unescape_reg(s),
                None => value.to_string(),
            };
            keys.get_mut(k).unwrap().insert(name.to_ascii_lowercase(), value);
        }
        Registry { keys }
    }

    /// Anahtar yolu tek ters bölüyle verilir: `Software\Microsoft\X`
    pub fn key(&self, path: &str) -> Option<&HashMap<String, String>> {
        self.keys.get(&path.to_ascii_lowercase())
    }

    pub fn value(&self, path: &str, name: &str) -> Option<&str> {
        self.key(path)?.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    /// Herhangi bir anahtarda verilen ad=değer var mı (örn. DisplayName=Wine Mono Runtime)
    pub fn any_value_eq(&self, name: &str, value: &str) -> bool {
        let name = name.to_ascii_lowercase();
        self.keys.values().any(|m| m.get(&name).is_some_and(|v| v.eq_ignore_ascii_case(value)))
    }
}

fn unescape_reg(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub const WEBVIEW2_CLIENT: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

impl Prefix {
    pub fn new(root: impl Into<PathBuf>) -> Prefix {
        Prefix { root: root.into(), registry: OnceLock::new(), winsxs: OnceLock::new() }
    }

    /// Dizin gerçekten bir wine prefix'i mi?
    pub fn looks_valid(path: &Path) -> bool {
        path.join("system.reg").is_file() && path.join("drive_c").is_dir()
    }

    pub fn windows(&self) -> PathBuf {
        self.root.join("drive_c/windows")
    }

    pub fn is_64bit(&self) -> bool {
        self.windows().join("syswow64").is_dir()
    }

    /// Verilen bitlikteki program DLL'leri nerede arar
    pub fn system_dir(&self, binary_is_64: bool) -> PathBuf {
        if !binary_is_64 && self.is_64bit() {
            self.windows().join("syswow64")
        } else {
            self.windows().join("system32")
        }
    }

    pub fn registry(&self) -> &Registry {
        self.registry.get_or_init(|| {
            fs::read(self.root.join("system.reg"))
                .map(|b| Registry::parse(&String::from_utf8_lossy(&b)))
                .unwrap_or_default()
        })
    }

    /// user.reg (HKCU) — önbelleksiz, her çağrıda diskten okunur
    pub fn user_registry(&self) -> Registry {
        fs::read(self.root.join("user.reg"))
            .map(|b| Registry::parse(&String::from_utf8_lossy(&b)))
            .unwrap_or_default()
    }

    /// EdgeUpdate servisleri otomatik/elle başlatılabilir durumda mı (Start != 4)?
    /// Açıksa servis prefix'te her wine açılışında başlar ve hiç kapanmaz →
    /// `wineserver -w` (winetricks dahil) sonsuza kadar bekler.
    pub fn edgeupdate_service_enabled(&self) -> bool {
        ["edgeupdate", "edgeupdatem"].iter().any(|svc| {
            self.registry()
                .value(&format!(r"System\CurrentControlSet\Services\{svc}"), "Start")
                .is_some_and(|v| v != "dword:00000004")
        })
    }

    pub fn dll_state(&self, dll: &str, binary_is_64: bool) -> DllState {
        let dir = self.system_dir(binary_is_64);
        let sys = match find_case_insensitive(&dir, dll) {
            None => DllState::Absent,
            Some(path) if file_is_wine_builtin(&path) => DllState::Builtin(path),
            Some(path) => return DllState::Native(path),
        };
        // VC++ 2005/2008 (msvcr80/90, mfc80/90…) gerçek kopyalarını system32'ye değil
        // winsxs'e kurar; program onları manifest ile oradan yükler (doğrulandı).
        match self.winsxs_native(dll, binary_is_64) {
            Some(p) => DllState::Native(p),
            None => sys,
        }
    }

    /// winsxs/<x86_|amd64_>…/<dll> altında gerçek (wine'ın olmayan) bir kopya.
    fn winsxs_native(&self, dll: &str, binary_is_64: bool) -> Option<PathBuf> {
        let arch = if binary_is_64 { "amd64_" } else { "x86_" };
        let dirs = self.winsxs.get_or_init(|| {
            fs::read_dir(self.windows().join("winsxs"))
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
                .unwrap_or_default()
        });
        dirs.iter()
            .filter(|d| {
                d.file_name()
                    .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with(arch))
            })
            .filter_map(|d| find_case_insensitive(d, dll))
            .find(|p| !file_is_wine_builtin(p))
    }

    /// WebView2 runtime sürümü — registry kaydı VE msedgewebview2.exe birlikte olmalı.
    /// Prefix'teki WebView2 kullanıcı veri klasörleri (…/EBWebView) ve onları en son yazan
    /// runtime sürümü (`Local State` → "last_version"). Bu sürümden ESKİ bir WebView2 bu
    /// veriyi açınca okuyamaz ve siler (uygulama kayıtları gider) — kurulum buna bakar.
    pub fn webview2_profiles(&self) -> Vec<(PathBuf, String)> {
        let mut out = Vec::new();
        let Ok(users) = fs::read_dir(self.root.join("drive_c/users")) else { return out };
        for u in users.flatten() {
            for base in ["AppData/Local", "AppData/Roaming"] {
                find_ebwebview(&u.path().join(base), 4, &mut out);
            }
        }
        out.sort();
        out
    }

    /// Profillerin gerektirdiği en düşük WebView2 sürümü (en yeni last_version).
    pub fn webview2_required_version(&self) -> Option<(String, PathBuf)> {
        self.webview2_profiles()
            .into_iter()
            .max_by(|a, b| version_cmp(&a.1, &b.1))
            .map(|(dir, v)| (v, dir))
    }

    pub fn webview2(&self) -> WebView2State {
        let reg = self.registry();
        let pv = [
            format!(r"Software\Wow6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_CLIENT}"),
            format!(r"Software\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_CLIENT}"),
        ]
        .iter()
        .find_map(|k| reg.value(k, "pv").map(str::to_string))
        .filter(|v| !v.is_empty() && v != "0.0.0.0");
        let Some(pv) = pv else {
            return WebView2State::Missing;
        };
        for pf in ["Program Files (x86)", "Program Files"] {
            let exe = self
                .root
                .join("drive_c")
                .join(pf)
                .join("Microsoft/EdgeWebView/Application")
                .join(&pv)
                .join("msedgewebview2.exe");
            if exe.is_file() {
                return WebView2State::Installed(pv);
            }
        }
        WebView2State::Broken(pv)
    }

    /// Wine Mono kurulu VE onu yükleyecek mscoree.dll yerinde
    /// (winetricks remove_mono mscoree.dll'yi de siler; msi kurulumu geri koymaz — doğrulandı).
    pub fn mono_installed(&self) -> bool {
        let mono = self.windows().join("mono/mono-2.0").is_dir()
            || self.registry().any_value_eq("DisplayName", "Wine Mono Runtime");
        mono && !matches!(self.dll_state("mscoree.dll", false), DllState::Absent)
    }

    /// Gerçek .NET Framework 4.x (wine-mono değil)
    pub fn dotnet4_native(&self) -> bool {
        ["Framework", "Framework64"].iter().any(|fw| {
            self.windows().join("Microsoft.NET").join(fw).join("v4.0.30319/clr.dll").is_file()
        })
    }

    /// Gerçek .NET Framework 2.0/3.5
    pub fn dotnet2_native(&self) -> bool {
        ["Framework", "Framework64"].iter().any(|fw| {
            self.windows().join("Microsoft.NET").join(fw).join("v2.0.50727/mscorwks.dll").is_file()
        })
    }

    /// .NET (Core) 3+/5+ paylaşımlı framework sürümleri: ad → {"8.0.11", ...}
    pub fn dotnet_shared(&self, binary_is_64: bool) -> HashMap<String, BTreeSet<String>> {
        let pf = if binary_is_64 || !self.is_64bit() { "Program Files" } else { "Program Files (x86)" };
        let shared = self.root.join("drive_c").join(pf).join("dotnet/shared");
        let mut out: HashMap<String, BTreeSet<String>> = HashMap::new();
        if let Ok(names) = fs::read_dir(&shared) {
            for n in names.flatten() {
                let name = n.file_name().to_string_lossy().to_string();
                if let Ok(vers) = fs::read_dir(n.path()) {
                    for v in vers.flatten() {
                        out.entry(name.clone())
                            .or_default()
                            .insert(v.file_name().to_string_lossy().to_string());
                    }
                }
            }
        }
        out
    }

    /// XNA Framework derlemesi GAC'ta var mı
    pub fn xna_installed(&self) -> bool {
        [
            "assembly/GAC_32/Microsoft.Xna.Framework",
            "Microsoft.NET/assembly/GAC_32/Microsoft.Xna.Framework",
        ]
        .iter()
        .any(|p| self.windows().join(p).is_dir())
    }

    /// HKCU\Software\Wine\DllOverrides: DLL adı (küçük harf, ".dll" ve winetricks'in "*" öneki
    /// atılmış) → değer ("native,builtin", "builtin", "" = devre dışı).
    pub fn dll_overrides(&self) -> BTreeMap<String, String> {
        self.user_registry()
            .key(r"Software\Wine\DllOverrides")
            .map(|m| m.iter().map(|(k, v)| (normalize_override_name(k), v.trim().to_ascii_lowercase())).collect())
            .unwrap_or_default()
    }

    /// Programa özel Windows sürümü: HKCU\Software\Wine\AppDefaults\<exe>\Version
    /// Override'ı YALNIZCA native olan ("n", "native") ama system32/syswow64'te yalnızca Wine'ın kendi kopyası
    /// bulunan DLL'ler: Wine bunları hiç yükleyemez ("Failed to load module … c0000135", +module ile doğrulandı).
    /// Genelde DXVK/runtime kaldırıldıktan sonra kalan override'lar.
    pub fn native_only_without_native(&self) -> Vec<String> {
        let mut dirs = vec![self.windows().join("system32")];
        if self.is_64bit() {
            dirs.push(self.windows().join("syswow64"));
        }
        self.dll_overrides()
            .into_iter()
            .filter(|(_, v)| !v.is_empty() && v.split(',').all(|p| matches!(p.trim(), "n" | "native")))
            .filter(|(stem, _)| {
                let copies: Vec<PathBuf> =
                    dirs.iter().filter_map(|d| find_case_insensitive(d, &format!("{stem}.dll"))).collect();
                !copies.is_empty() && copies.iter().all(|p| file_is_wine_builtin(p))
            })
            .map(|(stem, _)| stem)
            .collect()
    }

    pub fn app_winver(&self, exe_name: &str) -> Option<String> {
        self.user_registry()
            .value(&format!(r"Software\Wine\AppDefaults\{exe_name}"), "Version")
            .map(|v| v.to_ascii_lowercase())
    }

    /// Prefix genelinde Wine'ın bildirdiği Windows sürümü ("win10", "winxp" …).
    /// Wine önce HKCU\Software\Wine "Version"a, yoksa HKLM'deki CurrentVersion'a bakar.
    pub fn global_winver(&self) -> Option<String> {
        if let Some(v) = self.user_registry().value(r"Software\Wine", "Version") {
            return Some(v.to_ascii_lowercase());
        }
        let reg = self.registry();
        let key = r"Software\Microsoft\Windows NT\CurrentVersion";
        let cur = reg.value(key, "CurrentVersion")?;
        let build: u32 = reg.value(key, "CurrentBuildNumber").or_else(|| reg.value(key, "CurrentBuild")).and_then(|b| b.parse().ok()).unwrap_or(0);
        Some(
            match cur {
                "10.0" | "6.3" if build >= 22000 => "win11",
                "10.0" | "6.3" if build >= 10240 => "win10",
                "6.3" => "win81",
                "6.2" => "win8",
                "6.1" => "win7",
                "6.0" => "vista",
                "5.2" => "win2003",
                "5.1" => "winxp",
                "5.0" => "win2k",
                _ => return None,
            }
            .to_string(),
        )
    }

    /// Bu program için geçerli Windows sürümü: programa özel ayar, yoksa prefix geneli.
    pub fn effective_winver(&self, exe_name: &str) -> Option<String> {
        self.app_winver(exe_name).or_else(|| self.global_winver())
    }

    /// Prefix'in wine'ının istediği eklenti kurucuları (appwiz.cpl'deki UTF-16 "wine-gecko-X-x86_64.msi"),
    /// sistem dizini başına: system32 → 64-bit (64-bit prefix'te), syswow64 → 32-bit.
    pub fn addon_files(&self, name_prefix: &str) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        for dir in ["system32", "syswow64"] {
            let d = self.windows().join(dir);
            if let Some(f) = utf16_msi_name(&d.join("appwiz.cpl"), name_prefix) {
                out.push((f, d));
            }
        }
        out
    }

    /// Wine Gecko: beklenen her mimari için `<sistem dizini>/gecko/<sürüm>/wine_gecko` var mı.
    /// `shared`: wine'ın kendi paylaşılan gecko dizinleri (dağıtım paketi / Proton). Oradaysa kurulum gerekmez.
    /// Döner: eksik kurucu dosyaları (boş = tamam). appwiz.cpl okunamazsa None.
    pub fn gecko_missing(&self, shared: &[PathBuf]) -> Option<Vec<String>> {
        let files = self.addon_files("wine-gecko-");
        if files.is_empty() {
            return None;
        }
        Some(
            files
                .into_iter()
                .filter(|(file, dir)| {
                    let Some((ver, arch)) = gecko_version_arch(file) else { return false };
                    let in_prefix = dir.join("gecko").join(&ver).join("wine_gecko").is_dir();
                    let unpacked = format!("wine-gecko-{ver}-{arch}");
                    let in_shared = shared.iter().any(|s| s.join(&unpacked).is_dir());
                    !(in_prefix || in_shared)
                })
                .map(|(f, _)| f)
                .collect(),
        )
    }

    /// Windows yolunu (C:\Games\x.exe) bu prefix'te Linux yoluna çevirir.
    pub fn unix_path(&self, win: &str) -> Option<PathBuf> {
        let b = win.as_bytes();
        if b.len() < 2 || b[1] != b':' {
            return None;
        }
        let drive = format!("{}:", (b[0] as char).to_ascii_lowercase());
        let base = fs::canonicalize(self.root.join("dosdevices").join(drive)).ok()?;
        let mut p = base;
        for part in win[2..].split('\\').filter(|s| !s.is_empty()) {
            p = find_case_insensitive(&p, part).unwrap_or_else(|| p.join(part));
        }
        Some(p)
    }
}

/// "*d3dx9_43" / "D3DX9_43.dll" → "d3dx9_43"
pub fn normalize_override_name(name: &str) -> String {
    let n = name.trim_start_matches('*').to_ascii_lowercase();
    n.strip_suffix(".dll").map(str::to_string).unwrap_or(n)
}

/// Override değeri native'i builtin'den önce mi yüklüyor ("native", "n,b", "native,builtin")?
pub fn override_prefers_native(value: &str) -> bool {
    value.split(',').next().is_some_and(|f| matches!(f.trim(), "native" | "n"))
}

/// "wine-gecko-2.47.4-x86_64.msi" → ("2.47.4", "x86_64")
pub fn gecko_version_arch(file: &str) -> Option<(String, String)> {
    let rest = file.strip_prefix("wine-gecko-")?.strip_suffix(".msi")?;
    let (ver, arch) = rest.rsplit_once("-x86").map(|(v, a)| (v, format!("x86{a}")))?;
    Some((ver.to_string(), arch))
}

/// Dosyada UTF-16LE "<önek>….msi" dizesini bulur (appwiz.cpl'deki eklenti adları).
pub fn utf16_msi_name(path: &Path, name_prefix: &str) -> Option<String> {
    let data = fs::read(path).ok()?;
    let needle: Vec<u8> = name_prefix.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut from = 0;
    while let Some(pos) = data[from..].windows(needle.len()).position(|w| w == needle.as_slice()) {
        let start = from + pos;
        let mut s = String::new();
        let mut i = start;
        while i + 1 < data.len() && !(data[i] == 0 && data[i + 1] == 0) && s.len() < 64 {
            s.push(u16::from_le_bytes([data[i], data[i + 1]]) as u8 as char);
            i += 2;
        }
        if s.ends_with(".msi") && s[name_prefix.len()..].starts_with(|c: char| c.is_ascii_digit()) {
            return Some(s);
        }
        from = start + needle.len();
    }
    None
}

fn find_ebwebview(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        if e.file_name().eq_ignore_ascii_case("EBWebView") {
            if let Some(v) = fs::read_to_string(p.join("Local State")).ok().and_then(|t| last_version(&t)) {
                out.push((p, v));
            }
        } else if depth > 0 {
            find_ebwebview(&p, depth - 1, out);
        }
    }
}

fn last_version(local_state: &str) -> Option<String> {
    let i = local_state.find("\"last_version\":\"")? + "\"last_version\":\"".len();
    let v: String = local_state[i..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    (!v.is_empty()).then_some(v)
}

/// "158.0.4370.61" ile "109.0.1518.140" gibi noktalı sürümleri sayısal karşılaştırır.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a).cmp(&parse(b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebView2State {
    Installed(String),
    /// Kayıt var ama dosyalar yok — yarım kalmış kurulum
    Broken(String),
    Missing,
}

/// Dosyanın ilk baytlarında wine'ın "builtin/placeholder DLL" imzası var mı.
fn file_is_wine_builtin(path: &Path) -> bool {
    let mut head = [0u8; 96];
    let n = fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    pe::is_wine_builtin(&head[..n])
}

/// Windows dosya adları büyük/küçük harf duyarsızdır; Linux'ta eşleşeni bul.
pub fn find_case_insensitive(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        e.file_name().to_string_lossy().eq_ignore_ascii_case(name).then(|| e.path())
    })
}

/// Bir exe'nin içinde bulunduğu prefix'i ata dizinlerden bulur.
pub fn enclosing_prefix(path: &Path) -> Option<PathBuf> {
    path.ancestors().skip(1).find(|a| Prefix::looks_valid(a)).map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = r#"WINE REGISTRY Version 2
[Software\\Wow6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}] 1796400032
#time=1dd84089712b3d2
"location"="C:\\Program Files (x86)\\Microsoft\\EdgeWebView\\Application"
"pv"="109.0.1518.140"

[Software\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full] 1752327303
"Install"=dword:00000001
"Release"=dword:00082348
"Ad \"tırnaklı\""="x"
"#;

    #[test]
    fn registry_parsing() {
        let r = Registry::parse(REG);
        assert_eq!(
            r.value(
                r"software\wow6432node\microsoft\edgeupdate\clients\{f3017226-fe2a-4295-8bdf-00c3a9a7e4c5}",
                "PV"
            ),
            Some("109.0.1518.140")
        );
        assert_eq!(
            r.value(r"Software\Wow6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}", "location"),
            Some(r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application")
        );
        assert_eq!(
            r.value(r"Software\Microsoft\NET Framework Setup\NDP\v4\Full", "Release"),
            Some("dword:00082348")
        );
        assert_eq!(r.value(r"Software\Microsoft\NET Framework Setup\NDP\v4\Full", "ad \"tırnaklı\""), Some("x"));
    }
}
