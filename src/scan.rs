//! Statik analiz: programı çalıştırmadan, exe + oyun klasörü + prefix üzerinden
//! eksik runtime'ları bulur.
//!
//! Kontroller:
//!  1. Import çözümleme — exe ve klasördeki tüm DLL'lerin istediği her DLL:
//!     oyun klasöründe mi → prefix'te gerçek (native) mi → wine'ın kendi (builtin)
//!     kopyası mı → hiç yok mu. Builtin ise istenen fonksiyonlar export'larda var mı.
//!  2. .NET Framework (CLR başlığı) — gerçek .NET / Wine Mono
//!  3. .NET Core/5+ (<exe>.runtimeconfig.json) — prefix'teki dotnet/shared
//!  4. WebView2 — WebView2Loader.dll / Microsoft.Web.WebView2.* izleri
//!  5. XNA — derlemede Microsoft.Xna.Framework referansı
//!  6. Oyunla gelen kurucular (_CommonRedist, vcredist, DirectX, oalinst ...)

use crate::pe::{self, PeInfo};
use crate::prefix::{DllState, Prefix, WebView2State, find_case_insensitive, normalize_override_name, override_prefers_native};
use crate::rules::{self, Component};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Certainty {
    /// Program bu haliyle büyük ihtimalle açılmaz / çöker
    Certain,
    /// Gerekebilir (gecikmeli yükleme, wine'ın kendi sürümü yetmeyebilir, oyunun kurucusu var)
    Likely,
}

#[derive(Debug, Clone)]
pub struct Finding {
    /// None: tabloda karşılığı olmayan eksik (örn. oyunun kendi DLL'i kayıp)
    pub component: Option<&'static Component>,
    pub certainty: Certainty,
    pub reason: String,
    /// Teşhis: DRIP'in kuramayacağı bir sorun (component None ile birlikte; eksik dosyadan ayrı gösterilir)
    pub problem: bool,
}

#[derive(Debug)]
pub struct ScanReport {
    pub exe: PathBuf,
    pub is_64: bool,
    pub prefix: PathBuf,
    pub files_scanned: usize,
    pub findings: Vec<Finding>,
    /// Wine'ın kendi sürümüyle karşılanan, tabloda bileşeni olan DLL'ler (bilgi)
    pub builtin_used: BTreeMap<&'static str, BTreeSet<String>>,
    /// "dll-overrides" onarımı: DLL adı → yeni değer (None: override'ı sil)
    pub override_fixes: BTreeMap<String, Option<String>>,
    /// Program Direct3D 8–11 kullanıyor (DXVK'nin alanı) / Direct3D 12 kullanıyor (vkd3d-proton'un alanı)
    pub uses_d3d: bool,
    pub uses_d3d12: bool,
    /// Bulgu sayılmayan bilgi (ör. 32-bit bellek sınırı)
    pub notes: Vec<String>,
}

impl ScanReport {
    fn push(&mut self, component: Option<&'static Component>, certainty: Certainty, reason: String) {
        if !self.findings.iter().any(|f| f.reason == reason) {
            self.findings.push(Finding { component, certainty, reason, problem: false });
        }
    }

    fn push_problem(&mut self, certainty: Certainty, reason: String) {
        if !self.findings.iter().any(|f| f.reason == reason) {
            self.findings.push(Finding { component: None, certainty, reason, problem: true });
        }
    }

    /// Bileşen başına en güçlü kesinlik; kesinler önce.
    pub fn components(&self) -> Vec<(&'static Component, Certainty)> {
        let mut m: Vec<(&'static Component, Certainty)> = Vec::new();
        for f in &self.findings {
            let Some(c) = f.component else { continue };
            match m.iter_mut().find(|(x, _)| x.id == c.id) {
                Some(e) => e.1 = e.1.min(f.certainty),
                None => m.push((c, f.certainty)),
            }
        }
        m.sort_by_key(|(_, c)| *c);
        m
    }
}

/// Windows'un kendi API set'leri; wine bunları sanal olarak çözer.
fn is_api_set(dll: &str) -> bool {
    dll.starts_with("api-ms-win-") || dll.starts_with("ext-ms-")
}

/// Exe'nin ait olduğu prefix'i bulur: exe prefix içindeyse oradan, Steam
/// kütüphanesindeyse appmanifest → compatdata/<appid>/pfx üzerinden.
/// Sonra program daha önce çalışırken görüldüyse o prefix (başlatıcıdan bağımsız, `seen`), en son
/// başlatıcı kayıtları (Lutris). Dönen metin: prefix'in nereden bulunduğu.
pub fn guess_prefix(exe: &Path) -> Option<(PathBuf, String)> {
    if let Some(p) = crate::prefix::enclosing_prefix(exe) {
        return Some((p, "the exe is inside the prefix".into()));
    }
    steam_prefix_for(exe)
        .map(|p| (p, "Steam library (appmanifest)".into()))
        .or_else(|| crate::seen::lookup(exe).map(|s| (s.prefix, "seen running in this prefix".into())))
        .or_else(|| crate::launchers::prefix_for_exe(exe))
}

fn steam_prefix_for(exe: &Path) -> Option<PathBuf> {
    // .../steamapps/common/<installdir>/...
    let mut it = exe.ancestors();
    let (installdir, steamapps) = loop {
        let a = it.next()?;
        let parent = a.parent()?;
        if parent.file_name()? == "common" && parent.parent()?.file_name()? == "steamapps" {
            break (a.file_name()?.to_string_lossy().to_string(), parent.parent()?.to_path_buf());
        }
    };
    for e in fs::read_dir(&steamapps).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
            continue;
        }
        let Ok(text) = fs::read_to_string(e.path()) else { continue };
        if acf_value(&text, "installdir").as_deref() == Some(installdir.as_str()) {
            let appid = acf_value(&text, "appid")?;
            let pfx = steamapps.join("compatdata").join(appid).join("pfx");
            return Prefix::looks_valid(&pfx).then_some(pfx);
        }
    }
    None
}

fn acf_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut parts = l.split('"').filter(|s| !s.trim().is_empty());
        (parts.next()? .eq_ignore_ascii_case(key)).then(|| parts.next().map(str::to_string))?
    })
}

/// Override'ı kapalı olsa da onarılmayan DLL'ler: kullanıcılar bunları Mono/Gecko kurulum penceresini
/// susturmak için bilerek kapatır.
const KEEP_DISABLED: &[&str] = &["mscoree", "mshtml"];

fn is_dxvk_dll(dll: &str) -> bool {
    use crate::gfx::Layer;
    Layer::ALL.iter().flat_map(|l| l.dlls()).any(|d| dll.eq_ignore_ascii_case(&format!("{d}.dll")))
}

/// Wine'ın Windows sürümü adı → (major, minor)
fn winver_tuple(v: &str) -> Option<(u16, u16)> {
    Some(match v {
        "win11" | "win10" => (10, 0),
        "win81" => (6, 3),
        "win8" | "win2012" => (6, 2),
        "win7" | "win2008r2" => (6, 1),
        "vista" | "win2008" => (6, 0),
        "win2003" | "winxp64" => (5, 2),
        "winxp" => (5, 1),
        "win2k" => (5, 0),
        "nt40" | "nt351" | "winme" | "win98" | "win95" | "win31" | "win30" | "win20" => (4, 0),
        _ => return None,
    })
}

fn windows_name(v: (u16, u16)) -> &'static str {
    match v {
        (10, _) => "Windows 10",
        (6, 3) => "Windows 8.1",
        (6, 2) => "Windows 8",
        (6, 1) => "Windows 7",
        (6, 0) => "Windows Vista",
        (5, 2) => "Windows Server 2003 / XP x64",
        (5, 1) => "Windows XP",
        (5, 0) => "Windows 2000",
        _ => "an older Windows",
    }
}

pub fn scan(exe: &Path, prefix: &Prefix) -> Result<ScanReport> {
    scan_with(exe, prefix, None)
}

/// `wine`: programı çalıştıran wine (biliniyorsa; builtin DLL listesi ve gecko dizinleri için).
pub fn scan_with(exe: &Path, prefix: &Prefix, wine: Option<&Path>) -> Result<ScanReport> {
    let exe_info = pe::read(exe).with_context(|| format!("could not read {}", exe.display()))?;
    if exe_info.is_dll {
        bail!("{} is a DLL; give the program's exe", exe.display());
    }
    let app_dir = exe.parent().context("the exe has no parent directory")?.to_path_buf();
    let is_64 = exe_info.is_64;

    let mut rep = ScanReport {
        exe: exe.to_path_buf(),
        is_64,
        prefix: prefix.root.clone(),
        files_scanned: 0,
        findings: Vec::new(),
        builtin_used: BTreeMap::new(),
        override_fixes: BTreeMap::new(),
        uses_d3d: false,
        uses_d3d12: false,
        notes: Vec::new(),
    };
    if is_64 && !prefix.is_64bit() {
        rep.push_problem(
            Certainty::Certain,
            "this is a 64-bit program and the prefix is 32-bit (WINEARCH=win32), so it cannot run here. \
             Create a 64-bit prefix and install the program there."
                .into(),
        );
        return Ok(rep);
    }
    let wine = crate::wineinst::WineInstall::for_prefix(&prefix.root, wine);
    let overrides = prefix.dll_overrides();
    // Steam/Proton, Lutris, Bottles, Heroic override'ları başlatırken ortamdan (WINEDLLOVERRIDES) verir;
    // registry'de görünmemeleri sorun değildir (iki Proton oyununda yanlış alarm verdi).
    let env_overrides = crate::gfx::launcher_managed(&prefix.root);

    // Oyun klasöründeki dosyalar (küçük harf ad → yol)
    let mut app_files: HashMap<String, PathBuf> = HashMap::new();
    if let Ok(rd) = fs::read_dir(&app_dir) {
        for e in rd.flatten() {
            if e.path().is_file() {
                app_files.insert(e.file_name().to_string_lossy().to_ascii_lowercase(), e.path());
            }
        }
    }

    // 1. Import çözümleme: exe + klasördeki aynı bitlikteki DLL'ler
    //    + Unity eklentileri (<Oyun>_Data/Plugins/…; LoadLibrary ile yüklenir, import'tan görünmez)
    let mut candidates: Vec<(String, PathBuf)> =
        app_files.iter().filter(|(n, _)| n.ends_with(".dll")).map(|(n, p)| (n.clone(), p.clone())).collect();
    // (eski Unity'de UnityPlayer.dll yok, motor exe'nin içinde; *_Data/Plugins yeterli işaret)
    {
        for dir in unity_plugin_dirs(&app_dir, is_64) {
            if let Ok(rd) = fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                    if n.ends_with(".dll") && e.path().is_file() && !app_files.contains_key(&n) {
                        app_files.insert(n.clone(), e.path());
                        candidates.push((n, e.path()));
                    }
                }
            }
        }
    }
    // Çok kalabalık dizin (system32, toplu araç klasörü): yalnızca exe'nin import
    // zinciriyle ulaşılan DLL'ler; yüzlerce ilgisiz PE'yi okumaya gerek yok.
    let in_windows_dir = app_dir.starts_with(prefix.root.join("drive_c/windows"));
    if in_windows_dir || candidates.len() > MAX_SIBLING_DLLS {
        let by_name: HashMap<String, PathBuf> = candidates.into_iter().collect();
        let mut keep = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = exe_info.imports.iter().map(|i| i.dll.clone()).collect();
        while let Some(n) = stack.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            if let Some(path) = by_name.get(&n) {
                if let Ok(info) = pe::read(path) {
                    stack.extend(info.imports.iter().map(|i| i.dll.clone()));
                }
                keep.push((n, path.clone()));
            }
        }
        candidates = keep;
    }
    let mut modules: Vec<(String, PeInfo)> = vec![(file_name(exe), exe_info.clone())];
    for (_, path) in &candidates {
        if let Ok(info) = pe::read(path)
            && info.is_64 == is_64 && info.clr_version.is_none() && info.is_dll {
                modules.push((file_name(path), info));
            }
    }
    rep.files_scanned = modules.len();
    // exe'den import zinciriyle ulaşılan modüller; diğerleri ancak LoadLibrary ile yüklenir
    let reachable: BTreeSet<String> = {
        let by_name: HashMap<String, &PeInfo> =
            modules.iter().map(|(n, i)| (n.to_ascii_lowercase(), i)).collect();
        let mut seen = BTreeSet::new();
        let mut stack = vec![file_name(exe).to_ascii_lowercase()];
        while let Some(m) = stack.pop() {
            if !seen.insert(m.clone()) {
                continue;
            }
            if let Some(info) = by_name.get(&m) {
                stack.extend(info.imports.iter().filter(|i| !i.delay).map(|i| i.dll.clone()));
            }
        }
        seen
    };
    let root = game_root(&app_dir);
    let mut in_tree_cache: HashMap<String, bool> = HashMap::new();
    let mut export_cache: HashMap<PathBuf, Option<BTreeSet<String>>> = HashMap::new();

    for (module, info) in &modules {
        for imp in &info.imports {
            let dll = &imp.dll;
            if is_api_set(dll) || app_files.contains_key(dll) {
                continue;
            }
            let component = rules::component_for_dll(dll);
            let direct = reachable.contains(&module.to_ascii_lowercase());
            let certainty = if imp.delay || !direct { Certainty::Likely } else { Certainty::Certain };
            let delay_note = match (imp.delay, direct) {
                (true, _) => " (delay-loaded)",
                (false, false) => " (not loaded directly by the exe)",
                _ => "",
            };
            let stem = normalize_override_name(dll);
            let ov = overrides.get(&stem);
            if ov.is_some_and(|v| v.is_empty()) && !KEEP_DISABLED.contains(&stem.as_str()) {
                rep.push(
                    Some(rules::component("dll-overrides")),
                    certainty,
                    format!("{dll} is disabled by a DLL override, so it never loads ← {module}{delay_note}"),
                );
                rep.override_fixes.insert(stem.clone(), None);
                continue;
            }
            if let Some(v) = ov
                && !v.is_empty()
                && v.split(',').all(|p| matches!(p.trim(), "n" | "native"))
                && matches!(prefix.dll_state(dll, is_64), DllState::Builtin(_))
                && !(env_overrides && is_dxvk_dll(dll))
            {
                rep.push(
                    Some(rules::component("dll-overrides")),
                    certainty,
                    format!(
                        "{dll} is set to load only a native copy ('{v}'), but only Wine's own copy is in the prefix, so it \
                         fails to load ← {module}{delay_note}"
                    ),
                );
                rep.override_fixes.insert(stem.clone(), Some("native,builtin".into()));
                continue;
            }
            match prefix.dll_state(dll, is_64) {
                DllState::Absent
                    if imp.delay
                        && *in_tree_cache
                            .entry(dll.clone())
                            .or_insert_with(|| has_file_named(&root, dll, 4)) => {}
                // DLL oyunun başka bir klasöründe: eksik runtime değil, program yanlış dizinden başlatılıyor
                DllState::Absent
                    if !imp.delay
                        && let Some(found) = find_file_named(&root, dll, 4)
                        && pe::read(&found).is_ok_and(|i| i.is_64 == is_64) =>
                {
                    let rel = found.parent().and_then(|d| d.strip_prefix(&root).ok()).map(|d| d.display().to_string()).unwrap_or_default();
                    let folder = if rel.is_empty() { "the game folder".to_string() } else { format!("'{rel}'") };
                    rep.push_problem(
                        certainty,
                        format!(
                            "{dll} is not next to {module} but exists in {folder}: Windows only looks next to the exe, in \
                             the working directory and in system folders. Start the program from that folder (in the \
                             launcher: set the working directory to it) or start the exe the game's launcher normally starts"
                        ),
                    );
                }
                DllState::Absent => rep.push(
                    component,
                    certainty,
                    format!("{dll} is missing from the prefix and the game folder ← {module}{delay_note}"),
                ),
                // Gerçek DLL'de de istenen fonksiyon yoksa wine aynı "unimplemented
                // function" hatasını verir (doğrulandı) → ikisinde de export kontrolü.
                state @ (DllState::Builtin(_) | DllState::Native(_)) => {
                    let (path, builtin) = match state {
                        DllState::Builtin(p) => (p, true),
                        DllState::Native(p) => (p, false),
                        DllState::Absent => unreachable!(),
                    };
                    // system32'deki gerçek DLL'i wine, override yoksa kullanmaz (kendi kopyasını yükler).
                    // winsxs'teki VC++ 2005/2008 kopyaları manifest ile yüklenir, override gerekmez.
                    let in_winsxs = path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("winsxs"));
                    if !builtin
                        && !in_winsxs
                        && !env_overrides
                        && !ov.is_some_and(|v| override_prefers_native(v))
                        && wine.as_ref().is_some_and(|w| w.has_builtin(dll, is_64))
                    {
                        rep.push(
                            Some(rules::component("dll-overrides")),
                            // DXVK DLL'leri çoğu zaman betikten WINEDLLOVERRIDES ile açılır: yalnızca olası
                            if component.is_some() && !is_dxvk_dll(dll) { certainty } else { Certainty::Likely },
                            format!(
                                "the native {dll} is installed but Wine loads its own copy instead (no DLL override) ← {module}{delay_note}"
                            ),
                        );
                        rep.override_fixes.insert(stem.clone(), Some("native,builtin".into()));
                        continue;
                    }
                    let exports = export_cache
                        .entry(path.clone())
                        .or_insert_with(|| fs::read(&path).ok().and_then(|d| pe::export_names(&d).ok()));
                    let missing: Vec<&String> = match exports {
                        Some(ex) => imp.functions.iter().filter(|f| !ex.contains(*f)).collect(),
                        None => Vec::new(),
                    };
                    if !missing.is_empty() {
                        // Wine eksik fonksiyonda yüklemeyi durdurmaz (yalnızca çağrılınca çöker).
                        // Kurulacak bileşeni yoksa (user32, DXVK d3d11 ...) bu bir wine/Proton sürüm
                        // farkıdır; "gerekli" demek yanlış alarm olur.
                        let certainty = if component.is_none() { Certainty::Likely } else { certainty };
                        let shown: Vec<&str> = missing.iter().take(3).map(|s| s.as_str()).collect();
                        let more = if missing.len() > 3 { format!(" +{} more", missing.len() - 3) } else { String::new() };
                        rep.push(
                            component,
                            certainty,
                            format!(
                                "{} lacks {}{more} ← {module}{delay_note}",
                                if builtin {
                                    format!("Wine's {dll}")
                                } else {
                                    format!("the native {dll} in the prefix (maybe a different version)")
                                },
                                shown.join(", ")
                            ),
                        );
                    } else if let (true, Some(c)) = (builtin, component) {
                        rep.builtin_used.entry(c.id).or_default().insert(dll.clone());
                    }
                }
            }
        }
    }

    // 2. .NET Framework
    if let Some(v) = &exe_info.clr_version {
        check_dotnet_framework(&mut rep, prefix, v);
        // Gerçek .NET kurulu ama mscoree override'ı native değil → program Wine Mono ile çalışır
        let native_fw = if v.starts_with("v2") || v.starts_with("v1") { prefix.dotnet2_native() } else { prefix.dotnet4_native() };
        if native_fw && !overrides.get("mscoree").is_some_and(|o| override_prefers_native(o)) {
            rep.push(
                Some(rules::component("dll-overrides")),
                Certainty::Certain,
                "the real .NET Framework is installed but mscoree is not set to native, so the program runs on Wine Mono instead".into(),
            );
            rep.override_fixes.insert("mscoree".into(), Some("native".into()));
        }
    }

    // 3. .NET Core / 5+
    check_runtimeconfig(&mut rep, prefix, exe, is_64);

    // 4. WebView2 & 5. XNA — klasördeki dosyalar ve derleme içeriği
    let uses_webview = modules.iter().any(|(_, i)| i.imports.iter().any(|d| d.dll == "webview2loader.dll"))
        || app_files.contains_key("webview2loader.dll")
        || app_files.keys().any(|n| n.starts_with("microsoft.web.webview2"))
        || find_case_insensitive(&app_dir, "runtimes").is_some_and(|r| has_file_named(&r, "webview2loader.dll", 3))
        // Statik bağlanmış yükleyici (WebView2LoaderStatic): DLL yok, adı exe'nin içinde
        || file_contains(exe, b"EmbeddedBrowserWebView.dll")
        || file_contains(exe, &utf16("EmbeddedBrowserWebView.dll"));
    if uses_webview {
        match prefix.webview2() {
            WebView2State::Installed(v) => {
                if let Some((req, dir)) = prefix.webview2_required_version()
                    && crate::prefix::version_cmp(&v, &req).is_lt() {
                        rep.push(
                            Some(rules::component("webview2")),
                            Certainty::Certain,
                            format!(
                                "WebView2 {v} is installed but the app data was written by {req} ({}); \
                                 an older runtime cannot read it and may wipe it — back that data up first",
                                dir.display()
                            ),
                        );
                    }
            }
            WebView2State::Broken(v) => rep.push(
                Some(rules::component("webview2")),
                Certainty::Certain,
                format!("WebView2 {v} is registered but msedgewebview2.exe is missing (broken install)"),
            ),
            WebView2State::Missing => rep.push(
                Some(rules::component("webview2")),
                Certainty::Certain,
                "the program uses WebView2 and the prefix has no WebView2 Runtime".into(),
            ),
        }
    }
    if exe_info.clr_version.is_some()
        && !app_files.keys().any(|n| n.starts_with("microsoft.xna.framework"))
        && file_contains(exe, b"Microsoft.Xna.Framework")
        && !prefix.xna_installed()
    {
        rep.push(
            Some(rules::component("xna40")),
            Certainty::Certain,
            "the program uses XNA Framework and the prefix does not have it".into(),
        );
    }

    // 6. HTML motoru (Wine Gecko): IE bileşeni, HTML yardım, WinForms WebBrowser
    let uses_html = modules.iter().any(|(_, i)| {
        i.imports.iter().any(|d| matches!(d.dll.as_str(), "mshtml.dll" | "ieframe.dll" | "shdocvw.dll" | "hhctrl.ocx"))
    }) || (exe_info.clr_version.is_some() && file_contains(exe, b"System.Windows.Forms.WebBrowser"));
    if uses_html
        && let Some(missing) = prefix.gecko_missing(&crate::wineinst::shared_gecko_dirs(wine.as_ref()))
        && !missing.is_empty()
    {
        rep.push(
            Some(rules::component("wine-gecko")),
            Certainty::Likely,
            format!("the program shows HTML (Internet Explorer engine) and the prefix lacks Wine Gecko ({})", missing.join(", ")),
        );
    }

    // 7. Windows sürümü: exe'nin alt sistem sürümü wine'ın bu program için bildirdiğinden yeni mi
    let exe_name = file_name(exe);
    if let Some(wv) = prefix.effective_winver(&exe_name)
        && let Some(have) = winver_tuple(&wv)
        && exe_info.subsystem_version > have
        // 5.x farkları gürültü: 64-bit exe'lerin hepsi 5.2 yazar, wine'ın 64-bit "winxp"i zaten XP x64'tür
        && exe_info.subsystem_version.0 >= 6
    {
        rep.push(
            Some(rules::component("winver")),
            Certainty::Likely,
            format!(
                "the exe is built for {} or newer, but Wine reports '{wv}' to this program",
                windows_name(exe_info.subsystem_version)
            ),
        );
    }

    // 8. Grafik katmanları (DXVK, vkd3d-proton) ↔ ekran kartı
    use crate::gfx::{Assessment, Layer};
    let imports_any = |names: &[&str]| modules.iter().any(|(_, i)| i.imports.iter().any(|d| names.contains(&d.dll.as_str())));
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    rep.uses_d3d = imports_any(&["d3d8.dll", "d3d9.dll", "d3d10.dll", "d3d10_1.dll", "d3d10core.dll", "d3d11.dll", "dxgi.dll"])
        || !crate::gfx::log_files(&app_dir, &stem).is_empty();
    rep.uses_d3d12 = imports_any(&["d3d12.dll"]);
    let mut no_vulkan_told = false;
    for layer in Layer::ALL {
        let relevant = match layer {
            Layer::Dxvk => rep.uses_d3d,
            Layer::Vkd3d => rep.uses_d3d12,
        };
        if !relevant {
            continue;
        }
        match crate::gfx::assess(layer, prefix, exe, is_64, None) {
            Some(Assessment::Incompatible { current, reason, suggest, .. }) => rep.push(
                Some(rules::component(layer.id())),
                Certainty::Certain,
                format!(
                    "{} is incompatible with your graphics card: {reason} → {}",
                    current.map(|v| format!("{} {v}", layer.name())).unwrap_or_else(|| layer.name().into()),
                    crate::gfx::version_label(layer, &suggest)
                ),
            ),
            Some(Assessment::NoVulkan { reason }) if !no_vulkan_told => {
                no_vulkan_told = true;
                rep.push_problem(
                    Certainty::Certain,
                    format!(
                        "Vulkan could not start ({reason}). Install the Vulkan driver for your graphics card \
                         (the 32-bit one too for 32-bit games); changing DXVK/vkd3d-proton will not help."
                    ),
                )
            }
            _ => {}
        }
    }
    // Eski oyunların çoğu böyle ve sorunsuz çalışır → bulgu değil, yalnızca not. Proton zaten 4 GB verir.
    if rep.uses_d3d && !is_64 && !exe_info.large_address_aware && !env_overrides {
        rep.notes.push(
            "32-bit program without the Large Address Aware flag: plain Wine gives it 2 GB of memory. If it crashes after \
             a while or with big mods, run it with Proton/GE-Proton (4 GB)"
                .into(),
        );
    }
    if rep.uses_d3d || rep.uses_d3d12 {
        for issue in crate::gfx::hardware_issues(exe, is_64) {
            rep.push_problem(Certainty::Certain, issue);
        }
        if let Some((used, wanted)) = crate::gfx::wrong_gpu(exe)
            && !(used.software() && !is_64)
        {
            rep.push(
                Some(rules::component("dxvk-conf")),
                Certainty::Certain,
                format!(
                    "DXVK ran on {} instead of {}: the game was given the slower card (dxvk.conf can pick the right one)",
                    used.name, wanted.name
                ),
            );
        }
    }

    // 9. Oyunla gelen kurucular
    check_bundled_redists(&mut rep, prefix, &app_dir, is_64);

    // 10. Anti-cheat: hiçbir bileşen çözmez; kullanıcı boşuna kurulum yapmasın
    check_anticheat(&mut rep, &game_root(&app_dir));

    rep.findings.sort_by_key(|f| f.certainty);
    Ok(rep)
}

fn check_dotnet_framework(rep: &mut ScanReport, prefix: &Prefix, version: &str) {
    let mono = prefix.mono_installed();
    let (native, comp_id, label) = if version.starts_with("v2") || version.starts_with("v1") {
        (prefix.dotnet2_native(), "dotnet35", ".NET Framework 2.0/3.5")
    } else {
        (prefix.dotnet4_native(), "dotnet48", ".NET Framework 4.x")
    };
    if native {
        return;
    }
    if mono {
        rep.push(
            Some(rules::component(comp_id)),
            Certainty::Likely,
            format!("{label} program ({version}); may run on Wine Mono, real .NET is needed if it misbehaves"),
        );
    } else {
        rep.push(
            Some(rules::component("wine-mono")),
            Certainty::Certain,
            format!("{label} program ({version}); the prefix has neither Wine Mono nor .NET"),
        );
        rep.push(
            Some(rules::component(comp_id)),
            Certainty::Likely,
            format!("{label} program ({version}); real .NET can be installed instead of Mono"),
        );
    }
}

fn check_runtimeconfig(rep: &mut ScanReport, prefix: &Prefix, exe: &Path, is_64: bool) {
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let Some(cfg) = exe.parent().and_then(|d| find_case_insensitive(d, &format!("{stem}.runtimeconfig.json"))) else {
        return;
    };
    let Ok(json) = fs::read_to_string(&cfg).map(|t| serde_json::from_str::<serde_json::Value>(&t)) else {
        return;
    };
    let Ok(json) = json else { return };
    let opts = &json["runtimeOptions"];
    // Kendi içinde gelen (self-contained) uygulamalar includedFrameworks kullanır → runtime gerekmez
    if opts.get("includedFrameworks").is_some() {
        return;
    }
    let mut fws: Vec<&serde_json::Value> = Vec::new();
    if opts["framework"].is_object() {
        fws.push(&opts["framework"]);
    }
    if let Some(a) = opts["frameworks"].as_array() {
        fws.extend(a.iter());
    }
    let installed = prefix.dotnet_shared(is_64);
    for fw in fws {
        let (Some(name), Some(version)) = (fw["name"].as_str(), fw["version"].as_str()) else { continue };
        let major: u32 = version.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0);
        let ok = installed.get(name).is_some_and(|vs| {
            vs.iter().any(|v| v.split('.').next().and_then(|m| m.parse::<u32>().ok()) == Some(major))
        });
        if ok {
            continue;
        }
        rep.push(
            rules::dotnet_framework_component(name, major),
            Certainty::Certain,
            format!("{} wants {name} {version}, the prefix has no {major}.x", file_name(&cfg)),
        );
    }
}

/// Derleme çıktısı klasörü adları: exe bunların içindeyse oyun kökü bir üsttedir.
/// Bundan fazla DLL'li dizinde yalnızca import zincirindekiler taranır.
const MAX_SIBLING_DLLS: usize = 150;

/// Unity'nin yerel eklenti dizinleri: <Oyun>_Data/Plugins[/x86_64|/x86]
fn unity_plugin_dirs(app_dir: &Path, is_64: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(app_dir) else { return out };
    for e in rd.flatten() {
        if !e.file_name().to_string_lossy().to_ascii_lowercase().ends_with("_data") || !e.path().is_dir() {
            continue;
        }
        if let Some(plugins) = find_case_insensitive(&e.path(), "plugins") {
            let arch = if is_64 { ["x86_64", "x64"] } else { ["x86", "x86"] };
            out.extend(arch.iter().filter_map(|a| find_case_insensitive(&plugins, a)));
            out.push(plugins);
        }
    }
    out.dedup();
    out
}

fn is_binary_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["bin", "bin32", "bin64", "binaries", "win32", "win64", "x86", "x64", "x86_64", "release", "shipping", "retail"]
        .contains(&n.as_str())
}

/// Oyun kökü: exe dizininden yalnızca derleme klasörleri boyunca yukarı çıkılır
/// (Game/Binaries/Win64 → Game; Unreal'da Engine kardeşi varsa bir üstü).
/// Asla birden çok oyunu barındıran bir dizine (steamapps/common, ~/Games/x) çıkılmaz.
pub fn game_root(app_dir: &Path) -> PathBuf {
    let mut root = app_dir.to_path_buf();
    while root.file_name().is_some_and(|n| is_binary_dir(&n.to_string_lossy())) {
        match root.parent() {
            Some(p) => root = p.to_path_buf(),
            None => break,
        }
    }
    if root != app_dir
        && let Some(parent) = root.parent() {
            let parent_is_library = parent.file_name().is_some_and(|n| n == "common");
            if !parent_is_library && parent.join("Engine").is_dir() {
                root = parent.to_path_buf();
            }
        }
    root
}

/// Anti-cheat imzaları: (ad, dizin/dosya adları (küçük harf), Wine'da hiç çalışmayan çekirdek sürücüsü mü)
const ANTICHEAT: &[(&str, &[&str], bool)] = &[
    (
        "EasyAntiCheat",
        &["easyanticheat", "easyanticheat_x64.dll", "easyanticheat_eos_setup.exe", "easyanticheat_setup.exe", "start_protected_game.exe"],
        false,
    ),
    ("BattlEye", &["battleye", "beclient_x64.dll", "beclient.dll", "beservice.exe", "beservice_x64.exe"], false),
    ("nProtect GameGuard", &["gameguard", "gamemon.des", "gamemon64.des"], true),
    ("XIGNCODE3", &["xigncode", "x3.xem", "xxd-0.xem"], true),
    ("Anti-Cheat Expert (ACE)", &["anticheatexpert", "ace-base64.sys"], true),
];

fn check_anticheat(rep: &mut ScanReport, root: &Path) {
    let mut hits: Vec<(&str, bool, PathBuf)> = Vec::new();
    walk_redist(root, 2, &mut |p| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        for (name, sigs, kernel) in ANTICHEAT {
            if sigs.contains(&n.as_str()) && !hits.iter().any(|(h, _, _)| h == name) {
                hits.push((name, *kernel, p.to_path_buf()));
            }
        }
    });
    for (name, kernel, path) in hits {
        if kernel {
            rep.push_problem(
                Certainty::Certain,
                format!(
                    "the game uses {name}, a kernel-level anti-cheat that does not run under Wine or Proton; the game \
                     (or its online part) will not start, and no component can fix that"
                ),
            );
            continue;
        }
        // Linux modülü (.so) oyunla geliyorsa geliştirici Proton desteğini büyük olasılıkla açmıştır
        let dir = if path.is_dir() { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
        let linux_module = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".so"));
        let support = if linux_module {
            "The game ships its Linux module, so the developer has probably enabled Proton support."
        } else {
            "Whether the developer enabled Linux support: see areweanticheatyet.com."
        };
        rep.push_problem(
            Certainty::Likely,
            format!(
                "the game uses {name}. It works only under Proton (Steam, or umu-based launchers with Steam's \
                 \"Proton {name} Runtime\") and only if the developer enabled Linux support; plain Wine cannot start the \
                 protected game. If the game fails on start or kicks you online, this is the likely cause, not a missing \
                 component. {support}"
            ),
        );
    }
}

/// Oyunların yanında getirdiği kurucular → hangi runtime'ı beklediklerinin ipucu.
fn check_bundled_redists(rep: &mut ScanReport, prefix: &Prefix, app_dir: &Path, is_64: bool) {
    let root = game_root(app_dir);
    let roots: Vec<&Path> = if root.as_path() == app_dir { vec![app_dir] } else { vec![app_dir, root.as_path()] };
    let mut seen = BTreeSet::new();
    for root in roots {
        let Ok(rd) = fs::read_dir(root) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if ["_commonredist", "redist", "redistributables", "directx", "vcredist", "dotnetfx", "support", "prereqs", "prerequisites"]
                .contains(&n.as_str())
                && e.path().is_dir()
            {
                walk_redist(&e.path(), 3, &mut |p| {
                    if let Some(id) = redist_component(p) {
                        seen.insert((id, p.strip_prefix(root).unwrap_or(p).display().to_string()));
                    }
                });
            } else if e.path().is_file()
                && let Some(id) = redist_component(&e.path()) {
                    seen.insert((id, n));
                }
        }
    }
    // Unreal: Engine/Extras/Redist/<dil>/UEPrereqSetup_x64.exe (UE4PrereqSetup_x86.exe ...)
    let ue_redist = root.join("Engine/Extras/Redist");
    if ue_redist.is_dir() {
        walk_redist(&ue_redist, 2, &mut |p| {
            if let Some(id) = redist_component(p) {
                seen.insert((id, p.strip_prefix(&root).unwrap_or(p).display().to_string()));
            }
        });
    }
    let mut done = BTreeSet::new();
    for (id, path) in seen {
        if !done.insert(id) || satisfied(prefix, id, is_64) {
            continue;
        }
        rep.push(
            rules::find_component(id),
            Certainty::Likely,
            format!("the game ships this installer: {path}"),
        );
    }
}

fn walk_redist(dir: &Path, depth: u32, f: &mut impl FnMut(&Path)) {
    f(dir);
    if depth == 0 {
        return;
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk_redist(&p, depth - 1, f);
            } else {
                f(&p);
            }
        }
    }
}

/// Kurucu dosya/dizin adından bileşen tahmini.
fn redist_component(p: &Path) -> Option<&'static str> {
    let n = p.file_name()?.to_string_lossy().to_ascii_lowercase();
    let parent = p.parent().and_then(|x| x.file_name()).map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let is_exe = n.ends_with(".exe") || n.ends_with(".msi");
    if is_exe && (n.starts_with("vcredist") || n.starts_with("vc_redist")) {
        // Önce dosyanın kendi sürüm bilgisi ("Microsoft Visual C++ 2012 Redistributable"),
        // yoksa ad/üst dizindeki yıl (_CommonRedist/vcredist/2019/...). İkisi de yoksa tahmin etme.
        let year = vcredist_year_from_file(p).or_else(|| {
            ["2005", "2008", "2010", "2012", "2013", "2015", "2017", "2019", "2022"]
                .into_iter()
                .find(|y| parent.contains(y) || n.contains(y))
                .and_then(|y| y.parse().ok())
        })?;
        return vcrun_for_year(year);
    }
    // Unreal Engine ön gereksinimleri: VC++ 2015-2022 + DirectX June 2010 (wine'ın builtin
    // d3dx'leri çoğunlukla yeter; asıl eksik olan VC++)
    if is_exe && (n.starts_with("ueprereqsetup") || n.starts_with("ue4prereqsetup") || n.starts_with("ue5prereqsetup")) {
        return Some("vcrun2022");
    }
    if is_exe && n == "dxsetup.exe" {
        return Some("d3dx9");
    }
    if is_exe && n.starts_with("oalinst") {
        return Some("openal");
    }
    if is_exe && n.contains("physx") {
        return Some("physx");
    }
    if (is_exe && (n.starts_with("ndp4") || n.starts_with("dotnetfx4") || n.starts_with("ndp48")))
        || (is_exe && n.starts_with("dotnetfx") && parent.starts_with('4'))
    {
        return Some("dotnet48");
    }
    if is_exe && (n.starts_with("dotnetfx35") || n.starts_with("dotnetfx20")) {
        return Some("dotnet35");
    }
    if is_exe && n.starts_with("xnafx40") {
        return Some("xna40");
    }
    if is_exe && n.starts_with("xnafx31") {
        return Some("xna31");
    }
    if is_exe && n.starts_with("microsoftedgewebview2") {
        return Some("webview2");
    }
    None
}

fn vcrun_for_year(year: u32) -> Option<&'static str> {
    Some(match year {
        2005 => "vcrun2005",
        2008 => "vcrun2008",
        2010 => "vcrun2010",
        2012 => "vcrun2012",
        2013 => "vcrun2013",
        2015..=2022 => "vcrun2022",
        _ => return None,
    })
}

/// vcredist kurucusunun UTF-16 sürüm kaynağındaki "Visual C++ 20XX" yılını okur.
fn vcredist_year_from_file(p: &Path) -> Option<u32> {
    if fs::metadata(p).ok()?.len() > 200 * 1024 * 1024 {
        return None;
    }
    let data = fs::read(p).ok()?;
    let needle: Vec<u8> = "Visual C++ 20".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let pos = data.windows(needle.len()).position(|w| w == needle.as_slice())? + needle.len();
    let tail = data.get(pos..pos + 4)?; // iki UTF-16 rakam
    let (a, b) = (tail[0], tail[2]);
    (a.is_ascii_digit() && b.is_ascii_digit() && tail[1] == 0 && tail[3] == 0)
        .then(|| 2000 + ((a - b'0') as u32) * 10 + (b - b'0') as u32)
}

/// Bileşen prefix'te zaten var mı (kurucu ipuçlarını elemek için).
fn satisfied(prefix: &Prefix, id: &str, is_64: bool) -> bool {
    let native = |dll: &str| matches!(prefix.dll_state(dll, is_64), DllState::Native(_));
    match id {
        "vcrun2005" => native("msvcr80.dll"),
        "vcrun2008" => native("msvcr90.dll"),
        "vcrun2010" => native("msvcr100.dll"),
        "vcrun2012" => native("msvcr110.dll"),
        "vcrun2013" => native("msvcr120.dll"),
        "vcrun2022" => native("vcruntime140.dll") && native("msvcp140.dll"),
        "d3dx9" => native("d3dx9_43.dll"),
        "openal" => !matches!(prefix.dll_state("openal32.dll", is_64), DllState::Absent),
        "physx" => !matches!(prefix.dll_state("physxloader.dll", is_64), DllState::Absent),
        "dotnet48" => prefix.dotnet4_native(),
        "dotnet35" => prefix.dotnet2_native(),
        "xna40" | "xna31" => prefix.xna_installed(),
        "webview2" => matches!(prefix.webview2(), WebView2State::Installed(_)),
        _ => false,
    }
}

fn has_file_named(dir: &Path, name: &str, depth: u32) -> bool {
    find_file_named(dir, name, depth).is_some()
}

fn find_file_named(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    let mut found = None;
    walk_redist(dir, depth, &mut |p| {
        if found.is_none() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) {
            found = Some(p.to_path_buf());
        }
    });
    found
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

fn file_contains(path: &Path, needle: &[u8]) -> bool {
    fs::read(path).is_ok_and(|d| d.windows(needle.len()).any(|w| w == needle))
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redist_names() {
        let c = |s: &str| redist_component(Path::new(s));
        assert_eq!(c("/g/_CommonRedist/vcredist/2019/VC_redist.x64.exe"), Some("vcrun2022"));
        assert_eq!(c("/g/redist/vcredist_x86.exe"), None, "yıl bilinmiyorsa tahmin yok");
        assert_eq!(c("/g/_CommonRedist/vcredist/2010/vcredist_x86.exe"), Some("vcrun2010"));
        assert_eq!(c("/g/redist/vcredist_x64_2012.exe"), Some("vcrun2012"));
        assert_eq!(c("/g/_CommonRedist/DirectX/Jun2010/DXSETUP.exe"), Some("d3dx9"));
        assert_eq!(c("/g/_CommonRedist/DotNet/4.8/ndp48-x86-x64-allos-enu.exe"), Some("dotnet48"));
        assert_eq!(c("/g/redist/oalinst.exe"), Some("openal"));
        assert_eq!(c("/g/Engine/Extras/Redist/en-us/UEPrereqSetup_x64.exe"), Some("vcrun2022"));
        assert_eq!(c("/g/Engine/Extras/Redist/en-us/UE4PrereqSetup_x86.exe"), Some("vcrun2022"));
        assert_eq!(c("/g/game.exe"), None);
    }

    #[test]
    fn game_root_climbs_only_binary_dirs() {
        let base = std::env::temp_dir().join(format!("depfinder-root-{}", std::process::id()));
        let exe_dir = base.join("common/MyGame/MyGame/Binaries/Win64");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(base.join("common/MyGame/Engine")).unwrap();
        assert_eq!(game_root(&exe_dir), base.join("common/MyGame"));
        let plain = base.join("common/Other");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(game_root(&plain), plain, "kütüphane dizinine çıkmamalı");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn vcrun_years() {
        assert_eq!(vcrun_for_year(2012), Some("vcrun2012"));
        assert_eq!(vcrun_for_year(2019), Some("vcrun2022"));
        assert_eq!(vcrun_for_year(1999), None);
    }

    #[test]
    fn acf_parsing() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"22380\"\n\t\"installdir\"\t\t\"Fallout New Vegas\"\n}";
        assert_eq!(acf_value(acf, "appid").as_deref(), Some("22380"));
        assert_eq!(acf_value(acf, "installdir").as_deref(), Some("Fallout New Vegas"));
    }
}
