//! Grafik katmanları: Direct3D'yi Vulkan'a çeviren DXVK (D3D 8–11) ve vkd3d-proton (D3D 12).
//! Kurulu sürüm, ekran kartıyla uyumsuzluk teşhisi, sürüm değiştirme ya da Wine'ın kendi
//! Direct3D'sine (WineD3D / Wine vkd3d) dönüş.
//!
//! Doğrulananlar (kaynak + gerçek DLL/log, 2026-12-08):
//! DXVK:
//!   - Sürüm DLL'de "DXVK: \0" dizesinden sonra "v2.3\0" (resmi sürümler); Proton/GE'de parçalı ("v3.2-11-H…").
//!   - Oyunun çalışma dizinine <exe>_dxgi.log / _d3d11.log / _d3d9.log yazar: "info:  DXVK: v2.1-5-g…".
//!     Uyumsuz kart: "  Skipping: Device does not support Vulkan 1.3" / "… required feature '…'"; hiç kart kalmazsa
//!     "DXVK: No adapters found". Seçilen kart: "Device name:     : NVIDIA GeForce GTX 970".
//!     Kartın yapamadığı özellik seviyesi: "D3D11InternalCreateDevice: Minimum required feature level X not supported".
//!   - 2.0'dan beri Vulkan 1.3; 1.10.3 Vulkan 1.1 ile çalışan son sürüm.
//!   - https://github.com/doitsujin/dxvk/releases/download/v<V>/dxvk-<V>.tar.gz → dxvk-<V>/{x64,x32}
//!
//! vkd3d-proton:
//!   - Log dosyası yok, stderr'e yazar ("%04x:err:fonksiyon: …"): "Physical device %u does not support required
//!     Vulkan version, ignoring.", "No physical device available.", "Required … extension … is not supported.",
//!     "… This is required for correct operation."
//!   - 2.9'dan beri Vulkan 1.3 (include/vkd3d.h VKD3D_MIN_API_VERSION); 2.8 Vulkan 1.1 ile çalışan son sürüm.
//!   - DLL'de sürüm dizesi YOK (yalnız derleme özeti) → sürüm, DRIP'in kurulum kaydından okunur.
//!   - https://github.com/HansKristian-Work/vkd3d-proton/releases/download/v<V>/vkd3d-proton-<V>.tar.zst → {x64,x86}
//!
//! Ortak: "Failed to create Vulkan instance" → Vulkan hiç yok (sürücü), sürüm değiştirmek çözmez.
//!
//! Başlatıcılar (Proton, Lutris, Bottles, umu) bu DLL'leri her açılışta prefix'e kendileri kopyalar ve override'ı
//! ortamdan verir; orada seçilen sürüm exe'nin yanına konur (Wine önce uygulama dizinine bakar). Düz wine'da
//! prefix'e (system32/syswow64 + override) kurulur.

use crate::prefix::{Prefix, find_case_insensitive, override_prefers_native, version_cmp};
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

/// "Sürüm" yerine bu verilirse katman kapatılır, Wine'ın kendi gerçeklemesi kullanılır.
pub const WINE_OWN: &str = "wine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Dxvk,
    Vkd3d,
}

impl Layer {
    pub const ALL: [Layer; 2] = [Layer::Dxvk, Layer::Vkd3d];

    /// Bileşen kimliği (rules.rs) ve CLI adı
    pub fn id(self) -> &'static str {
        match self {
            Layer::Dxvk => "dxvk",
            Layer::Vkd3d => "vkd3d-proton",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Layer::Dxvk => "DXVK",
            Layer::Vkd3d => "vkd3d-proton",
        }
    }

    /// Hangi Direct3D'yi çevirdiği
    pub fn api(self) -> &'static str {
        match self {
            Layer::Dxvk => "Direct3D 8–11",
            Layer::Vkd3d => "Direct3D 12",
        }
    }

    /// Kapatılınca devreye giren Wine gerçeklemesinin adı
    pub fn wine_own_name(self) -> &'static str {
        match self {
            Layer::Dxvk => "WineD3D (Wine's own Direct3D, OpenGL)",
            Layer::Vkd3d => "Wine's own vkd3d",
        }
    }

    pub fn from_id(id: &str) -> Option<Layer> {
        Layer::ALL.into_iter().find(|l| l.id() == id)
    }

    /// Katmanın yerine geçtiği DLL'ler (sürüme göre bazıları pakette yok: DXVK d3d8 ≥ 2.4, d3d10/d3d10_1 ≤ 1.x)
    pub fn dlls(self) -> &'static [&'static str] {
        match self {
            Layer::Dxvk => &["d3d8", "d3d9", "d3d10", "d3d10_1", "d3d10core", "d3d11", "dxgi"],
            Layer::Vkd3d => &["d3d12", "d3d12core"],
        }
    }

    /// Katmanın var olup olmadığına bakılan DLL'ler (öncelik sırasıyla)
    fn probe_dlls(self) -> &'static [&'static str] {
        match self {
            Layer::Dxvk => &["dxgi.dll", "d3d11.dll", "d3d9.dll"],
            Layer::Vkd3d => &["d3d12.dll", "d3d12core.dll"],
        }
    }

    /// Bilinen sürümler (eskiden yeniye). Elle başka sürüm de verilebilir; öneri bu listeden seçilir.
    pub fn known_versions(self) -> &'static [&'static str] {
        match self {
            Layer::Dxvk => &[
                "1.10.3", "2.0", "2.1", "2.2", "2.3", "2.3.1", "2.4", "2.4.1", "2.5", "2.5.1", "2.5.2", "2.5.3", "2.6",
                "2.6.1", "2.6.2", "2.7", "2.7.1", "3.0", "3.0.1", "3.0.2", "3.1", "3.1.1", "3.2", "3.2.1",
            ],
            Layer::Vkd3d => &[
                "2.8", "2.9", "2.10", "2.11", "2.11.1", "2.12", "2.13", "2.14", "2.14.1", "3.0", "3.0.1", "3.1", "3.2",
            ],
        }
    }

    /// Vulkan 1.3'ü olmayan kartlar için son sürüm
    pub fn legacy_version(self) -> &'static str {
        match self {
            Layer::Dxvk => "1.10.3",
            Layer::Vkd3d => "2.8",
        }
    }

    /// DLL içinde katmanı tanıtan dize
    fn marker(self) -> &'static [u8] {
        match self {
            Layer::Dxvk => b"DXVK: \0",
            Layer::Vkd3d => b"vkd3d-proton",
        }
    }

    fn archive(self, version: &str) -> (String, String, String) {
        match self {
            Layer::Dxvk => {
                let file = format!("dxvk-{version}.tar.gz");
                (format!("https://github.com/doitsujin/dxvk/releases/download/v{version}/{file}"), file, format!("dxvk-{version}"))
            }
            Layer::Vkd3d => {
                let file = format!("vkd3d-proton-{version}.tar.zst");
                (
                    format!("https://github.com/HansKristian-Work/vkd3d-proton/releases/download/v{version}/{file}"),
                    file,
                    format!("vkd3d-proton-{version}"),
                )
            }
        }
    }

    fn arch_dir(self, is_64: bool) -> &'static str {
        match (self, is_64) {
            (_, true) => "x64",
            (Layer::Dxvk, false) => "x32",
            (Layer::Vkd3d, false) => "x86",
        }
    }
}

/// Programın tablo ve önerilerde gösterilecek sürüm adı
pub fn version_label(layer: Layer, v: &str) -> String {
    if v == WINE_OWN { layer.wine_own_name().to_string() } else { format!("{} {v}", layer.name()) }
}

static RE_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"v(\d+\.\d+(?:\.\d+)?)").unwrap());

/// Bu dosya bu katman mı (wine'ın kendi DLL'i değil), sürümü ne? Some(None): katman ama sürüm okunamadı.
pub fn dll_version(layer: Layer, path: &Path) -> Option<Option<String>> {
    let data = fs::read(path).ok()?;
    let marker = layer.marker();
    let pos = data.windows(marker.len()).position(|w| w == marker)?;
    let recorded = || recorded_version(path);
    if layer == Layer::Vkd3d {
        return Some(recorded());
    }
    // Resmi DXVK: işaretten sonraki ilk NUL-olmayan dize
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
            .find(|v| v.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| (1..10).contains(&m)))
            .or_else(recorded),
    )
}

/// DRIP'in kurduğu dosyaların kaydı: `$XDG_STATE_HOME/depfinder/gfx-installed`, satır "yol\tboyut\tsürüm".
fn record_path() -> Option<PathBuf> {
    crate::runner::state_dir().map(|d| d.join("gfx-installed"))
}

fn recorded_version(path: &Path) -> Option<String> {
    let size = fs::metadata(path).ok()?.len().to_string();
    let p = path.display().to_string();
    fs::read_to_string(record_path()?).ok()?.lines().rev().find_map(|l| {
        let mut it = l.split('\t');
        (it.next()? == p && it.next()? == size).then(|| it.next().map(str::to_string))?
    })
}

fn record_installed(paths: &[PathBuf], version: &str) {
    let Some(rec) = record_path() else { return };
    let new: Vec<String> = paths
        .iter()
        .filter_map(|p| Some(format!("{}\t{}\t{version}", p.display(), fs::metadata(p).ok()?.len())))
        .collect();
    let keep: Vec<String> = fs::read_to_string(&rec)
        .unwrap_or_default()
        .lines()
        .filter(|l| !paths.iter().any(|p| l.split('\t').next() == Some(&p.display().to_string())))
        .map(str::to_string)
        .collect();
    let all: Vec<String> = keep.into_iter().chain(new).collect();
    let start = all.len().saturating_sub(2000);
    if let Some(d) = rec.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = fs::write(&rec, all[start..].join("\n") + "\n");
}

/// Bir dizindeki katman: (sürüm, bakılan DLL yolu)
pub fn layer_in_dir(layer: Layer, dir: &Path) -> Option<(Option<String>, PathBuf)> {
    layer.probe_dlls().iter().find_map(|n| {
        let p = find_case_insensitive(dir, n)?;
        dll_version(layer, &p).map(|v| (v, p))
    })
}

/// Kimin yönettiği / nereye kurulacağı
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// Düz wine: prefix'in system32/syswow64'ü + DllOverrides
    Prefix,
    /// Başlatıcı prefix'i her açılışta yeniler: exe'nin yanına
    GameDir(PathBuf),
}

/// Prefix'i bir başlatıcı mı yönetiyor (DLL'leri her açılışta yeniden kopyalar, override'ı ortamdan verir)?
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

/// Programın gerçekte kullanacağı katman: önce exe'nin yanındaki, sonra prefix'teki.
/// Düz wine prefix'inde dosya dursa bile override native değilse Wine kendi gerçeklemesini kullanır → None.
pub fn effective(layer: Layer, prefix: &Prefix, exe: &Path, is_64: bool) -> Option<(Option<String>, PathBuf)> {
    if let Some(found) = exe.parent().and_then(|d| layer_in_dir(layer, d)) {
        return Some(found);
    }
    let found = layer_in_dir(layer, &prefix.system_dir(is_64))?;
    if launcher_managed(&prefix.root) {
        return Some(found);
    }
    let main = layer.probe_dlls()[0].trim_end_matches(".dll");
    prefix.dll_overrides().get(main).is_some_and(|v| override_prefers_native(v)).then_some(found)
}

// ---------------------------------------------------------------- log teşhisi

#[derive(Debug, Default, Clone)]
pub struct LayerLog {
    pub version: Option<String>,
    /// "Device does not support …" gerekçeleri (bir kartın atlanması tek başına sorun değildir: llvmpipe hep atlanır)
    pub skipped: Vec<String>,
    pub no_adapters: bool,
    pub device_failed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Ekran kartı/sürücü bu sürümün istediğini karşılamıyor
    Incompatible { reason: String, needs_vulkan_13: bool },
}

impl LayerLog {
    pub fn problem(&self, layer: Layer) -> Option<Problem> {
        let needs_13 = self.skipped.iter().any(|s| s.contains("Vulkan 1.3") || s.contains("Vulkan version"));
        if self.no_adapters {
            let reason = if self.skipped.is_empty() {
                format!("{} found no usable graphics card", layer.name())
            } else {
                format!("{} skipped the graphics card: {}", layer.name(), self.skipped.join("; "))
            };
            return Some(Problem::Incompatible { reason, needs_vulkan_13: needs_13 });
        }
        self.device_failed.as_ref().map(|d| Problem::Incompatible {
            reason: format!("{} could not create the device: {d}", layer.name()),
            needs_vulkan_13: needs_13,
        })
    }
}

/// DXVK/vkd3d-proton satırlarının birikimi (log dosyası, `drip run` çıktısı).
#[derive(Debug, Default, Clone)]
pub struct GfxLog {
    pub dxvk: LayerLog,
    pub vkd3d: LayerLog,
    /// Vulkan hiç başlamadı (sürücü / 32-bit sürücü eksik)
    pub no_vulkan: Option<String>,
    /// Kartın yapamadığı Direct3D özellik seviyesi (D3D_FEATURE_LEVEL_11_1 …)
    pub feature_level: Option<String>,
    /// DXVK'nin seçtiği kart
    pub device: Option<String>,
}

static RE_LOG_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"DXVK: v(\d+\.\d+(?:\.\d+)?)").unwrap());
static RE_FEATURE_LEVEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Minimum required feature level (D3D_FEATURE_LEVEL_\w+) not supported").unwrap());
static RE_DEVICE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Device name:\s*:\s*(.+?)\s*$").unwrap());

fn after_level(l: &str) -> String {
    // "info:    Skipping: …", "0024:err:fonk: …" → mesajın kendisi
    l.rsplit_once(": ").map(|(_, m)| m).unwrap_or(l).trim().to_string()
}

impl GfxLog {
    /// Bir satırı işle; teşhis için anlamlı bir belirtiyse true.
    pub fn feed(&mut self, line: &str) -> bool {
        let l = line.trim_end();
        if let Some(c) = RE_LOG_VERSION.captures(l) {
            self.dxvk.version.get_or_insert_with(|| c[1].to_string());
            return false;
        }
        if let Some(c) = RE_DEVICE_NAME.captures(l) {
            self.device.get_or_insert_with(|| c[1].to_string());
            return false;
        }
        if let Some(c) = RE_FEATURE_LEVEL.captures(l) {
            self.feature_level.get_or_insert_with(|| c[1].to_string());
            return true;
        }
        let push = |v: &mut Vec<String>, s: String| {
            if !v.contains(&s) {
                v.push(s);
            }
        };
        if let Some(i) = l.find("Skipping: Device does not support") {
            push(&mut self.dxvk.skipped, l[i + "Skipping: ".len()..].to_string());
        } else if l.contains("DXVK: No adapters found") {
            self.dxvk.no_adapters = true;
        } else if l.contains("Failed to create Vulkan instance") || l.contains("Failed to load vulkan-1") || l.contains("not supported by loader") {
            self.no_vulkan.get_or_insert_with(|| after_level(l));
        } else if l.contains("Failed to create Vulkan device:") || l.contains("Failed to create D3D11 device") {
            self.dxvk.device_failed.get_or_insert_with(|| after_level(l));
        } else if l.contains("does not support required Vulkan version") || l.contains("below our minimum API version") {
            push(&mut self.vkd3d.skipped, "Device does not support Vulkan 1.3".to_string());
        } else if l.contains("No physical device available") {
            self.vkd3d.no_adapters = true;
        } else if (l.contains("Required ") && l.contains("extension") && l.contains("is not supported"))
            || l.contains("This is required for correct operation")
            || l.contains("This is required.")
        {
            self.vkd3d.device_failed.get_or_insert_with(|| after_level(l));
        } else if l.contains("Failed to create Vulkan device, vr") {
            self.vkd3d.device_failed.get_or_insert_with(|| after_level(l));
        } else {
            return false;
        }
        true
    }

    pub fn layer(&self, layer: Layer) -> &LayerLog {
        match layer {
            Layer::Dxvk => &self.dxvk,
            Layer::Vkd3d => &self.vkd3d,
        }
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

pub fn analyze_logs(app_dir: &Path, exe_stem: &str) -> Option<(GfxLog, Vec<PathBuf>)> {
    let files = log_files(app_dir, exe_stem);
    if files.is_empty() {
        return None;
    }
    let mut v = GfxLog::default();
    for f in &files {
        let Ok(text) = fs::read(f) else { continue };
        for line in String::from_utf8_lossy(&text).lines().take(20_000) {
            v.feed(line);
        }
    }
    Some((v, files))
}

// ---------------------------------------------------------------- ekran kartları

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuKind {
    Discrete,
    Integrated,
    Software,
    Other,
}

#[derive(Debug, Clone)]
pub struct Gpu {
    pub name: String,
    /// Vulkan API (major, minor)
    pub api: (u32, u32),
    pub kind: GpuKind,
    /// PCI üretici kimliği: 0x10de NVIDIA, 0x1002 AMD, 0x8086 Intel
    pub vendor_id: u32,
    /// Sürücü: "NVIDIA 580.196.07", "Mesa 25.2.8 …"
    pub driver: String,
}

impl Gpu {
    pub fn software(&self) -> bool {
        self.kind == GpuKind::Software
    }
}

/// `vulkaninfo --summary`'den kartlar (yoksa boş).
pub fn gpus() -> Vec<Gpu> {
    // Bir taramada birkaç kez gerekiyor; kart/sürücü süreç boyunca değişmez.
    static CACHE: std::sync::OnceLock<Vec<Gpu>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let Ok(out) = Command::new("vulkaninfo").arg("--summary").output() else { return Vec::new() };
            parse_vulkaninfo(&String::from_utf8_lossy(&out.stdout))
        })
        .clone()
}

pub fn parse_vulkaninfo(text: &str) -> Vec<Gpu> {
    // "GPU0:" ile başlayan bloklar; alan sırası: apiVersion, driverVersion, vendorID, deviceType, deviceName,
    // driverName, driverInfo (sürücü alanları kart adından SONRA gelir)
    #[derive(Default)]
    struct Block {
        name: Option<String>,
        api: (u32, u32),
        kind: Option<GpuKind>,
        vendor: u32,
        driver_name: String,
        driver_info: String,
    }
    fn finish(b: Block, out: &mut Vec<Gpu>) {
        let Some(name) = b.name else { return };
        let kind = if name.to_ascii_lowercase().contains("llvmpipe") { GpuKind::Software } else { b.kind.unwrap_or(GpuKind::Other) };
        let driver = match (b.driver_name.is_empty(), b.driver_info.is_empty()) {
            (false, false) if b.driver_info.starts_with(&b.driver_name) => b.driver_info,
            (false, false) => format!("{} {}", b.driver_name, b.driver_info),
            (true, false) => b.driver_info,
            _ => b.driver_name,
        };
        out.push(Gpu { name, api: b.api, kind, vendor_id: b.vendor, driver });
    }
    let mut out = Vec::new();
    let mut cur = Block::default();
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("GPU") && t.ends_with(':') && t[3..t.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            finish(std::mem::take(&mut cur), &mut out);
            continue;
        }
        let Some((k, v)) = t.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "apiVersion" => {
                let mut it = v.split('.').map(|x| x.trim().parse::<u32>().unwrap_or(0));
                cur.api = (it.next().unwrap_or(0), it.next().unwrap_or(0));
            }
            "vendorID" => cur.vendor = u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0),
            "deviceType" => {
                cur.kind = Some(if v.contains("CPU") {
                    GpuKind::Software
                } else if v.contains("DISCRETE") {
                    GpuKind::Discrete
                } else if v.contains("INTEGRATED") {
                    GpuKind::Integrated
                } else {
                    GpuKind::Other
                })
            }
            "deviceName" => cur.name = Some(v.to_string()),
            "driverName" => cur.driver_name = v.to_string(),
            "driverInfo" => cur.driver_info = v.to_string(),
            _ => {}
        }
    }
    finish(cur, &mut out);
    out
}

/// Asıl kartlar (yazılım sürücüleri hariç)
pub fn hardware_gpus() -> Vec<Gpu> {
    gpus().into_iter().filter(|g| !g.software()).collect()
}

fn major_minor(v: &str) -> (u64, u64) {
    let mut it = v.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Önerilecek sürüm. Vulkan 1.1 bile yoksa Wine'ın kendi gerçeklemesi; 1.3 yoksa legacy sürüm (zaten
/// oradaysa Wine'ın kendisi); değilse kurulu sürümden bir küçük seri gerisindeki son sürüm.
pub fn recommend(layer: Layer, current: Option<&str>, needs_vulkan_13: bool) -> String {
    let hw = hardware_gpus();
    if !hw.is_empty() && hw.iter().all(|g| g.api < (1, 1)) {
        return WINE_OWN.into();
    }
    let legacy = layer.legacy_version();
    let at_or_below_legacy = current.is_some_and(|c| major_minor(c) <= major_minor(legacy));
    let no_13 = needs_vulkan_13 || (!hw.is_empty() && hw.iter().all(|g| g.api < (1, 3)));
    if no_13 || current.is_none() {
        return if at_or_below_legacy { WINE_OWN.into() } else { legacy.into() };
    }
    let cur_mm = major_minor(current.unwrap_or_default());
    layer
        .known_versions()
        .iter()
        .rev()
        .find(|v| major_minor(v) < cur_mm)
        .map(|v| v.to_string())
        .unwrap_or_else(|| WINE_OWN.into())
}

/// Statik kontrol (oyun çalıştırılmadan): kurulu sürüm Vulkan 1.3 istiyor ama hiçbir kartta yok.
pub fn static_incompatibility(layer: Layer, version: Option<&str>) -> Option<String> {
    let needs_13_from = match layer {
        Layer::Dxvk => (2, 0),
        Layer::Vkd3d => (2, 9),
    };
    if version.is_some_and(|v| major_minor(v) < needs_13_from) {
        return None;
    }
    // vkd3d-proton'un sürümü çoğu zaman bilinmez; güncel olanların hepsi 1.3 ister
    if version.is_none() && layer == Layer::Dxvk {
        return None;
    }
    let g = hardware_gpus();
    if g.is_empty() || g.iter().any(|g| g.api >= (1, 3)) {
        return None;
    }
    let names: Vec<String> = g.iter().map(|g| format!("{} (Vulkan {}.{})", g.name, g.api.0, g.api.1)).collect();
    let what = version.map(|v| format!("{} {v}", layer.name())).unwrap_or_else(|| format!("current {}", layer.name()));
    Some(format!("{what} needs Vulkan 1.3; {} does not have it", names.join(", ")))
}

/// Bir program için katman değerlendirmesi (tarama ve kurulum planı ortak kullanır).
#[derive(Debug, Clone)]
pub enum Assessment {
    /// Bu kartla çalışmıyor; `suggest` önerilir (WINE_OWN olabilir). `from_log`: oyunun kendi logundan (kesin).
    Incompatible { current: Option<String>, reason: String, suggest: String, from_log: bool },
    /// Vulkan hiç başlamadı: sürücü sorunu, sürüm değiştirmek çözmez
    NoVulkan { reason: String },
}

/// Kurulu katman, oyunun DXVK logları ve kartın Vulkan sürümü birlikte. `run_log`: `drip run` çıktısından birikim.
pub fn assess(layer: Layer, prefix: &Prefix, exe: &Path, is_64: bool, run_log: Option<&GfxLog>) -> Option<Assessment> {
    let installed = effective(layer, prefix, exe, is_64);
    let current = installed.as_ref().and_then(|(v, _)| v.clone());
    let app_dir = exe.parent()?;
    let stem = exe.file_stem()?.to_string_lossy().to_string();
    let file_log = analyze_logs(app_dir, &stem).filter(|(_, files)| {
        // Log, şu an kurulu DLL'den eskiyse (sürüm değiştirildikten sonra oyun açılmadıysa) bayattır.
        let log_time = files.iter().filter_map(|f| fs::metadata(f).and_then(|m| m.modified()).ok()).max();
        let dll_time = installed.as_ref().and_then(|(_, p)| fs::metadata(p).and_then(|m| m.modified()).ok());
        !matches!((log_time, dll_time), (Some(l), Some(d)) if l < d)
    });
    let logs: Vec<(&GfxLog, String)> = file_log
        .as_ref()
        .map(|(v, files)| (v, files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
        .into_iter()
        .chain(run_log.map(|r| (r, "the last run".to_string())))
        .collect();
    for (log, src) in logs {
        if let Some(reason) = &log.no_vulkan {
            return Some(Assessment::NoVulkan { reason: reason.clone() });
        }
        if let Some(Problem::Incompatible { reason, needs_vulkan_13 }) = log.layer(layer).problem(layer) {
            let cur = log.layer(layer).version.clone().or(current);
            let suggest = recommend(layer, cur.as_deref(), needs_vulkan_13);
            return Some(Assessment::Incompatible { reason: format!("{reason} (from {src})"), current: cur, suggest, from_log: true });
        }
    }
    installed.as_ref()?;
    let reason = static_incompatibility(layer, current.as_deref())?;
    Some(Assessment::Incompatible { suggest: recommend(layer, current.as_deref(), true), current, reason, from_log: false })
}

/// Kartın kendisinden kaynaklanan, sürüm değiştirerek çözülmeyen sorunlar (DXVK loglarından).
pub fn hardware_issues(exe: &Path, is_64: bool) -> Vec<String> {
    let mut out = Vec::new();
    let (Some(dir), Some(stem)) = (exe.parent(), exe.file_stem()) else { return out };
    let Some((log, _)) = analyze_logs(dir, &stem.to_string_lossy()) else { return out };
    if let Some(fl) = &log.feature_level {
        let pretty = fl.trim_start_matches("D3D_FEATURE_LEVEL_").replace('_', ".");
        out.push(format!(
            "the game needs Direct3D feature level {pretty}, which this graphics card (or its driver) cannot provide"
        ));
    }
    // 32-bit oyun yazılım sürücüsüne düştüyse güçlü kart 32-bit programa hiç görünmüyor: 32-bit sürücü eksik
    if let Some((used, wanted)) = wrong_gpu(exe)
        && used.software()
        && !is_64
    {
        out.push(format!(
            "this 32-bit game ran on {} (software rendering) because {} has no 32-bit Vulkan driver: {}",
            used.name,
            wanted.name,
            crate::host::install_hint(crate::host::Need::Vulkan32)
        ));
    }
    out
}

/// DXVK logundaki kart dahili/yazılım ama sistemde ayrık kart var → (kullanılan, olması gereken)
pub fn wrong_gpu(exe: &Path) -> Option<(Gpu, Gpu)> {
    let (dir, stem) = (exe.parent()?, exe.file_stem()?);
    let (log, _) = analyze_logs(dir, &stem.to_string_lossy())?;
    let dev = log.device?;
    let all = gpus();
    let used = all.iter().find(|g| g.name == dev)?.clone();
    let discrete = all.iter().find(|g| g.kind == GpuKind::Discrete && g.name != dev)?.clone();
    matches!(used.kind, GpuKind::Integrated | GpuKind::Software).then_some((used, discrete))
}

/// dxvk.conf'un hangi sürümden beri `dxvk.deviceFilter`'ı tanıdığı (gerçek DLL'lerde: 2.3'te yok, 2.4'te var)
pub const DEVICE_FILTER_SINCE: &str = "2.4";

/// dxvk.conf onarımı: (yazılacak ayarlar, açıklama) ya da neden yapılamadığı.
/// Yanlış kart → `dxvk.deviceFilter`; değilse (program "ekran kartı desteklenmiyor" dedi) → üretici kimliğini değiştir.
pub fn conf_fix(prefix: &Prefix, exe: &Path, is_64: bool) -> std::result::Result<(Vec<(String, String)>, String), String> {
    let Some((version, _)) = effective(Layer::Dxvk, prefix, exe, is_64) else {
        return Err("DXVK is not in use for this program, so dxvk.conf has no effect".into());
    };
    if let Some((used, wanted)) = wrong_gpu(exe) {
        if used.software() && !is_64 {
            return Err(format!("{} has no 32-bit Vulkan driver; install it instead", wanted.name));
        }
        let new_enough = version.as_deref().is_some_and(|v| version_cmp(v, DEVICE_FILTER_SINCE).is_ge());
        if !new_enough {
            return Err(format!(
                "DXVK {} cannot pick the card from dxvk.conf (needs {DEVICE_FILTER_SINCE}+); start the game with \
                 DXVK_FILTER_DEVICE_NAME=\"{}\" or switch DXVK to a newer version",
                version.as_deref().unwrap_or("(unknown version)"),
                wanted.name
            ));
        }
        return Ok((
            vec![("dxvk.deviceFilter".into(), format!("\"{}\"", wanted.name))],
            format!("make DXVK use {} instead of {}", wanted.name, used.name),
        ));
    }
    // Üretici kimliği: NVIDIA kartı AMD, diğerlerini NVIDIA gibi göster (oyunların en sık kabul ettiği iki üretici)
    let main = hardware_gpus().into_iter().find(|g| g.kind == GpuKind::Discrete).or_else(|| hardware_gpus().into_iter().next());
    let (spoof, label) = if main.as_ref().is_some_and(|g| g.vendor_id == 0x10de) { ("1002", "AMD") } else { ("10de", "NVIDIA") };
    Ok((
        vec![("dxgi.customVendorId".into(), spoof.into()), ("d3d9.customVendorId".into(), spoof.into())],
        format!("report the graphics card to the game as {label} (it refused this card)"),
    ))
}

/// dxvk.conf'a ayarları yazar: aynı anahtar varsa değiştirir, yoksa ekler; diğer satırlara dokunmaz.
pub fn write_conf(path: &Path, settings: &[(String, String)]) -> Result<()> {
    let old = fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
    for (k, v) in settings {
        let line = format!("{k} = {v}");
        match lines.iter_mut().find(|l| l.split('=').next().is_some_and(|x| x.trim() == k)) {
            Some(l) => *l = line,
            None => lines.push(line),
        }
    }
    let tmp = path.with_file_name(".dxvk.conf.drip-tmp");
    fs::write(&tmp, lines.join("\n") + "\n")?;
    fs::rename(&tmp, path).with_context(|| format!("could not write {}", path.display()))?;
    Ok(())
}

pub fn conf_has(path: &Path, settings: &[(String, String)]) -> bool {
    let text = fs::read_to_string(path).unwrap_or_default();
    settings.iter().all(|(k, v)| {
        text.lines().any(|l| l.split_once('=').is_some_and(|(a, b)| a.trim() == k && b.trim() == v))
    })
}

// ---------------------------------------------------------------- kurulum

/// Sürüm paketini indirir ve açar (önbellekte varsa tekrar indirmez). Dönen: paket dizini.
pub fn fetch(layer: Layer, version: &str) -> Result<PathBuf> {
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        bail!("not a {} version: {version}", layer.name());
    }
    let cache = crate::install::cache_dir().context("could not determine the cache directory")?.join(layer.id());
    let (url, file, dirname) = layer.archive(version);
    let dir = cache.join(&dirname);
    if dir.join("x64").is_dir() {
        return Ok(dir);
    }
    fs::create_dir_all(&cache)?;
    let archive = crate::install::download(&url, &file, None)?;
    let mut tar = Command::new("tar");
    if file.ends_with(".zst") {
        tar.arg("--zstd");
    }
    let st = tar.arg("-xf").arg(&archive).arg("-C").arg(&cache).status().context("could not run tar")?;
    if !st.success() || !dir.join("x64").is_dir() {
        bail!("{file} did not unpack into {dirname}/x64 (for .tar.zst, zstd must be installed)");
    }
    Ok(dir)
}

/// Bir sürüm paketinin bir mimari için DLL'leri: (ad, kaynak yol)
pub fn package_dlls(layer: Layer, pkg: &Path, is_64: bool) -> Vec<(String, PathBuf)> {
    let sub = pkg.join(layer.arch_dir(is_64));
    layer
        .dlls()
        .iter()
        .map(|d| (format!("{d}.dll"), sub.join(format!("{d}.dll"))))
        .filter(|(_, p)| p.is_file())
        .collect()
}

fn system_dirs(prefix: &Prefix) -> Vec<(PathBuf, bool)> {
    if prefix.is_64bit() {
        vec![(prefix.windows().join("system32"), true), (prefix.windows().join("syswow64"), false)]
    } else {
        vec![(prefix.windows().join("system32"), false)]
    }
}

/// Kurulumun değiştirebileceği dosyalar (yedek için).
pub fn targets(layer: Layer, prefix: &Prefix, placement: &Placement) -> Vec<PathBuf> {
    let names: Vec<String> = layer.dlls().iter().map(|d| format!("{d}.dll")).collect();
    let dirs: Vec<PathBuf> = match placement {
        Placement::GameDir(dir) => vec![dir.clone()],
        Placement::Prefix => system_dirs(prefix).into_iter().map(|(d, _)| d).collect(),
    };
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| find_case_insensitive(d, n).unwrap_or_else(|| d.join(n))))
        .collect()
}

/// DLL'leri yerine koyar, eski sürümün bu pakette olmayan DLL'lerini (oyun klasöründe) kaldırır.
/// Dönen: kurulan DLL adları. Override'ları (Prefix yerleşiminde) çağıran yazar.
pub fn install_files(layer: Layer, pkg: &Path, prefix: &Prefix, placement: &Placement, exe_is_64: bool, version: &str) -> Result<Vec<String>> {
    let mut written = Vec::new();
    let mut copy = |src: &Path, dir: &Path, name: &str| -> Result<()> {
        let dst = find_case_insensitive(dir, name).unwrap_or_else(|| dir.join(name));
        // Proton prefix'lerinde bu DLL'ler sembolik bağ olabilir: bağı kaldır, dosya yaz.
        if dst.is_symlink() {
            fs::remove_file(&dst)?;
        }
        let tmp = dir.join(format!(".{name}.drip-tmp"));
        fs::copy(src, &tmp).with_context(|| format!("could not write {}", tmp.display()))?;
        fs::rename(&tmp, &dst).with_context(|| format!("could not replace {}", dst.display()))?;
        written.push(dst);
        Ok(())
    };
    let mut names: Vec<String> = Vec::new();
    match placement {
        Placement::GameDir(dir) => {
            for (n, src) in package_dlls(layer, pkg, exe_is_64) {
                copy(&src, dir, &n)?;
                names.push(n);
            }
            for d in layer.dlls() {
                let n = format!("{d}.dll");
                if !names.contains(&n)
                    && let Some(p) = find_case_insensitive(dir, &n)
                    && dll_version(layer, &p).is_some()
                {
                    fs::remove_file(&p).with_context(|| format!("could not remove the old {}", p.display()))?;
                }
            }
        }
        Placement::Prefix => {
            for (dir, b64) in system_dirs(prefix) {
                for (n, src) in package_dlls(layer, pkg, b64) {
                    copy(&src, &dir, &n)?;
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
        }
    }
    if names.is_empty() {
        bail!("the {} package has no DLLs", layer.name());
    }
    record_installed(&written, version);
    Ok(names)
}

/// Kurulumdan sonra: hedefte istenen durum mu?
pub fn verify(layer: Layer, prefix: &Prefix, placement: &Placement, exe_is_64: bool, version: &str) -> bool {
    if version == WINE_OWN {
        let ov = prefix.dll_overrides();
        return layer.dlls().iter().all(|d| !ov.get(*d).is_some_and(|v| override_prefers_native(v)));
    }
    let dir = match placement {
        Placement::GameDir(d) => d.clone(),
        Placement::Prefix => prefix.system_dir(exe_is_64),
    };
    matches!(layer_in_dir(layer, &dir), Some((Some(v), _)) if version_cmp(&v, version).is_eq())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxvk_log_verdicts() {
        // Gerçek, sorunsuz bir oyunun dxgi logundan: uyumsuzluk YOK, sürüm ve kart okunur
        let mut ok = GfxLog::default();
        for l in [
            "info:  Game: game.exe",
            "info:  DXVK: v2.1-5-g08118131",
            "err:   DXGI: Failed to parse display metadata + colorimetry info, using blank.",
            "info:    Skipping: Software driver",
            "info:    Device name:     : NVIDIA GeForce GTX 970",
        ] {
            ok.feed(l);
        }
        assert_eq!(ok.dxvk.version.as_deref(), Some("2.1"));
        assert_eq!(ok.device.as_deref(), Some("NVIDIA GeForce GTX 970"));
        assert!(ok.dxvk.problem(Layer::Dxvk).is_none() && ok.no_vulkan.is_none() && ok.feature_level.is_none());

        // Kart Vulkan 1.3 desteklemiyor (mesajlar DXVK kaynağından)
        let mut bad = GfxLog::default();
        for l in [
            "info:  DXVK: v2.3",
            "info:    Skipping: Device does not support Vulkan 1.3",
            "warn:  DXVK: No adapters found. Please check your device filter settings",
            "err:   D3D11InternalCreateDevice: Minimum required feature level D3D_FEATURE_LEVEL_11_1 not supported",
        ] {
            bad.feed(l);
        }
        match bad.dxvk.problem(Layer::Dxvk) {
            Some(Problem::Incompatible { needs_vulkan_13: true, reason }) => assert!(reason.contains("Vulkan 1.3"), "{reason}"),
            p => panic!("{p:?}"),
        }
        assert_eq!(bad.feature_level.as_deref(), Some("D3D_FEATURE_LEVEL_11_1"));

        let mut nv = GfxLog::default();
        nv.feed("err:   DxvkInstance::createInstance: Failed to create Vulkan instance");
        assert!(nv.no_vulkan.is_some());
    }

    #[test]
    fn vkd3d_log_verdicts() {
        // vkd3d-proton kaynağındaki mesajlar, "%04x:seviye:fonksiyon: " biçiminde
        let mut v = GfxLog::default();
        v.feed("0124:warn:vkd3d_select_physical_device: Physical device 0 does not support required Vulkan version, ignoring.");
        v.feed("0124:err:vkd3d_select_physical_device: No physical device available.");
        assert!(matches!(v.vkd3d.problem(Layer::Vkd3d), Some(Problem::Incompatible { needs_vulkan_13: true, .. })));
        assert!(v.dxvk.problem(Layer::Dxvk).is_none());

        let mut f = GfxLog::default();
        f.feed("0124:err:vkd3d_init_device_caps: Robustness2 features not supported. This is required.");
        assert!(matches!(f.vkd3d.problem(Layer::Vkd3d), Some(Problem::Incompatible { needs_vulkan_13: false, .. })));
    }

    #[test]
    fn recommendation_ladder() {
        // kart bilgisine bağlı olmayan kısımlar
        let back = |l: Layer, cur: &str| l.known_versions().iter().rev().find(|v| major_minor(v) < major_minor(cur)).copied();
        assert_eq!(back(Layer::Dxvk, "3.2.1"), Some("3.1.1"));
        assert_eq!(back(Layer::Dxvk, "2.0"), Some("1.10.3"));
        assert_eq!(back(Layer::Vkd3d, "2.9"), Some("2.8"));
        // Vulkan 1.3 yok + zaten legacy sürümde → Wine'ın kendisi
        assert_eq!(recommend(Layer::Dxvk, Some("1.10.3"), true), WINE_OWN);
        assert_eq!(recommend(Layer::Vkd3d, Some("2.14.1"), true), "2.8");
    }

    #[test]
    fn conf_merge() {
        let d = std::env::temp_dir().join(format!("drip-conf-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("dxvk.conf");
        fs::write(&p, "# kullanıcının ayarı\ndxgi.maxFrameRate = 60\ndxvk.deviceFilter = \"Intel\"\n").unwrap();
        let set = vec![("dxvk.deviceFilter".to_string(), "\"NVIDIA GeForce GTX 970\"".to_string())];
        write_conf(&p, &set).unwrap();
        let t = fs::read_to_string(&p).unwrap();
        assert_eq!(t, "# kullanıcının ayarı\ndxgi.maxFrameRate = 60\ndxvk.deviceFilter = \"NVIDIA GeForce GTX 970\"\n");
        assert!(conf_has(&p, &set));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn vulkaninfo_summary() {
        // gerçek `vulkaninfo --summary` alan sırası (sürücü alanları kart adından sonra)
        let text = "Devices:\n========\nGPU0:\n\tapiVersion         = 1.4.312\n\tdriverVersion      = 580.196.7.0\n\tvendorID           = 0x10de\n\tdeviceType         = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU\n\tdeviceName         = NVIDIA GeForce GTX 970\n\tdriverName         = NVIDIA\n\tdriverInfo         = 580.196.07\nGPU1:\n\tapiVersion         = 1.3.2\n\tvendorID           = 0x8086\n\tdeviceType         = PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU\n\tdeviceName         = Intel(R) UHD Graphics\nGPU2:\n\tapiVersion         = 1.2.318\n\tdeviceType         = PHYSICAL_DEVICE_TYPE_CPU\n\tdeviceName         = llvmpipe (LLVM 20.1.2, 256 bits)\n\tdriverName         = llvmpipe\n\tdriverInfo         = Mesa 25.2.8 (LLVM 20.1.2)\n";
        let g = parse_vulkaninfo(text);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].api, (1, 4));
        assert_eq!((g[0].vendor_id, g[0].driver.as_str()), (0x10de, "NVIDIA 580.196.07"));
        assert_eq!(g[2].driver, "llvmpipe Mesa 25.2.8 (LLVM 20.1.2)");
        assert_eq!((g[0].kind, g[1].kind, g[2].kind), (GpuKind::Discrete, GpuKind::Integrated, GpuKind::Software));
    }

    #[test]
    fn versions_from_cached_packages() {
        // Önbellekte gerçek paketler varsa: DXVK sürümü DLL'den okunur; vkd3d-proton tanınır (sürüm kayıttan)
        let Some(cache) = crate::install::default_cache_dir() else { return };
        for v in ["2.3", "1.10.3"] {
            let p = cache.join(format!("dxvk/dxvk-{v}/x64/dxgi.dll"));
            if p.is_file() {
                assert_eq!(dll_version(Layer::Dxvk, &p), Some(Some(v.to_string())));
                assert!(dll_version(Layer::Vkd3d, &p).is_none());
            }
        }
        let p = cache.join("vkd3d-proton/vkd3d-proton-2.8/x64/d3d12.dll");
        if p.is_file() {
            assert!(dll_version(Layer::Vkd3d, &p).is_some());
            assert!(dll_version(Layer::Dxvk, &p).is_none());
        }
    }
}
