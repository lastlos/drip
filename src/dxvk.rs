//! DXVK (Direct3D 8/9/10/11 → Vulkan): kurulu sürüm, ekran kartıyla uyumsuzluk teşhisi, sürüm değiştirme.
//!
//! Doğrulananlar (DXVK kaynağı + gerçek DLL/log, 2026-12-08):
//!   - Sürüm DLL'de "DXVK: \0" dizesinden hemen sonra "v2.3\0" olarak durur (resmi sürümler).
//!     Proton/GE derlemelerinde dize parçalı ("v3.2-11-H…"); ilk "vX.Y" eşleşmesi yine doğru.
//!   - DXVK oyunun çalışma dizinine <exe>_dxgi.log / _d3d11.log / _d3d9.log yazar; ilk satırlarda
//!     "info:  DXVK: v2.1-5-g08118131". Uyumsuz kart: "  Skipping: Device does not support Vulkan 1.3"
//!     ya da "Skipping: Device does not support required feature '…'", hiç kart kalmazsa
//!     "DXVK: No adapters found. … A Vulkan 1.3 capable setup is required." Vulkan hiç yoksa
//!     "Failed to create Vulkan instance" / "Failed to load vulkan-1 library".
//!   - DXVK 2.0'dan beri Vulkan 1.3 gerekir; 1.10.3 Vulkan 1.1 ile çalışan son sürüm.
//!   - Sürümler: https://github.com/doitsujin/dxvk/releases/download/v<V>/dxvk-<V>.tar.gz → dxvk-<V>/{x64,x32}/*.dll
//!
//! Başlatıcılar (Proton, Lutris, Bottles, umu) DXVK'yi her açılışta prefix'e kendileri kopyalar;
//! orada prefix'e kurulan sürüm kalıcı olmaz → DLL'ler oyunun exe'sinin yanına konur (Wine önce
//! uygulama dizinine bakar). Düz wine'da prefix'e (system32/syswow64 + override) kurulur.

use crate::prefix::{Prefix, find_case_insensitive, version_cmp};
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

/// DXVK'nin yerine geçtiği DLL'ler (sürüme göre bazıları pakette yok: d3d8 ≥ 2.4, d3d10/d3d10_1 ≤ 1.x)
pub const DXVK_DLLS: &[&str] = &["d3d8", "d3d9", "d3d10", "d3d10_1", "d3d10core", "d3d11", "dxgi"];

/// Bilinen sürümler (eskiden yeniye). Elle başka sürüm de verilebilir; öneri bu listeden seçilir.
pub const KNOWN_VERSIONS: &[&str] = &[
    "1.10.3", "2.0", "2.1", "2.2", "2.3", "2.3.1", "2.4", "2.4.1", "2.5", "2.5.1", "2.5.2", "2.5.3", "2.6", "2.6.1",
    "2.6.2", "2.7", "2.7.1", "3.0", "3.0.1", "3.0.2", "3.1", "3.1.1", "3.2", "3.2.1",
];
/// Vulkan 1.3'ü olmayan kartlar için son sürüm
pub const LEGACY_VERSION: &str = "1.10.3";

static RE_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"v(\d+\.\d+(?:\.\d+)?)").unwrap());

/// Bu dosya DXVK mı (wine'ın kendi d3d11'i değil), sürümü ne? Some(None): DXVK ama sürüm okunamadı.
pub fn dll_version(path: &Path) -> Option<Option<String>> {
    let data = fs::read(path).ok()?;
    let marker = b"DXVK: \0";
    let pos = data.windows(marker.len()).position(|w| w == marker)?;
    // Resmi sürüm: işaretten sonraki ilk NUL-olmayan dize
    let after = &data[pos + marker.len()..(pos + marker.len() + 64).min(data.len())];
    let text: String = after.iter().skip_while(|b| **b == 0).take_while(|b| **b != 0).map(|b| *b as char).collect();
    if let Some(c) = RE_VERSION.captures(&text) {
        return Some(Some(c[1].to_string()));
    }
    // Parçalı derleme (Proton/GE): dosyadaki ilk makul vX.Y (v10.0.0 gibi Windows SDK dizelerini atla)
    let all = String::from_utf8_lossy(&data);
    Some(
        RE_VERSION
            .captures_iter(&all)
            .map(|c| c[1].to_string())
            .find(|v| v.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| (1..10).contains(&m))),
    )
}

/// Bir dizindeki DXVK: (sürüm, d3d11/dxgi/d3d9 yolu)
pub fn dxvk_in_dir(dir: &Path) -> Option<(Option<String>, PathBuf)> {
    ["dxgi.dll", "d3d11.dll", "d3d9.dll"].iter().find_map(|n| {
        let p = find_case_insensitive(dir, n)?;
        dll_version(&p).map(|v| (v, p))
    })
}

/// DXVK'yi kimin yönettiği / nereye kurulacağı
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// Düz wine: prefix'in system32/syswow64'ü + DllOverrides
    Prefix,
    /// Başlatıcı prefix'i her açılışta yeniler: exe'nin yanına
    GameDir(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Ekran kartı/sürücü bu DXVK'nin istediğini karşılamıyor
    Incompatible { reason: String, needs_vulkan_13: bool },
    /// Vulkan hiç başlatılamadı (sürücü / 32-bit sürücü eksik) — DXVK sürümü çözmez
    NoVulkan { reason: String },
}

/// DXVK log satırından teşhis. "Skipping" yalnız bir kartın atlandığını söyler (llvmpipe vb. normal);
/// karar `LogVerdict` ile tüm log üzerinden verilir.
#[derive(Debug, Default, Clone)]
pub struct LogVerdict {
    pub version: Option<String>,
    /// "Device does not support …" gerekçeleri
    pub skipped: Vec<String>,
    pub no_adapters: bool,
    pub device_failed: Option<String>,
    pub no_vulkan: Option<String>,
    pub lines: Vec<String>,
}

static RE_LOG_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"DXVK: v(\d+\.\d+(?:\.\d+)?)").unwrap());

impl LogVerdict {
    /// Bir satırı işle; DXVK'ye ait bir belirtiyse true.
    pub fn feed(&mut self, line: &str) -> bool {
        let l = line.trim_end();
        if let Some(c) = RE_LOG_VERSION.captures(l) {
            self.version.get_or_insert_with(|| c[1].to_string());
            return false;
        }
        let hit = if let Some(i) = l.find("Skipping: Device does not support") {
            let r = l[i + "Skipping: ".len()..].to_string();
            if !self.skipped.contains(&r) {
                self.skipped.push(r);
            }
            true
        } else if l.contains("DXVK: No adapters found") {
            self.no_adapters = true;
            true
        } else if l.contains("Failed to create Vulkan instance") || l.contains("Failed to load vulkan-1") {
            self.no_vulkan.get_or_insert_with(|| l.trim_start_matches(|c: char| !c.is_ascii_uppercase()).to_string());
            true
        } else if l.contains("Failed to create Vulkan device") || l.contains("Failed to create D3D11 device") {
            self.device_failed.get_or_insert_with(|| l.trim_start_matches(|c: char| !c.is_ascii_uppercase()).to_string());
            true
        } else {
            false
        };
        if hit && self.lines.len() < 8 {
            self.lines.push(l.to_string());
        }
        hit
    }

    pub fn problem(&self) -> Option<Problem> {
        if let Some(r) = &self.no_vulkan {
            return Some(Problem::NoVulkan { reason: r.clone() });
        }
        let needs_13 = self.skipped.iter().any(|s| s.contains("Vulkan 1.3"));
        if self.no_adapters {
            let reason = if self.skipped.is_empty() {
                "DXVK found no usable graphics card".to_string()
            } else {
                format!("DXVK skipped the graphics card: {}", self.skipped.join("; "))
            };
            return Some(Problem::Incompatible { reason, needs_vulkan_13: needs_13 });
        }
        self.device_failed.as_ref().map(|d| Problem::Incompatible {
            reason: format!("DXVK could not create the device: {d}"),
            needs_vulkan_13: needs_13,
        })
    }
}

/// DXVK'nin oyunun yanına yazdığı log dosyaları (<exe adı>_dxgi.log …), en yeni önce.
pub fn log_files(app_dir: &Path, exe_stem: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["dxgi", "d3d11", "d3d10core", "d3d9", "d3d8"]
        .iter()
        .filter_map(|k| find_case_insensitive(app_dir, &format!("{exe_stem}_{k}.log")))
        .collect();
    v.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok()));
    v
}

/// Oyunun DXVK loglarından teşhis (log yoksa None).
pub fn analyze_logs(app_dir: &Path, exe_stem: &str) -> Option<(LogVerdict, Vec<PathBuf>)> {
    let files = log_files(app_dir, exe_stem);
    if files.is_empty() {
        return None;
    }
    let mut v = LogVerdict::default();
    for f in &files {
        let Ok(text) = fs::read(f) else { continue };
        for line in String::from_utf8_lossy(&text).lines().take(20_000) {
            v.feed(line);
        }
    }
    Some((v, files))
}

#[derive(Debug, Clone)]
pub struct Gpu {
    pub name: String,
    /// Vulkan API (major, minor)
    pub api: (u32, u32),
    pub software: bool,
}

/// `vulkaninfo --summary`'den kartlar (yoksa boş). llvmpipe gibi yazılım sürücüleri işaretlenir.
pub fn gpus() -> Vec<Gpu> {
    let Ok(out) = Command::new("vulkaninfo").arg("--summary").output() else { return Vec::new() };
    parse_vulkaninfo(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_vulkaninfo(text: &str) -> Vec<Gpu> {
    let mut out = Vec::new();
    let mut api = None;
    let mut software = false;
    for l in text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "apiVersion" => {
                let mut it = v.split('.').map(|x| x.trim().parse::<u32>().unwrap_or(0));
                api = Some((it.next().unwrap_or(0), it.next().unwrap_or(0)));
            }
            "deviceType" => software = v.contains("CPU"),
            "deviceName" => {
                let name = v.to_string();
                let sw = software || name.to_ascii_lowercase().contains("llvmpipe");
                out.push(Gpu { name, api: api.take().unwrap_or((0, 0)), software: sw });
                software = false;
            }
            _ => {}
        }
    }
    out
}

/// Asıl kartlar (yazılım sürücüleri hariç)
pub fn hardware_gpus() -> Vec<Gpu> {
    gpus().into_iter().filter(|g| !g.software).collect()
}

fn major_minor(v: &str) -> (u64, u64) {
    let mut it = v.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Önerilecek sürüm: Vulkan 1.3 yoksa 1.10.3; değilse kurulu sürümden bir küçük seri gerisindeki son sürüm.
pub fn recommend(current: Option<&str>, needs_vulkan_13: bool) -> &'static str {
    let no_13 = needs_vulkan_13 || {
        let g = hardware_gpus();
        !g.is_empty() && g.iter().all(|g| g.api < (1, 3))
    };
    if no_13 {
        return LEGACY_VERSION;
    }
    let Some(cur) = current else { return LEGACY_VERSION };
    let cur_mm = major_minor(cur);
    KNOWN_VERSIONS
        .iter()
        .rev()
        .find(|v| major_minor(v) < cur_mm)
        .copied()
        .unwrap_or(LEGACY_VERSION)
}

/// Statik kontrol (oyun çalıştırılmadan): kurulu DXVK ≥ 2.0 ama hiçbir kartta Vulkan 1.3 yok.
pub fn static_incompatibility(version: &str) -> Option<String> {
    if major_minor(version) < (2, 0) {
        return None;
    }
    let g = hardware_gpus();
    if g.is_empty() || g.iter().any(|g| g.api >= (1, 3)) {
        return None;
    }
    let names: Vec<String> = g.iter().map(|g| format!("{} (Vulkan {}.{})", g.name, g.api.0, g.api.1)).collect();
    Some(format!("DXVK {version} needs Vulkan 1.3; {} does not have it", names.join(", ")))
}

/// Prefix'i bir başlatıcı mı yönetiyor (DXVK'yi her açılışta yeniden kopyalar)?
pub fn launcher_managed(prefix: &Path) -> bool {
    crate::install::steam_appid_of(prefix).is_some() || crate::launchers::wine_for_prefix(prefix).is_some()
}

pub fn placement(prefix: &Path, exe: Option<&Path>) -> Option<Placement> {
    if launcher_managed(prefix) {
        exe.and_then(|e| e.parent()).map(|d| Placement::GameDir(d.to_path_buf()))
    } else {
        Some(Placement::Prefix)
    }
}

/// Programın gerçekte kullanacağı DXVK: önce exe'nin yanındaki, sonra prefix'teki.
pub fn effective(prefix: &Prefix, exe: &Path, is_64: bool) -> Option<(Option<String>, PathBuf)> {
    exe.parent()
        .and_then(dxvk_in_dir)
        .or_else(|| dxvk_in_dir(&prefix.system_dir(is_64)))
}

/// Sürüm paketini indirir ve açar (önbellekte varsa tekrar indirmez). Dönen: dxvk-<V> dizini.
pub fn fetch(version: &str) -> Result<PathBuf> {
    if !version.chars().all(|c| c.is_ascii_digit() || c == '.') || version.is_empty() {
        bail!("not a DXVK version: {version}");
    }
    let cache = crate::install::cache_dir().context("could not determine the cache directory")?.join("dxvk");
    let dir = cache.join(format!("dxvk-{version}"));
    if dir.join("x64").is_dir() && dir.join("x32").is_dir() {
        return Ok(dir);
    }
    fs::create_dir_all(&cache)?;
    let file = format!("dxvk-{version}.tar.gz");
    let url = format!("https://github.com/doitsujin/dxvk/releases/download/v{version}/{file}");
    let tgz = crate::install::download(&url, &file, None)?;
    let st = Command::new("tar").arg("-xzf").arg(&tgz).arg("-C").arg(&cache).status().context("could not run tar")?;
    if !st.success() || !dir.join("x64").is_dir() {
        bail!("{file} did not unpack into dxvk-{version}/x64 and x32");
    }
    Ok(dir)
}

/// Bir sürüm paketinin bir mimari için DLL'leri: (ad, kaynak yol)
pub fn package_dlls(pkg: &Path, is_64: bool) -> Vec<(String, PathBuf)> {
    let sub = pkg.join(if is_64 { "x64" } else { "x32" });
    DXVK_DLLS
        .iter()
        .map(|d| (format!("{d}.dll"), sub.join(format!("{d}.dll"))))
        .filter(|(_, p)| p.is_file())
        .collect()
}

/// Kurulumun değiştireceği dosyalar (yedek için): hedef yol listesi.
pub fn targets(prefix: &Prefix, placement: &Placement, exe_is_64: bool, pkg_dlls: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match placement {
        Placement::GameDir(dir) => {
            out.extend(pkg_dlls.iter().map(|d| find_case_insensitive(dir, d).unwrap_or_else(|| dir.join(d))));
            let _ = exe_is_64;
        }
        Placement::Prefix => {
            let dirs: Vec<PathBuf> = if prefix.is_64bit() {
                vec![prefix.windows().join("system32"), prefix.windows().join("syswow64")]
            } else {
                vec![prefix.windows().join("system32")]
            };
            for d in dirs {
                out.extend(pkg_dlls.iter().map(|n| find_case_insensitive(&d, n).unwrap_or_else(|| d.join(n))));
            }
        }
    }
    out
}

/// DLL'leri yerine koyar. Override'ları (Prefix yerleşiminde) çağıran yazar.
pub fn install_files(pkg: &Path, prefix: &Prefix, placement: &Placement, exe_is_64: bool) -> Result<Vec<String>> {
    let copy = |src: &Path, dir: &Path, name: &str| -> Result<()> {
        let dst = find_case_insensitive(dir, name).unwrap_or_else(|| dir.join(name));
        // Proton prefix'lerinde DXVK DLL'leri sembolik bağ olabilir: bağı kaldır, dosya yaz.
        if dst.is_symlink() {
            fs::remove_file(&dst)?;
        }
        let tmp = dir.join(format!(".{name}.drip-tmp"));
        fs::copy(src, &tmp).with_context(|| format!("could not write {}", tmp.display()))?;
        fs::rename(&tmp, &dst).with_context(|| format!("could not replace {}", dst.display()))?;
        Ok(())
    };
    let mut names = Vec::new();
    match placement {
        Placement::GameDir(dir) => {
            for (n, src) in package_dlls(pkg, exe_is_64) {
                copy(&src, dir, &n)?;
                names.push(n);
            }
        }
        Placement::Prefix => {
            let pairs: Vec<(PathBuf, bool)> = if prefix.is_64bit() {
                vec![(prefix.windows().join("system32"), true), (prefix.windows().join("syswow64"), false)]
            } else {
                vec![(prefix.windows().join("system32"), false)]
            };
            for (dir, b64) in pairs {
                for (n, src) in package_dlls(pkg, b64) {
                    copy(&src, &dir, &n)?;
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
        }
    }
    if names.is_empty() {
        bail!("the DXVK package has no DLLs");
    }
    Ok(names)
}

/// Kurulumdan sonra: hedefteki sürüm istenen mi?
pub fn verify(prefix: &Prefix, placement: &Placement, exe_is_64: bool, version: &str) -> bool {
    let dir = match placement {
        Placement::GameDir(d) => d.clone(),
        Placement::Prefix => prefix.system_dir(exe_is_64),
    };
    matches!(dxvk_in_dir(&dir), Some((Some(v), _)) if version_cmp(&v, version).is_eq())
}

/// Bir program için DXVK değerlendirmesi (tarama ve kurulum planı ortak kullanır).
#[derive(Debug, Clone)]
pub enum Assessment {
    /// DXVK bu kartla çalışmıyor; `suggest` sürümü önerilir. `from_log`: oyunun kendi DXVK logundan (kesin).
    Incompatible { current: Option<String>, reason: String, suggest: &'static str, from_log: bool },
    /// Vulkan hiç başlamadı: sürücü sorunu, DXVK sürümü çözmez
    NoVulkan { reason: String },
}

/// Program için kurulu DXVK'yi, oyunun DXVK loglarını ve kartın Vulkan sürümünü birlikte değerlendirir.
pub fn assess(prefix: &Prefix, exe: &Path, is_64: bool) -> Option<Assessment> {
    let installed = effective(prefix, exe, is_64);
    let current = installed.as_ref().and_then(|(v, _)| v.clone());
    let app_dir = exe.parent()?;
    let stem = exe.file_stem()?.to_string_lossy().to_string();
    if let Some((verdict, files)) = analyze_logs(app_dir, &stem) {
        // Log, şu an kurulu DXVK'den eskiyse (sürüm değiştirildikten sonra oyun açılmadıysa) bayattır.
        let log_time = files.iter().filter_map(|f| fs::metadata(f).and_then(|m| m.modified()).ok()).max();
        let dll_time = installed.as_ref().and_then(|(_, p)| fs::metadata(p).and_then(|m| m.modified()).ok());
        let stale = matches!((log_time, dll_time), (Some(l), Some(d)) if l < d);
        if !stale {
            match verdict.problem() {
                Some(Problem::NoVulkan { reason }) => return Some(Assessment::NoVulkan { reason }),
                Some(Problem::Incompatible { reason, needs_vulkan_13 }) => {
                    let cur = verdict.version.clone().or(current);
                    let suggest = recommend(cur.as_deref(), needs_vulkan_13);
                    let file = files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    return Some(Assessment::Incompatible {
                        reason: format!("{reason} (from {file})"),
                        current: cur,
                        suggest,
                        from_log: true,
                    });
                }
                None => {}
            }
        }
    }
    let cur = current?;
    let reason = static_incompatibility(&cur)?;
    Some(Assessment::Incompatible { suggest: recommend(Some(&cur), true), current: Some(cur), reason, from_log: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_verdicts() {
        // Gerçek, sorunsuz bir oyunun dxgi logundan: uyumsuzluk YOK, sürüm okunur
        let mut ok = LogVerdict::default();
        for l in [
            "info:  Game: game.exe",
            "info:  DXVK: v2.1-5-g08118131",
            "err:   DXGI: Failed to parse display metadata + colorimetry info, using blank.",
            "info:    Skipping: Software driver",
        ] {
            ok.feed(l);
        }
        assert_eq!(ok.version.as_deref(), Some("2.1"));
        assert!(ok.problem().is_none());

        // Kart Vulkan 1.3 desteklemiyor (mesajlar DXVK kaynağından)
        let mut bad = LogVerdict::default();
        for l in [
            "info:  DXVK: v2.3",
            "info:  Found device: GeForce GTX 670 (NVIDIA 470.0.0)",
            "info:    Skipping: Device does not support Vulkan 1.3",
            "warn:  DXVK: No adapters found. Please check your device filter settings",
        ] {
            bad.feed(l);
        }
        match bad.problem() {
            Some(Problem::Incompatible { needs_vulkan_13: true, reason }) => assert!(reason.contains("Vulkan 1.3"), "{reason}"),
            p => panic!("{p:?}"),
        }
        assert_eq!(recommend(Some("2.3"), true), "1.10.3");

        let mut feat = LogVerdict::default();
        feat.feed("info:    Skipping: Device does not support required feature 'robustness2' (extension: VK_EXT_robustness2)");
        feat.feed("warn:  DXVK: No adapters found. Please check your device filter settings");
        assert!(matches!(feat.problem(), Some(Problem::Incompatible { needs_vulkan_13: false, .. })));

        let mut nv = LogVerdict::default();
        nv.feed("err:   DxvkInstance::createInstance: Failed to create Vulkan instance");
        assert!(matches!(nv.problem(), Some(Problem::NoVulkan { .. })));
    }

    #[test]
    fn recommendation_steps_back_one_series() {
        // Vulkan 1.3 olan bir makinede (needs_13 = false ve kart bilgisi yoksa) seri geri gider
        let r = |cur| KNOWN_VERSIONS.iter().rev().find(|v| major_minor(v) < major_minor(cur)).copied();
        assert_eq!(r("3.2.1"), Some("3.1.1"));
        assert_eq!(r("2.3"), Some("2.2"));
        assert_eq!(r("2.0"), Some("1.10.3"));
    }

    #[test]
    fn vulkaninfo_summary() {
        let text = "Devices:\n========\nGPU0:\n\tapiVersion         = 1.4.312\n\tdeviceType         = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU\n\tdeviceName         = NVIDIA GeForce GTX 970\nGPU1:\n\tapiVersion         = 1.2.318\n\tdeviceType         = PHYSICAL_DEVICE_TYPE_CPU\n\tdeviceName         = llvmpipe (LLVM 20.1.2, 256 bits)\n";
        let g = parse_vulkaninfo(text);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].api, (1, 4));
        assert!(!g[0].software && g[1].software);
    }

    #[test]
    fn version_from_release_dll_if_cached() {
        // Önbellekte gerçek bir DXVK paketi varsa sürümü ondan oku (yoksa atla)
        let Some(cache) = crate::install::default_cache_dir() else { return };
        for v in ["2.3", "1.10.3"] {
            let p = cache.join(format!("dxvk/dxvk-{v}/x64/dxgi.dll"));
            if p.is_file() {
                assert_eq!(dll_version(&p), Some(Some(v.to_string())));
            }
        }
    }
}
