//! Prefix sağlığı (`drip check`, GUI "Prefix health"): programa bakmadan bütün prefix'i denetler.
//! Bulgular taramayla aynı `Finding` biçiminde: bileşeni olan → `drip fix -c …` ile onarılır, olmayan → teşhis.
//!
//! Kontroller: kuracak Wine prefix'ten eski mi, Wine Gecko / Wine Mono, DLL override'ları (gölgelenmiş gerçek DLL'ler,
//! gerçek kopyası olmayan yalnız-native override'lar), EdgeUpdate servisleri, yarım WebView2, prefix'teki DXVK /
//! vkd3d-proton ↔ ekran kartı, boş disk alanı, Linux tarafındaki kütüphaneler (Steam/Proton prefix'lerinde atlanır:
//! Proton kendi çalışma ortamını getirir), vm.max_map_count, yazı tipleri.

use crate::gfx::{self, Layer};
use crate::install::{self, Runner, WineAge};
use crate::prefix::{Prefix, WebView2State, override_prefers_native};
use crate::rules;
use crate::scan::{Certainty, Finding};
use anyhow::{Result, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct HealthReport {
    pub prefix: PathBuf,
    pub is_64: bool,
    /// Steam/Proton, Lutris … bu prefix'i yönetiyor (DLL'leri ve override'ları başlangıçta kendisi verir)
    pub launcher: bool,
    pub findings: Vec<Finding>,
    /// Bilgi satırları: Windows sürümü, DXVK sürümü, boş alan …
    pub info: Vec<String>,
    /// "dll-overrides" onarımının ayrıntısı (plan bunları yeniden hesaplar; burada gösterim için)
    pub override_fixes: BTreeMap<String, Option<String>>,
}

impl HealthReport {
    fn push(&mut self, component: &str, certainty: Certainty, reason: String) {
        self.findings.push(Finding { component: Some(rules::component(component)), certainty, reason, problem: false });
    }

    fn problem(&mut self, certainty: Certainty, reason: String) {
        self.findings.push(Finding { component: None, certainty, reason, problem: true });
    }

    /// Onarılabilir bileşenler (taramadaki gibi, kesin olan önce)
    pub fn components(&self) -> Vec<(&'static rules::Component, Certainty)> {
        let mut m: Vec<(&'static rules::Component, Certainty)> = Vec::new();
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

    pub fn is_healthy(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Boş disk alanı (bayt); yol yoksa var olan en yakın üst dizininki
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = path.ancestors().find(|p| p.exists())?;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c geçerli bir C dizgisi, st yazılabilir bir statvfs
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
}

pub fn human_size(bytes: u64) -> String {
    let gb = bytes as f64 / 1024f64.powi(3);
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{:.0} MB", bytes as f64 / 1024f64.powi(2)) }
}

/// `runner`: onarımı yapacak Wine (yoksa Wine'a bağlı kontroller atlanır).
pub fn check(prefix_path: &Path, runner: Option<&Runner>) -> Result<HealthReport> {
    if !Prefix::looks_valid(prefix_path) {
        bail!("{} is not a Wine prefix (no system.reg / drive_c)", prefix_path.display());
    }
    let prefix = Prefix::new(prefix_path);
    let launcher = gfx::launcher_managed(prefix_path);
    let steam = install::steam_appid_of(prefix_path).is_some();
    let mut r = HealthReport {
        prefix: prefix_path.to_path_buf(),
        is_64: prefix.is_64bit(),
        launcher,
        findings: Vec::new(),
        info: Vec::new(),
        override_fixes: BTreeMap::new(),
    };
    r.info.push(format!("{} prefix", if r.is_64 { "64-bit" } else { "32-bit" }));
    if let Some(v) = prefix.global_winver() {
        r.info.push(format!("Windows version: {v}"));
    }

    // 1. Kuracak Wine prefix'i en son güncelleyenden eski mi?
    if let Some(runner) = runner {
        r.info.push(format!("installs with: {}", runner.describe()));
        if install::wine_age(runner, &prefix) == Some(WineAge::Older) {
            r.problem(
                Certainty::Certain,
                "the Wine DRIP would install with is older than the one that last updated this prefix; installing \
                 with it would downgrade the prefix's Wine files. Start the program once with its newer Wine/Proton \
                 while DRIP is open, or pass that Wine (drip check --wine …)"
                    .into(),
            );
        }
    }

    let overrides = prefix.dll_overrides();
    let disabled = |d: &str| overrides.get(d).is_some_and(|v| v.is_empty());

    // 2. Wine Gecko (HTML) ve Wine Mono (.NET) — kullanıcı bilerek kapattıysa (override boş) dokunma
    if !disabled("mshtml") {
        let wi = crate::wineinst::WineInstall::for_prefix(prefix_path, None);
        if let Some(missing) = prefix.gecko_missing(&crate::wineinst::shared_gecko_dirs(wi.as_ref()))
            && !missing.is_empty()
        {
            r.push(
                "wine-gecko",
                Certainty::Likely,
                format!("Wine Gecko is missing ({}): programs that show web pages or HTML help render blank", missing.join(", ")),
            );
        }
    }
    if !disabled("mscoree") && !prefix.mono_installed() && !prefix.dotnet4_native() {
        r.push("wine-mono", Certainty::Likely, "neither Wine Mono nor .NET is installed: .NET programs will not start".into());
    }

    // 3. DLL override'ları
    if let Some(runner) = runner
        && !launcher
    {
        for (dll, v) in install::override_fixes(&prefix, runner, None) {
            r.override_fixes.insert(dll, v);
        }
    } else {
        for dll in prefix.native_only_without_native() {
            r.override_fixes.insert(dll, Some("native,builtin".into()));
        }
    }
    let broken = prefix.native_only_without_native();
    for (dll, v) in &r.override_fixes.clone() {
        let reason = if broken.contains(dll) {
            format!(
                "{dll} is set to load only a native copy ('{}'), but the prefix has only Wine's own copy, so every \
                 program that needs it fails to load it (left over from a removed DXVK or runtime?) → {}",
                overrides.get(dll).map(String::as_str).unwrap_or("native"),
                v.as_deref().unwrap_or("remove")
            )
        } else {
            format!("the real {dll}.dll in the prefix is never used because there is no DLL override → {}", v.as_deref().unwrap_or("remove"))
        };
        r.push("dll-overrides", Certainty::Certain, reason);
    }

    // 4. EdgeUpdate servisleri: her Wine açılışında başlar, kapanmaz
    if prefix.edgeupdate_service_enabled() {
        r.push(
            "edgeupdate-off",
            Certainty::Certain,
            "the EdgeUpdate services start with every Wine program and never stop: winetricks, installers and \
             'wineserver -w' hang, and the prefix never shuts down"
                .into(),
        );
    }

    // 5. Yarım WebView2 kurulumu
    if let WebView2State::Broken(v) = prefix.webview2() {
        r.push("webview2", Certainty::Certain, format!("WebView2 {v} is registered but msedgewebview2.exe is missing (broken install)"));
    }

    // 6. Prefix'e kurulu DXVK / vkd3d-proton ↔ ekran kartı (düz wine; başlatıcı her açılışta kendisininkini koyar)
    if !launcher {
        for layer in Layer::ALL {
            let main_dll = layer.dlls().iter().find(|d| overrides.get(**d).is_some_and(|v| override_prefers_native(v)));
            let Some(main_dll) = main_dll else { continue };
            let Some((version, _)) = gfx::layer_in_dir(layer, &prefix.system_dir(r.is_64)) else { continue };
            r.info.push(format!("{} in the prefix: {}", layer.name(), version.as_deref().unwrap_or("version unknown")));
            if let Some(why) = gfx::static_incompatibility(layer, version.as_deref()) {
                let suggest = gfx::recommend(layer, version.as_deref(), true);
                r.problem(
                    Certainty::Certain,
                    format!(
                        "{why} ({main_dll} override is native). Switch it per game: drip graphics <game.exe> --{} {suggest}",
                        if layer == Layer::Dxvk { "dxvk" } else { "vkd3d" }
                    ),
                );
            }
        }
    }

    // 7. Boş disk alanı (kurulumlar ve oyun güncellemeleri için)
    if let Some(free) = free_space(prefix_path) {
        r.info.push(format!("free space: {}", human_size(free)));
        if free < 2 * 1024 * 1024 * 1024 {
            r.problem(
                Certainty::Certain,
                format!("only {} free on the prefix's disk: installers and games fail in odd ways when the disk fills up", human_size(free)),
            );
        }
    }

    // 8. Linux tarafı (Proton kendi kütüphanelerini getirir)
    if !steam {
        for issue in crate::host::check(r.is_64) {
            r.problem(Certainty::Likely, issue.text);
        }
    }

    // Çekirdek sınırı Proton'u da etkiler
    if let Some(text) = crate::host::map_count_issue() {
        r.problem(Certainty::Likely, text);
    }

    // 9. Yazı tipleri (Proton Arial yerine geçen fontları kendi getirir)
    if !launcher {
        for (id, reason) in crate::fonts::check(&prefix) {
            r.push(id, Certainty::Likely, reason);
        }
    }

    r.findings.sort_by_key(|f| f.certainty);
    Ok(r)
}
