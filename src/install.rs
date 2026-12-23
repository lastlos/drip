//! Kurulum: bileşen listesi → plan → (onaydan sonra) çalıştır → doğrula.
//!
//! Kurulum HER ZAMAN prefix'i kullanan wine ile yapılır:
//!   - Steam prefix'i (…/compatdata/<appid>/pfx) → protontricks (oyunun Proton'u)
//!   - diğerleri → WINEPREFIX + WINE=<wine> ile winetricks / wine
//!
//! Özel tarifler:
//!   - webview2: Bottles'ın tarifi (çevrimdışı güncel kurucu, /silent /install) wine 9.0'da
//!     ÇÖKTÜ (0x80000003, doğrulandı). Çalışan tarif (doğrulandı, kullanıcının ~/.wine'ı
//!     da böyle kurulmuş): prefix geçici olarak win7 → Microsoft'un evergreen bootstrapper'ı
//!     sunucudan win7 için son sürümü (109.0.1518.140) indirir → eski winver geri yüklenir →
//!     AppDefaults\msedgewebview2.exe=win7 kalıcı → EdgeUpdate servisleri kapatılır
//!     (açık kalırsa her wine açılışında başlar, hiç kapanmaz, wineserver -w/winetricks
//!     sonsuza kadar bekler; ayrıca güncelleme 109 üstüne çıkarsa wine'da çalışmaz).
//!   - wine-mono: sürüm prefix'in kendi appwiz.cpl'inden okunur (wine sürümüne bağlıdır),
//!     dl.winehq.org'dan indirilir, `msiexec /i … /qn`.

use crate::prefix::{DllState, Prefix, WebView2State};
use crate::rules::{Component, Installer};
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Microsoft'un resmi Evergreen bootstrapper'ı (küçük; asıl paketi kendisi indirir)
const WEBVIEW2_BOOTSTRAP_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const WEBVIEW2_BOOTSTRAP_FILE: &str = "MicrosoftEdgeWebview2Setup.exe";
/// Bootstrapper + indirme + kurulum için üst sınır
const WEBVIEW2_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Bir kurulum adımından sonra prefix'in sakinleşmesini bekleme sınırı
const SETTLE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone)]
pub enum Runner {
    /// Düz wine: bu wine ikilisiyle (`source`: neden bu wine seçildi)
    Wine { wine: PathBuf, source: String },
    /// Steam/Proton: protontricks <appid>
    Proton { appid: String },
}

impl Runner {
    pub fn describe(&self) -> String {
        match self {
            Runner::Wine { wine, source } => format!("wine ({}) — {source}", wine.display()),
            Runner::Proton { appid } => format!("Proton — protontricks, AppID {appid}"),
        }
    }
}

/// Prefix yolundan Steam AppID'sini çıkarır: …/compatdata/<appid>/pfx
pub fn steam_appid_of(prefix: &Path) -> Option<String> {
    let p = if prefix.file_name()? == "pfx" { prefix.parent()? } else { prefix };
    let id = p.file_name()?.to_string_lossy().to_string();
    (p.parent()?.file_name()? == "compatdata" && id.chars().all(|c| c.is_ascii_digit()))
        .then_some(id)
}

/// `wine`: --wine ya da çalışan sürecin wine'ı (açıkça verilmiş sayılır).
pub fn choose_runner(prefix: &Path, wine: Option<PathBuf>, wine_source: &str) -> Result<Runner> {
    if let Some(wine) = wine {
        return Ok(Runner::Wine { wine, source: wine_source.to_string() });
    }
    if let Some(appid) = steam_appid_of(prefix) {
        if which("protontricks").is_none() {
            bail!("this is a Steam/Proton prefix (AppID {appid}) but protontricks is not installed");
        }
        return Ok(Runner::Proton { appid });
    }
    // Prefix'i oluşturan wine (Proton config_info, Bottles, Heroic, Lutris)
    if let Some(d) = crate::launchers::wine_for_prefix(prefix) {
        return Ok(Runner::Wine { wine: d.wine, source: d.source });
    }
    let wine = which("wine").context("wine not found; pass the wine binary with --wine")?;
    Ok(Runner::Wine { wine, source: "wine from PATH (could not tell which Wine created this prefix)".into() })
}

/// WebView2 kurulum yolu
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebView2Channel {
    /// Eski wine (< 10): geçici win7 → sunucu 109.0.1518.140 verir (wine 9.0'da güncel sürüm çöker)
    Legacy109,
    /// Yeni wine/Proton (>= 10): güncel sürüm (GE-Proton11'de 158 doğrulandı)
    Latest,
}

/// Wine 9.0'da win7 hilesiyle gelen sürüm
pub const WEBVIEW2_LEGACY_VERSION: &str = "109.0.1518.140";
/// Güncel tarif bu wine ana sürümünden itibaren kullanılır (11'de doğrulandı, 10 denenmedi)
const WEBVIEW2_LATEST_MIN_WINE: u32 = 10;

#[derive(Debug, Clone)]
pub enum Action {
    Winetricks(&'static str),
    WebView2 { channel: WebView2Channel, wine_version: Option<String>, required: Option<String> },
    WineMono { file: String },
    /// Wine Gecko kurucuları (mimari başına bir msi)
    WineGecko { files: Vec<String> },
    /// HKCU\Software\Wine\DllOverrides onarımı: DLL → yeni değer (None: sil)
    DllOverrides(Vec<(String, Option<String>)>),
    /// HKCU\Software\Wine\AppDefaults\<exe> Version (yalnızca bu program)
    AppWinver { exe_name: String, from: Option<String>, to: String },
    /// Grafik katmanının (DXVK / vkd3d-proton) sürümünü değiştir; `version` gfx::WINE_OWN ise katmanı kapat
    Gfx { layer: crate::gfx::Layer, version: String, current: Option<String>, placement: crate::gfx::Placement, exe_is_64: bool },
    /// Oyunun yanındaki dxvk.conf'a ayar yaz (DXVK onu programın çalışma dizininden okur)
    DxvkConf { path: PathBuf, settings: Vec<(String, String)>, why: String },
    /// EdgeUpdate servislerini devre dışı bırak (winetricks takılmasın diye)
    DisableEdgeUpdate,
    /// Kurulamıyor; nedeni
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct Step {
    pub component: &'static Component,
    pub action: Action,
}

impl Step {
    pub fn describe(&self) -> String {
        match &self.action {
            Action::Winetricks(v) => format!("winetricks {v}"),
            Action::WebView2 { channel, wine_version, required } => {
                let wine = wine_version.as_deref().unwrap_or("unknown wine version");
                let req = required.as_ref().map(|r| format!("; app data in the prefix needs at least {r}")).unwrap_or_default();
                match channel {
                    WebView2Channel::Latest => format!(
                        "latest WebView2 (Microsoft bootstrapper, {wine}){req}; then msedgewebview2.exe=win7"
                    ),
                    WebView2Channel::Legacy109 => format!(
                        "WebView2 {WEBVIEW2_LEGACY_VERSION} (bootstrapper in temporary win7 mode; {wine} cannot run the latest){req}; \
                         then winver restored, msedgewebview2.exe=win7, EdgeUpdate off"
                    ),
                }
            }
            Action::DisableEdgeUpdate => "Disable the EdgeUpdate services (winetricks waits forever while they run)".into(),
            Action::WineMono { file } => format!("{file} (dl.winehq.org), msiexec /qn"),
            Action::WineGecko { files } => format!("{} (dl.winehq.org), msiexec /qn", files.join(" + ")),
            Action::DllOverrides(fixes) => {
                let parts: Vec<String> = fixes
                    .iter()
                    .map(|(d, v)| match v {
                        Some(v) => format!("{d}={v}"),
                        None => format!("remove the '{d}' override"),
                    })
                    .collect();
                format!("set DLL overrides: {}", parts.join(", "))
            }
            Action::AppWinver { exe_name, from, to } => format!(
                "Windows version for {exe_name} only: {} → {to} (other programs in the prefix are not affected)",
                from.as_deref().unwrap_or("default")
            ),
            Action::Gfx { layer, version, current, placement, .. } => {
                let from = current.as_deref().map(|c| format!("{c} → ")).unwrap_or_default();
                let name = layer.name();
                if version == crate::gfx::WINE_OWN {
                    return format!(
                        "turn {name} off ({from}{}): remove its DLL overrides so Wine uses its own Direct3D \
                         (slower, but needs no Vulkan 1.3); the {name} files stay and are backed up",
                        layer.wine_own_name()
                    );
                }
                match placement {
                    crate::gfx::Placement::Prefix => {
                        format!("{name} {from}{version} into the prefix (system32/syswow64 + DLL overrides); old DLLs are backed up")
                    }
                    crate::gfx::Placement::GameDir(d) => format!(
                        "{name} {from}{version} next to the program ({}); the launcher replaces the prefix's copy on every start. \
                         Old DLLs are backed up. {name} must be enabled in the launcher.",
                        d.display()
                    ),
                }
            }
            Action::DxvkConf { path, settings, why } => {
                let kv: Vec<String> = settings.iter().map(|(k, v)| format!("{k} = {v}")).collect();
                format!("{why}: write {} to {} (DXVK reads it from the game's working directory)", kv.join(", "), path.display())
            }
            Action::Unavailable(why) => format!("CANNOT INSTALL: {why}"),
        }
    }
}

/// `winetricks list-all` → mevcut verb'ler
pub fn winetricks_verbs() -> Result<BTreeSet<String>> {
    let out = Command::new("winetricks")
        .arg("list-all")
        .output()
        .context("could not run winetricks (is it installed?)")?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with("==="))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect())
}

/// Prefix'in wine'ının beklediği wine-mono kurucusunun adı (appwiz.cpl'den).
pub fn expected_mono_file(prefix: &Prefix) -> Option<String> {
    ["syswow64", "system32"]
        .iter()
        .find_map(|d| crate::prefix::utf16_msi_name(&prefix.windows().join(d).join("appwiz.cpl"), "wine-mono-"))
}

/// Runner'ın kullanacağı wine'ın sürümü ("wine-11.0 (Staging)") ve ana numarası.
pub fn runner_wine_version(runner: &Runner, prefix: &Prefix) -> Option<(String, u32)> {
    let wine = match runner {
        Runner::Wine { wine, .. } => wine.clone(),
        // protontricks prefix'i oluşturan Proton'u kullanır
        Runner::Proton { .. } => crate::launchers::wine_for_prefix(&prefix.root)?.wine,
    };
    let out = Command::new(&wine).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let major = text.strip_prefix("wine-")?.split(['.', ' ', '-']).next()?.parse().ok()?;
    Some((text, major))
}

/// WebView2 için tarif seçimi. Kural: prefix'teki uygulama verisini yazan sürümden ESKİSİ asla
/// kurulmaz (eski Chromium yeni profili okuyamaz, siler → oyun kayıtları gider; bir kez yaşandı).
pub fn webview2_action(runner: &Runner, prefix: &Prefix) -> Action {
    let wine = runner_wine_version(runner, prefix);
    let required = prefix.webview2_required_version();
    let channel = match &wine {
        Some((_, major)) if *major >= WEBVIEW2_LATEST_MIN_WINE => WebView2Channel::Latest,
        _ => WebView2Channel::Legacy109,
    };
    if channel == WebView2Channel::Legacy109
        && let Some((req, dir)) = &required
            && crate::prefix::version_cmp(req, WEBVIEW2_LEGACY_VERSION).is_gt() {
                return Action::Unavailable(format!(
                    "the prefix has app data written by WebView2 {req} ({}). This wine ({}) can only install \
                     {WEBVIEW2_LEGACY_VERSION}; an older runtime WIPES that data (game saves included). \
                     Pass the newer Wine/Proton that created the prefix with --wine.",
                    dir.display(),
                    wine.as_ref().map(|w| w.0.as_str()).unwrap_or("version unreadable")
                ));
            }
    Action::WebView2 { channel, wine_version: wine.map(|w| w.0), required: required.map(|r| r.0) }
}

/// Kurulumu yapacak wine, prefix'i en son güncelleyen wine'a göre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WineAge {
    Same,
    /// Daha yeni: ilk çalıştırmada prefix'in Wine dosyalarını günceller (wineboot -u)
    Newer,
    /// Daha eski: prefix'in Wine dosyalarını eski sürümle değiştirir
    Older,
}

/// Wine bir prefix'i güncellediğinde kendi `share/wine/wine.inf` dosyasının değiştirilme zamanını
/// prefix'teki `.update-timestamp`'e yazar; farklıysa bir sonraki açılışta prefix'i yeniden günceller.
/// Bu, hangi wine'ın prefix'e "sahip" olduğunu sürüm numarası okumadan, her kurulum için (dağıtım
/// wine'ı, Proton, GE, Lutris/Bottles runner'ları) aynı şekilde gösterir.
/// None: karşılaştırılamıyor (protontricks prefix'in kendi Proton'unu kullanır, dosya yok, "disable").
pub fn wine_age(runner: &Runner, prefix: &Prefix) -> Option<WineAge> {
    let Runner::Wine { wine, .. } = runner else { return None };
    let stamp: u64 = fs::read_to_string(prefix.root.join(".update-timestamp")).ok()?.trim().parse().ok()?;
    let wine = fs::canonicalize(wine).unwrap_or_else(|_| wine.clone());
    let root = wine.parent()?.parent()?;
    let inf = [root.join("share/wine/wine.inf"), root.join("share/wine/wine/wine.inf")].into_iter().find(|p| p.is_file())?;
    let mtime = fs::metadata(&inf).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(match mtime.cmp(&stamp) {
        std::cmp::Ordering::Equal => WineAge::Same,
        std::cmp::Ordering::Greater => WineAge::Newer,
        std::cmp::Ordering::Less => WineAge::Older,
    })
}

/// Plan için kullanıcıya gösterilecek uyarı (kurulumu engellemeyen durumlar).
pub fn plan_warning(runner: &Runner, prefix: &Prefix) -> Option<String> {
    (wine_age(runner, prefix)? == WineAge::Newer).then(|| {
        "This Wine is newer than the one that last updated the prefix. It will update the prefix's Wine files \
         first; the registry backup cannot undo that, and the older Wine/Proton may misbehave in this prefix \
         afterwards. If the program runs with another Wine/Proton, install with that one instead (drip fix --wine <its wine>)."
            .to_string()
    })
}

/// Override onarımları. Program biliniyorsa onun taramasından (kapalı DLL'ler dahil, tam liste);
/// bilinmiyorsa prefix genelinde yalnızca güvenli olan: tablodaki runtime'ların system32'deki gerçek
/// kopyası override olmadığı için kullanılmıyorsa native,builtin (kapalı override'lara dokunulmaz:
/// winemenubuilder, nvapi gibileri bilerek kapatılır).
pub fn override_fixes(prefix: &Prefix, runner: &Runner, exe: Option<&Path>) -> Vec<(String, Option<String>)> {
    let wine_bin = match runner {
        Runner::Wine { wine, .. } => Some(wine.clone()),
        Runner::Proton { .. } => crate::launchers::wine_for_prefix(&prefix.root).map(|d| d.wine),
    };
    if let Some(exe) = exe
        && let Ok(rep) = crate::scan::scan_with(exe, prefix, wine_bin.as_deref())
    {
        return rep.override_fixes.into_iter().collect();
    }
    let Some(wine) = crate::wineinst::WineInstall::for_prefix(&prefix.root, wine_bin.as_deref()) else { return Vec::new() };
    let overrides = prefix.dll_overrides();
    let mut out = BTreeSet::new();
    let dirs: Vec<(PathBuf, bool)> = if prefix.is_64bit() {
        vec![(prefix.windows().join("system32"), true), (prefix.windows().join("syswow64"), false)]
    } else {
        vec![(prefix.windows().join("system32"), false)]
    };
    for (dir, b64) in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.ends_with(".dll") || crate::rules::component_for_dll(&name).is_none() {
                continue;
            }
            let stem = crate::prefix::normalize_override_name(&name);
            if overrides.get(&stem).is_some_and(|v| crate::prefix::override_prefers_native(v) || v.is_empty()) {
                continue;
            }
            if matches!(prefix.dll_state(&name, b64), DllState::Native(p) if p.parent() == Some(dir.as_path()))
                && wine.has_builtin(&name, b64)
            {
                out.insert(stem);
            }
        }
    }
    // Yalnız-native override'ı kalmış ama gerçek DLL'i olmayanlar: Wine yükleyemez → builtin'e de izin ver
    out.extend(prefix.native_only_without_native());
    out.into_iter().map(|d| (d, Some("native,builtin".to_string()))).collect()
}

fn winver_rank(v: &str) -> u32 {
    match v {
        "win11" => 110,
        "win10" => 100,
        "win81" => 63,
        "win8" => 62,
        "win7" | "win2008r2" => 61,
        "vista" | "win2008" => 60,
        "win2003" | "winxp64" => 52,
        "winxp" => 51,
        "win2k" => 50,
        _ => 0,
    }
}

pub fn plan(components: &[&'static Component], prefix: &Prefix, verbs: &BTreeSet<String>, runner: &Runner) -> Vec<Step> {
    plan_for(components, prefix, verbs, runner, None)
}

/// `exe`: onarımın yapıldığı program (Windows sürümü ve DXVK için gerekli).
pub fn plan_for(
    components: &[&'static Component],
    prefix: &Prefix,
    verbs: &BTreeSet<String>,
    runner: &Runner,
    exe: Option<&Path>,
) -> Vec<Step> {
    let need_exe = |what: &str| Action::Unavailable(format!("{what} needs the program: drip fix <program.exe>"));
    let mut steps = components
        .iter()
        .map(|&c| {
            let action = match (c.installer, c.id) {
                (Installer::Winetricks(v), _) if verbs.contains(v) => Action::Winetricks(v),
                (Installer::Winetricks(v), _) => Action::Unavailable(format!(
                    "the installed winetricks has no '{v}' verb — update it (winetricks --self-update)"
                )),
                (Installer::Custom, "webview2") => webview2_action(runner, prefix),
                (Installer::Custom, "wine-mono") => match expected_mono_file(prefix) {
                    Some(file) => Action::WineMono { file },
                    None => Action::Unavailable("could not read the wine-mono version this prefix expects".into()),
                },
                (Installer::Custom, "wine-gecko") => {
                    let wine_bin = match runner {
                        Runner::Wine { wine, .. } => Some(wine.clone()),
                        Runner::Proton { .. } => None,
                    };
                    let wi = crate::wineinst::WineInstall::for_prefix(&prefix.root, wine_bin.as_deref());
                    match prefix.gecko_missing(&crate::wineinst::shared_gecko_dirs(wi.as_ref())) {
                        Some(files) if !files.is_empty() => Action::WineGecko { files },
                        Some(_) => Action::Unavailable("Wine Gecko is already installed for this Wine".into()),
                        None => Action::Unavailable("could not read the wine-gecko version this prefix expects".into()),
                    }
                }
                (Installer::Custom, "dll-overrides") => match override_fixes(prefix, runner, exe) {
                    f if f.is_empty() => Action::Unavailable("no broken DLL override found".into()),
                    f => Action::DllOverrides(f),
                },
                (Installer::Custom, "winver") => match exe.and_then(|e| e.file_name()) {
                    None => need_exe("the Windows version setting"),
                    Some(n) => {
                        let exe_name = n.to_string_lossy().into_owned();
                        let from = prefix.effective_winver(&exe_name);
                        if from.as_deref().is_some_and(|f| winver_rank(f) >= winver_rank("win10")) {
                            Action::Unavailable(format!(
                                "Wine already reports {} to {exe_name}",
                                from.as_deref().unwrap_or("?")
                            ))
                        } else {
                            Action::AppWinver { exe_name, from, to: "win10".into() }
                        }
                    }
                },
                (Installer::Custom, "dxvk-conf") => match exe {
                    None => need_exe("writing dxvk.conf"),
                    Some(exe) => {
                        let is_64 = crate::pe::read(exe).map(|i| i.is_64).unwrap_or(true);
                        match crate::gfx::conf_fix(prefix, exe, is_64) {
                            Ok((settings, why)) => Action::DxvkConf {
                                path: exe.parent().map(|d| d.join("dxvk.conf")).unwrap_or_default(),
                                settings,
                                why,
                            },
                            Err(why) => Action::Unavailable(why),
                        }
                    }
                },
                (Installer::Custom, "edgeupdate-off") => {
                    if prefix.edgeupdate_service_enabled() {
                        Action::DisableEdgeUpdate
                    } else {
                        Action::Unavailable("the EdgeUpdate services are already off".into())
                    }
                }
                (Installer::Custom, id @ ("dxvk" | "vkd3d-proton")) => match exe {
                    None => need_exe("choosing a graphics layer version"),
                    Some(exe) => gfx_action(crate::gfx::Layer::from_id(id).expect("gfx layer"), prefix, exe, None),
                },
                (Installer::Custom, id) => Action::Unavailable(format!("no recipe for '{id}'")),
            };
            Step { component: c, action }
        })
        .collect::<Vec<_>>();
    // Eski bir wine prefix'in Wine dosyalarını eski sürümle değiştirir (registry yedeği bunu geri almaz):
    // WebView2'deki gibi sürüm düşürme → hiçbir adımı çalıştırma.
    if wine_age(runner, prefix) == Some(WineAge::Older) {
        let why = "this Wine is older than the one that last updated the prefix; installing with it would \
                   downgrade the prefix's Wine files. Install with the newer Wine/Proton that runs this program (drip fix --wine <its wine>), or start the program once while DRIP is open so it learns that Wine.";
        for s in &mut steps {
            if !matches!(s.action, Action::Unavailable(_)) {
                s.action = Action::Unavailable(why.into());
            }
        }
    }
    // Prefix'te EdgeUpdate servisi açıksa ve wine/winetricks çalıştıracaksak önce onu kapat.
    let runs_something = steps.iter().any(|s| !matches!(s.action, Action::Unavailable(_)));
    let already = steps.iter().any(|s| matches!(s.action, Action::DisableEdgeUpdate));
    if runs_something && !already && prefix.edgeupdate_service_enabled() {
        steps.insert(
            0,
            Step { component: crate::rules::component("webview2"), action: Action::DisableEdgeUpdate },
        );
    }
    steps
}

/// Grafik katmanı adımı. `version` None: değerlendirmenin önerdiği sürüm; gfx::WINE_OWN: katmanı kapat.
pub fn gfx_action(layer: crate::gfx::Layer, prefix: &Prefix, exe: &Path, version: Option<&str>) -> Action {
    use crate::gfx::{Assessment, Placement, WINE_OWN};
    let is_64 = crate::pe::read(exe).map(|i| i.is_64).unwrap_or(true);
    let current = crate::gfx::effective(layer, prefix, exe, is_64).and_then(|(v, _)| v);
    let version = match version {
        Some(v) => v.to_string(),
        None => match crate::gfx::assess(layer, prefix, exe, is_64, None) {
            Some(Assessment::Incompatible { suggest, .. }) => suggest,
            Some(Assessment::NoVulkan { .. }) => {
                return Action::Unavailable("Vulkan does not start at all; install the graphics driver first".into());
            }
            None => {
                return Action::Unavailable(format!(
                    "no {} problem found; to switch anyway pick a version: drip graphics <exe> --{} <version>",
                    layer.name(),
                    if layer == crate::gfx::Layer::Dxvk { "dxvk" } else { "vkd3d" }
                ));
            }
        },
    };
    let Some(placement) = crate::gfx::placement(&prefix.root, Some(exe)) else {
        return Action::Unavailable(format!("could not tell where to put {}", layer.name()));
    };
    if version == WINE_OWN && placement != Placement::Prefix {
        // Başlatıcı DLL'leri ve override'ı her açılışta kendisi verir; DRIP bunu kapatamaz.
        return Action::Unavailable(format!(
            "the launcher sets up {} on every start; turn it off there instead: Steam/Proton launch options \
             PROTON_USE_WINED3D=1 %command% (turns off DXVK and vkd3d-proton), Lutris/Bottles/Heroic: the DXVK/VKD3D switch",
            layer.name()
        ));
    }
    Action::Gfx { layer, version, current, placement, exe_is_64: is_64 }
}

/// Adımın değiştireceği (prefix registry'si dışındaki) dosyalar: kurulumdan önce yedeklenir.
pub fn files_touched(step: &Step, prefix: &Prefix) -> Vec<PathBuf> {
    match &step.action {
        Action::Gfx { layer, placement, .. } => crate::gfx::targets(*layer, prefix, placement),
        // winetricks bileşenin DLL'lerini system32/syswow64'e yazar: mevcut gerçek (Wine'ın olmayan) kopyalar yedeklenir
        Action::Winetricks(_) => native_copies(step.component, prefix).into_iter().map(|(p, _)| p).collect(),
        Action::DxvkConf { path, .. } => vec![path.clone()],
        _ => Vec::new(),
    }
}

/// Bileşenin DLL'lerinin prefix'teki gerçek (Wine builtin olmayan) kopyaları ve sürümleri.
fn native_copies(component: &Component, prefix: &Prefix) -> Vec<(PathBuf, [u16; 4])> {
    let names = crate::rules::dlls_of(component.id);
    let mut dirs = vec![prefix.windows().join("system32")];
    if prefix.is_64bit() {
        dirs.push(prefix.windows().join("syswow64"));
    }
    let mut out = Vec::new();
    for d in &dirs {
        for n in &names {
            let Some(p) = crate::prefix::find_case_insensitive(d, n) else { continue };
            let Ok(data) = fs::read(&p) else { continue };
            if crate::pe::is_wine_builtin(&data) {
                continue;
            }
            if let Some(v) = crate::pe::file_version(&data) {
                out.push((p, v));
            }
        }
    }
    out
}

/// winetricks kurulumundan sonra: daha eski bir sürümle değiştirilen DLL'leri eski (yeni sürümlü) hâline döndürür.
/// Bu runtime'lar geriye uyumludur; daha yeni olanı tutmak eskisine ihtiyaç duyan programı bozmaz, tersi bozar.
/// Dönen: geri konan dosyalar için açıklamalar.
fn keep_newer(before: Vec<(PathBuf, [u16; 4], Vec<u8>)>) -> Vec<String> {
    let mut notes = Vec::new();
    for (path, old_v, bytes) in before {
        let Some(new_v) = crate::pe::file_version_of(&path) else { continue };
        if new_v >= old_v {
            continue;
        }
        let tmp = path.with_file_name(format!(".{}.drip-tmp", path.file_name().unwrap_or_default().to_string_lossy()));
        let ok = fs::write(&tmp, &bytes).and_then(|_| fs::rename(&tmp, &path)).is_ok();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        notes.push(if ok {
            format!(
                "kept the newer {name} {} (the installer had put the older {} in its place)",
                crate::pe::version_string(old_v),
                crate::pe::version_string(new_v)
            )
        } else {
            format!("{name} was replaced by an OLDER version ({} → {}); could not put the newer one back", crate::pe::version_string(old_v), crate::pe::version_string(new_v))
        });
    }
    notes
}

/// Adım uygulandıktan sonra (taze okunan prefix ile) gerçekten yerinde mi?
pub fn verify_step(step: &Step, prefix: &Prefix) -> Option<bool> {
    match &step.action {
        Action::DisableEdgeUpdate => Some(!prefix.edgeupdate_service_enabled()),
        Action::DllOverrides(fixes) => {
            let now = prefix.dll_overrides();
            Some(fixes.iter().all(|(d, v)| match v {
                None => !now.contains_key(d),
                Some(v) => now.get(d).is_some_and(|x| x == v),
            }))
        }
        Action::AppWinver { exe_name, to, .. } => Some(prefix.app_winver(exe_name).as_deref() == Some(to.as_str())),
        Action::DxvkConf { path, settings, .. } => Some(crate::gfx::conf_has(path, settings)),
        Action::Gfx { layer, version, placement, exe_is_64, .. } => Some(crate::gfx::verify(*layer, prefix, placement, *exe_is_64, version)),
        Action::WineGecko { .. } => {
            let wi = crate::wineinst::WineInstall::for_prefix(&prefix.root, None);
            prefix.gecko_missing(&crate::wineinst::shared_gecko_dirs(wi.as_ref())).map(|m| m.is_empty())
        }
        _ => verify(step.component, prefix),
    }
}

/// Bileşen prefix'te kurulu mu? None: bu bileşen için kontrol yolu yok.
pub fn verify(component: &Component, prefix: &Prefix) -> Option<bool> {
    let any_native = |dll: &str| {
        [true, false].iter().any(|&b64| matches!(prefix.dll_state(dll, b64), DllState::Native(_)))
    };
    let specific = match component.id {
        "vcrun2005" => Some(any_native("msvcr80.dll")),
        "vcrun2008" => Some(any_native("msvcr90.dll")),
        "vcrun2010" => Some(any_native("msvcr100.dll")),
        "vcrun2012" => Some(any_native("msvcr110.dll")),
        "vcrun2013" => Some(any_native("msvcr120.dll")),
        "vcrun2022" => Some(any_native("vcruntime140.dll")),
        "d3dx9" => Some(any_native("d3dx9_43.dll")),
        "dotnet48" => Some(prefix.dotnet4_native()),
        "dotnet35" => Some(prefix.dotnet2_native()),
        "xna40" | "xna31" => Some(prefix.xna_installed()),
        // Kurulu VE prefix'teki uygulama verisinin sürümünden eski değil
        "webview2" => Some(match prefix.webview2() {
            WebView2State::Installed(v) => prefix
                .webview2_required_version()
                .is_none_or(|(req, _)| !crate::prefix::version_cmp(&v, &req).is_lt()),
            _ => false,
        }),
        "wine-mono" => Some(prefix.mono_installed()),
        "corefonts" => Some(crate::fonts::has_arial(&crate::fonts::in_prefix(prefix))),
        "cjkfonts" => Some(crate::fonts::has_cjk(&crate::fonts::in_prefix(prefix))),
        // Ayar onarımları / DXVK: "kurulu" kavramı yok, adım bazında doğrulanır (verify_step)
        "dll-overrides" | "winver" | "dxvk" | "vkd3d-proton" | "dxvk-conf" => None,
        "edgeupdate-off" => Some(!prefix.edgeupdate_service_enabled()),
        _ => None,
    };
    // Dosyadan kontrol edilebiliyorsa yalnızca ona güven (winetricks "kurdum" deyip
    // dosyayı koyamamış olabilir).
    if specific.is_some() {
        return specific;
    }
    // Değilse: winetricks başarılı kurulumları prefix/winetricks.log'a yazar.
    if let Installer::Winetricks(v) = component.installer {
        let log = fs::read_to_string(prefix.root.join("winetricks.log")).unwrap_or_default();
        return Some(log.lines().any(|l| l.trim() == v));
    }
    None
}

pub fn cache_dir() -> Option<PathBuf> {
    if let Some(d) = crate::config::Config::load().download_dir {
        return Some(d);
    }
    default_cache_dir()
}

pub fn default_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))?;
    Some(base.join("depfinder/downloads"))
}

/// curl ile indirir (önbellekteyse ve özet tutuyorsa tekrar indirmez).
pub fn download(url: &str, file: &str, md5: Option<&str>) -> Result<PathBuf> {
    let dir = cache_dir().context("could not determine the cache directory")?;
    fs::create_dir_all(&dir)?;
    let dest = dir.join(file);
    if dest.is_file() && md5.is_none_or(|m| md5_of(&dest).as_deref() == Some(m)) {
        eprintln!("[drip] cached: {}", dest.display());
        return Ok(dest);
    }
    let part = dir.join(format!("{file}.part"));
    eprintln!("[drip] downloading: {url}");
    let st = Command::new("curl")
        .args(["-fL", "--retry", "2", "--progress-bar", "-o"])
        .arg(&part)
        .arg(url)
        .status()
        .context("could not run curl")?;
    if !st.success() {
        let _ = fs::remove_file(&part);
        bail!("download failed: {url}");
    }
    if let Some(m) = md5 {
        let got = md5_of(&part).unwrap_or_default();
        if got != m {
            let _ = fs::remove_file(&part);
            bail!("MD5 mismatch (expected {m}, got {got}) — file deleted");
        }
    }
    fs::rename(&part, &dest)?;
    Ok(dest)
}

fn md5_of(p: &Path) -> Option<String> {
    let out = Command::new("md5sum").arg(p).output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().map(str::to_string)
}

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// Tek tırnaklı kabuk dizesi
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Prefix'te verilen programı runner'ın wine'ı ile çalıştırır.
fn run_wine(runner: &Runner, prefix: &Prefix, args: &[OsString]) -> Result<()> {
    let st = match runner {
        Runner::Wine { wine, .. } => {
            let mut c = Command::new(wine);
            c.args(args).env("WINEPREFIX", &prefix.root);
            wine_env(&mut c, wine);
            c.status()
        }
        Runner::Proton { appid } => {
            let cmd = std::iter::once("wine".to_string())
                .chain(args.iter().map(|a| sh_quote(&a.to_string_lossy())))
                .collect::<Vec<_>>()
                .join(" ");
            Command::new("protontricks").args(["-c", &cmd, appid]).status()
        }
    }
    .context("could not run wine")?;
    wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
    if !st.success() {
        bail!("command exited with code {}", st.code().map(|c| c.to_string()).unwrap_or("signal".into()));
    }
    Ok(())
}

/// WINE yanında WINESERVER'ı da aynı kurulumdan ayarla (sürüm uyuşmazlığı olmasın).
fn wine_env(c: &mut Command, wine: &Path) {
    c.env("WINE", wine);
    if let Some(ws) = wineserver_for(wine) {
        c.env("WINESERVER", ws);
    }
}

/// wine ile aynı kurulumdaki wineserver. Ubuntu'da /usr/lib/wine/wineserver bir shell betiği
/// (wineserver64/32'yi seçer); winetricks onun mimarisini anlayamayıp durur ("Unknown file arch") →
/// önce gerçek ikililer, betik en son.
pub fn wineserver_for(wine: &Path) -> Option<PathBuf> {
    let dir = wine.parent()?;
    let is_elf = |p: &Path| fs::File::open(p).and_then(|mut f| {
        let mut b = [0u8; 4];
        std::io::Read::read_exact(&mut f, &mut b).map(|_| b == *b"\x7fELF")
    }).unwrap_or(false);
    let candidates: Vec<PathBuf> = ["wineserver", "wineserver64", "wineserver32"].iter().map(|n| dir.join(n)).filter(|p| p.is_file()).collect();
    candidates.iter().find(|p| is_elf(p)).or(candidates.first()).cloned()
}

/// `wineserver -w` — ama en fazla `limit` kadar. Prefix'te hiç kapanmayan bir servis
/// (ör. EdgeUpdate) varsa sonsuza kadar beklememek için. true: sakinleşti.
fn wait_wineserver(runner: &Runner, prefix: &Prefix, limit: Duration) -> bool {
    let Runner::Wine { wine, .. } = runner else {
        return true; // protontricks kendi bekler
    };
    let ws = wineserver_for(wine).unwrap_or_else(|| PathBuf::from("wineserver"));
    let Ok(mut child) = Command::new(ws).arg("-w").env("WINEPREFIX", &prefix.root).spawn() else {
        return false;
    };
    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            return true;
        }
        if start.elapsed() > limit {
            let _ = child.kill(); // yalnızca bekleyen `wineserver -w`, sunucunun kendisi değil
            let _ = child.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Bu prefix'te çalışan MicrosoftEdgeUpdate.exe süreçlerini sonlandırır (yalnızca onları).
fn stop_edgeupdate(prefix: &Prefix) {
    for p in crate::process::find_wine_processes(true) {
        let same = p.prefix.as_deref().and_then(|x| fs::canonicalize(x).ok())
            == fs::canonicalize(&prefix.root).ok();
        let is_eu = p
            .windows_exe
            .as_deref()
            .is_some_and(|e| e.to_ascii_lowercase().ends_with("microsoftedgeupdate.exe"));
        if same && is_eu {
            // SAFETY: yalnızca sinyal gönderiyoruz
            unsafe {
                libc::kill(p.pid as i32, libc::SIGTERM);
            }
        }
    }
}

/// Prefix'te `wine <args>` çalıştırır ama prefix'in sakinleşmesini beklemez.
fn wine_cmd(runner: &Runner, prefix: &Prefix, args: &[OsString]) -> Command {
    match runner {
        Runner::Wine { wine, .. } => {
            let mut c = Command::new(wine);
            c.args(args).env("WINEPREFIX", &prefix.root);
            wine_env(&mut c, wine);
            c
        }
        Runner::Proton { appid } => {
            let cmd = std::iter::once("wine".to_string())
                .chain(args.iter().map(|a| sh_quote(&a.to_string_lossy())))
                .collect::<Vec<_>>()
                .join(" ");
            let mut c = Command::new("protontricks");
            c.args(["-c", &cmd, appid]);
            c
        }
    }
}

fn reg(runner: &Runner, prefix: &Prefix, args: &[&str]) -> Result<()> {
    let mut v: Vec<OsString> = vec!["reg".into()];
    v.extend(args.iter().map(OsString::from));
    // reg'in "işlem başarıyla tamamlandı" çıktısı yerel kod sayfasında bozuk görünür; gizle.
    let st = wine_cmd(runner, prefix, &v)
        .stdout(std::process::Stdio::null())
        .status()
        .context("could not run wine reg")?;
    if !st.success() {
        bail!("wine reg {} failed", args.join(" "));
    }
    Ok(())
}

fn disable_edgeupdate(runner: &Runner, prefix: &Prefix) -> Result<()> {
    for svc in ["edgeupdate", "edgeupdatem"] {
        reg(
            runner,
            prefix,
            &["add", &format!(r"HKLM\System\CurrentControlSet\Services\{svc}"), "/v", "Start", "/t", "REG_DWORD", "/d", "4", "/f"],
        )?;
    }
    stop_edgeupdate(prefix);
    wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
    Ok(())
}

fn install_webview2(runner: &Runner, prefix: &Prefix, channel: &WebView2Channel) -> Result<()> {
    let setup = download(WEBVIEW2_BOOTSTRAP_URL, WEBVIEW2_BOOTSTRAP_FILE, None)?;
    crate::pe::read(&setup).context("the downloaded bootstrapper is not a valid exe")?;
    let run_bootstrapper = || -> Result<()> {
        eprintln!("[drip] running the bootstrapper (downloads ~150 MB from Microsoft)…");
        let mut child = wine_cmd(runner, prefix, &[setup.clone().into(), "/silent".into(), "/install".into()])
            .spawn()
            .context("could not start the bootstrapper")?;
        let start = Instant::now();
        loop {
            if child.try_wait()?.is_some() {
                break;
            }
            if start.elapsed() > WEBVIEW2_TIMEOUT {
                let _ = child.kill();
                bail!("the bootstrapper did not finish in {} minutes", WEBVIEW2_TIMEOUT.as_secs() / 60);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    };
    // msedgewebview2.exe'yi win7 modunda çalıştır: wine'da güncel sürümde de gerekli
    // (GE-Proton11 + 158'de bu ayar olmadan beyaz ekran — doğrulandı).
    let appdef = || {
        reg(
            runner,
            prefix,
            &["add", r"HKCU\Software\Wine\AppDefaults\msedgewebview2.exe", "/v", "Version", "/t", "REG_SZ", "/d", "win7", "/f"],
        )
    };

    if *channel == WebView2Channel::Latest {
        // Windows sürümüne ve servislere dokunma: kullanıcıda çalışan yapılandırma tam olarak bu.
        let result = run_bootstrapper();
        let a = appdef();
        result?;
        return a.context("could not write the win7 setting for msedgewebview2.exe");
    }

    // Eski wine: geçici win7 → sunucu 109 verir
    let prev = prefix.user_registry().value(r"Software\Wine", "Version").map(str::to_string);
    eprintln!(
        "[drip] temporarily switching the prefix to win7 (now: {})",
        prev.as_deref().unwrap_or("default")
    );
    reg(runner, prefix, &["add", r"HKCU\Software\Wine", "/v", "Version", "/t", "REG_SZ", "/d", "win7", "/f"])?;
    let result = run_bootstrapper();
    // Ne olursa olsun winver'i geri yükle ve kalıcı ayarları yaz
    let restore = match &prev {
        Some(v) => reg(runner, prefix, &["add", r"HKCU\Software\Wine", "/v", "Version", "/t", "REG_SZ", "/d", v, "/f"]),
        None => reg(runner, prefix, &["delete", r"HKCU\Software\Wine", "/v", "Version", "/f"]),
    };
    let a = appdef();
    let svc = disable_edgeupdate(runner, prefix);
    result?;
    restore.context("could not restore the Windows version")?;
    a.context("could not write the win7 setting for msedgewebview2.exe")?;
    svc.context("could not disable the EdgeUpdate services")?;
    Ok(())
}

fn install_gfx(
    runner: &Runner,
    prefix: &Prefix,
    layer: crate::gfx::Layer,
    version: &str,
    placement: &crate::gfx::Placement,
    exe_is_64: bool,
) -> Result<()> {
    use crate::gfx::{Placement, WINE_OWN};
    let delete_override = |d: &str| {
        for name in [d.to_string(), format!("*{d}")] {
            let _ = reg(runner, prefix, &["delete", r"HKCU\Software\Wine\DllOverrides", "/v", &name, "/f"]);
        }
    };
    if version == WINE_OWN {
        // Override yoksa Wine system32'deki yabancı DLL'i değil kendi builtin'ini yükler (doğrulandı).
        let ov = prefix.dll_overrides();
        for d in layer.dlls() {
            if ov.contains_key(*d) {
                delete_override(d);
            }
        }
        wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
        return Ok(());
    }
    let pkg = crate::gfx::fetch(layer, version)?;
    let names = crate::gfx::install_files(layer, &pkg, prefix, placement, exe_is_64, version)?;
    if *placement == Placement::Prefix {
        for n in &names {
            let stem = n.trim_end_matches(".dll");
            reg(runner, prefix, &["add", r"HKCU\Software\Wine\DllOverrides", "/v", stem, "/t", "REG_SZ", "/d", "native", "/f"])?;
        }
        // Eski sürümün bu pakette olmayan DLL'leri (ör. DXVK 2.4+'dan 1.10.3'e inerken d3d8): override kalkınca
        // wine kendi kopyasını kullanır.
        let ov = prefix.dll_overrides();
        for d in layer.dlls() {
            if !names.contains(&format!("{d}.dll")) && ov.contains_key(*d) {
                delete_override(d);
            }
        }
        wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
    }
    Ok(())
}

pub fn execute(step: &Step, runner: &Runner, prefix: &Prefix) -> Result<()> {
    match &step.action {
        Action::Unavailable(why) => bail!("{why}"),
        Action::Winetricks(verb) => {
            let before: Vec<(PathBuf, [u16; 4], Vec<u8>)> = native_copies(step.component, prefix)
                .into_iter()
                .filter_map(|(p, v)| fs::read(&p).ok().map(|b| (p, v, b)))
                .collect();
            let st = match runner {
                Runner::Wine { wine, .. } => {
                    let mut c = Command::new("winetricks");
                    c.args(["-q", verb]).env("WINEPREFIX", &prefix.root);
                    wine_env(&mut c, wine);
                    c.status()
                }
                Runner::Proton { appid } => {
                    Command::new("protontricks").args([appid.as_str(), "-q", verb]).status()
                }
            }
            .context("could not run winetricks/protontricks")?;
            wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
            for note in keep_newer(before) {
                eprintln!("[drip] {note}");
            }
            if !st.success() {
                bail!("winetricks {verb} failed (code {:?})", st.code());
            }
            Ok(())
        }
        Action::WebView2 { channel, .. } => install_webview2(runner, prefix, channel),
        Action::WineGecko { files } => {
            for file in files {
                let (version, _) = crate::prefix::gecko_version_arch(file).context("could not parse the gecko version")?;
                let url = format!("https://dl.winehq.org/wine/wine-gecko/{version}/{file}");
                let msi = download(&url, file, None)?;
                run_wine(runner, prefix, &["msiexec".into(), "/i".into(), msi.into(), "/qn".into()])?;
            }
            Ok(())
        }
        Action::DllOverrides(fixes) => {
            for (dll, v) in fixes {
                match v {
                    Some(v) => reg(runner, prefix, &["add", r"HKCU\Software\Wine\DllOverrides", "/v", dll, "/t", "REG_SZ", "/d", v, "/f"])?,
                    None => {
                        // winetricks "*ad" biçiminde de yazmış olabilir: ikisini de sil
                        for name in [dll.clone(), format!("*{dll}")] {
                            let _ = reg(runner, prefix, &["delete", r"HKCU\Software\Wine\DllOverrides", "/v", &name, "/f"]);
                        }
                    }
                }
            }
            wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
            Ok(())
        }
        Action::AppWinver { exe_name, to, .. } => {
            reg(
                runner,
                prefix,
                &["add", &format!(r"HKCU\Software\Wine\AppDefaults\{exe_name}"), "/v", "Version", "/t", "REG_SZ", "/d", to, "/f"],
            )?;
            wait_wineserver(runner, prefix, SETTLE_TIMEOUT);
            Ok(())
        }
        Action::Gfx { layer, version, placement, exe_is_64, .. } => install_gfx(runner, prefix, *layer, version, placement, *exe_is_64),
        Action::DisableEdgeUpdate => disable_edgeupdate(runner, prefix),
        Action::DxvkConf { path, settings, .. } => crate::gfx::write_conf(path, settings),
        Action::WineMono { file } => {
            let version = file
                .strip_prefix("wine-mono-")
                .and_then(|r| r.split('-').next())
                .context("could not parse the mono version")?;
            let url = format!("https://dl.winehq.org/wine/wine-mono/{version}/{file}");
            let msi = download(&url, file, None)?;
            run_wine(runner, prefix, &["msiexec".into(), "/i".into(), msi.into(), "/qn".into()])?;
            // mscoree.dll silinmişse (remove_mono) wine'ın kendi DLL'lerini geri yükle
            if matches!(prefix.dll_state("mscoree.dll", false), DllState::Absent) {
                eprintln!("[drip] mscoree.dll is missing — refreshing Wine DLLs with wineboot -u");
                run_wine(runner, prefix, &["wineboot".into(), "-u".into()])?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sürüm düşürme koruması: winetricks daha eski bir DLL yazarsa yenisi geri konur, daha yenisini yazarsa dokunulmaz.
    #[test]
    fn keep_newer_puts_back_newer_dll() {
        // Gerçek bir PE (wine'ın kernel32'si, 10.0.x); yoksa test atlanır
        let Ok(orig) = fs::read("/usr/lib/x86_64-linux-gnu/wine/x86_64-windows/kernel32.dll") else { return };
        let v = crate::pe::file_version(&orig).unwrap();
        let mut newer = orig.clone();
        let pos = newer.windows(4).position(|w| w == 0xFEEF04BDu32.to_le_bytes()).unwrap();
        newer[pos + 14..pos + 16].copy_from_slice(&(v[2] + 1).to_le_bytes()); // build +1
        let d = std::env::temp_dir().join(format!("drip-keepnewer-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("x.dll");
        // kurulumdan önce: daha yeni; kurulum eskisini yazar → geri konur
        let before = vec![(p.clone(), crate::pe::file_version(&newer).unwrap(), newer.clone())];
        fs::write(&p, &orig).unwrap();
        let notes = keep_newer(before);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].starts_with("kept the newer x.dll"), "{}", notes[0]);
        assert_eq!(fs::read(&p).unwrap(), newer);
        // kurulumdan önce: eski; kurulum yenisini yazar → dokunulmaz
        let before = vec![(p.clone(), v, orig.clone())];
        fs::write(&p, &newer).unwrap();
        assert!(keep_newer(before).is_empty());
        assert_eq!(fs::read(&p).unwrap(), newer);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn appid_from_prefix() {
        assert_eq!(
            steam_appid_of(Path::new("/games/SteamLibrary/steamapps/compatdata/244210/pfx")).as_deref(),
            Some("244210")
        );
        assert_eq!(steam_appid_of(Path::new("/home/u/.wine")), None);
        assert_eq!(steam_appid_of(Path::new("/x/compatdata/abc/pfx")), None);
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn mono_file_from_real_prefix_if_present() {
        let home = std::env::var("HOME").unwrap();
        let p = Prefix::new(format!("{home}/.wine"));
        if !Prefix::looks_valid(&p.root) {
            return;
        }
        let f = expected_mono_file(&p).expect("~/.wine'da appwiz.cpl'den okunmalı");
        assert!(f.starts_with("wine-mono-") && f.ends_with("-x86.msi"), "{f}");
    }
}

#[cfg(test)]
mod wine_age_tests {
    use super::*;

    #[test]
    fn compares_wine_inf_time_with_prefix_stamp() {
        let t = std::env::temp_dir().join(format!("drip-age-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let wine = t.join("wine-x/bin/wine");
        fs::create_dir_all(wine.parent().unwrap()).unwrap();
        fs::write(&wine, b"").unwrap();
        let inf = t.join("wine-x/share/wine/wine.inf");
        fs::create_dir_all(inf.parent().unwrap()).unwrap();
        fs::write(&inf, b"").unwrap();
        let mtime = fs::metadata(&inf).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let pfx = Prefix::new(t.join("pfx"));
        fs::create_dir_all(&pfx.root).unwrap();
        let runner = Runner::Wine { wine: wine.clone(), source: String::new() };
        let age = |stamp: String| {
            fs::write(pfx.root.join(".update-timestamp"), stamp).unwrap();
            wine_age(&runner, &pfx)
        };
        assert_eq!(age(format!("{mtime}\n")), Some(WineAge::Same));
        assert_eq!(age(format!("{}", mtime - 100)), Some(WineAge::Newer));
        assert_eq!(age(format!("{}", mtime + 100)), Some(WineAge::Older));
        assert_eq!(age("disable".into()), None);
        assert!(plan_warning(&Runner::Proton { appid: "1".into() }, &pfx).is_none());

        // eski wine: tüm adımlar engellenir
        fs::write(pfx.root.join(".update-timestamp"), format!("{}", mtime + 100)).unwrap();
        let verbs: BTreeSet<String> = ["vcrun2022".to_string()].into();
        let steps = plan(&[crate::rules::component("vcrun2022")], &pfx, &verbs, &runner);
        assert!(steps.iter().all(|s| matches!(&s.action, Action::Unavailable(m) if m.contains("downgrade"))), "{steps:?}");
        fs::remove_dir_all(&t).unwrap();
    }
}

#[cfg(test)]
mod webview2_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake_wine(dir: &Path, version: &str) -> PathBuf {
        let w = dir.join(format!("wine-{version}"));
        fs::write(&w, format!("#!/bin/sh\necho 'wine-{version} (Test)'\n")).unwrap();
        fs::set_permissions(&w, fs::Permissions::from_mode(0o755)).unwrap();
        w
    }

    fn fake_prefix(dir: &Path, profile_version: Option<&str>) -> Prefix {
        let p = dir.join("pfx");
        fs::create_dir_all(p.join("drive_c/users/steamuser/AppData/Local")).unwrap();
        fs::write(p.join("system.reg"), "WINE REGISTRY Version 2\n").unwrap();
        fs::write(p.join("user.reg"), "WINE REGISTRY Version 2\n").unwrap();
        if let Some(v) = profile_version {
            let eb = p.join("drive_c/users/steamuser/AppData/Local/SomeGame/EBWebView");
            fs::create_dir_all(&eb).unwrap();
            fs::write(eb.join("Local State"), format!("{{\"a\":1,\"last_version\":\"{v}\",\"b\":2}}")).unwrap();
        }
        Prefix::new(&p)
    }

    #[test]
    fn never_downgrades_webview2_profile() {
        let t = std::env::temp_dir().join(format!("depfinder-wv2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).unwrap();
        let old = Runner::Wine { wine: fake_wine(&t, "9.0"), source: String::new() };
        let new = Runner::Wine { wine: fake_wine(&t, "11.0"), source: String::new() };

        // wine 9 + 158 profili → reddet (109 veriyi silerdi)
        let pfx = fake_prefix(&t.join("a"), Some("158.0.4370.61"));
        assert_eq!(pfx.webview2_required_version().unwrap().0, "158.0.4370.61");
        assert!(matches!(webview2_action(&old, &pfx), Action::Unavailable(m) if m.contains("WIPES")));
        // wine 11 + 158 profili → güncel
        assert!(matches!(
            webview2_action(&new, &pfx),
            Action::WebView2 { channel: WebView2Channel::Latest, required: Some(r), .. } if r == "158.0.4370.61"
        ));
        // wine 9 + profil yok (ya da 109 profili) → 109
        let empty = fake_prefix(&t.join("b"), None);
        assert!(matches!(webview2_action(&old, &empty), Action::WebView2 { channel: WebView2Channel::Legacy109, .. }));
        let same = fake_prefix(&t.join("c"), Some("109.0.1518.140"));
        assert!(matches!(webview2_action(&old, &same), Action::WebView2 { channel: WebView2Channel::Legacy109, .. }));
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn version_compare_is_numeric() {
        use crate::prefix::version_cmp;
        assert!(version_cmp("158.0.4370.61", "109.0.1518.140").is_gt());
        assert!(version_cmp("99.0.1", "109.0").is_lt());
        assert!(version_cmp("109.0.1518.140", "109.0.1518.140").is_eq());
    }
}
