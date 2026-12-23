//! Wine/Proton log analizi: satırlardaki hata belirtilerini bileşenlere çevirir.
//!
//! Tanınan belirtiler (wine dlls/ntdll/loader.c ve mscoree mesajları):
//!   err:module:import_dll Library X.dll (which is needed by L"...") not found
//!   err:module:import_dll Loading library X.dll (which is needed by L"...") failed
//!   err:module:import_dll No implementation for X.dll.func imported from L"..."
//!   wine: Call from ... to unimplemented function X.dll.func, aborting
//!   err:mscoree:... Wine Mono is not installed
//!   WebView2 ile ilgili hata satırları
//!   trace:msgbox:MSGBOX_OnInit L"..."  (WINEDEBUG=+msgbox: programın gösterdiği hata penceresi)
//!   err:mshtml:load_gecko Could not find Wine Gecko. HTML rendering will be disabled.  (wine 9 mshtml.dll)
//!   DXVK: "Skipping: Device does not support …", "DXVK: No adapters found", "Failed to create Vulkan instance"
//!   ShellExecuteEx failed: Bad EXE format for …  (64-bit exe + 32-bit prefix; yalnız İngilizce yerel ayarda)
//!   err:winediag:… Wine'ın sistemde eksik gördüğü parçalar (GStreamer, ntlm_auth, GnuTLS, Vulkan …; host.rs)
//!   wine: Unhandled illegal instruction  (işlemcide olmayan komut; cpu.rs)
//!   wine: Unhandled page fault on read access to …  at address …  (+loaddll modülleriyle; crash.rs)
//!   err:virtual:… out of memory for allocation  (32-bit programın adres alanı doldu)

use crate::rules::{self, Component};
use regex::Regex;
use std::io::BufRead;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Symptom {
    /// DLL hiç bulunamadı
    MissingDll { dll: String, needed_by: Option<String> },
    /// DLL var (muhtemelen wine'ın builtin'i) ama istenen fonksiyon yok
    MissingFunction { dll: String, func: String, needed_by: Option<String> },
    /// Belirli bir kalıp (Mono, WebView2 ...)
    Pattern { description: &'static str },
    /// Programın açtığı MessageBox metni (wine 80 karakterden sonrasını "..." ile keser)
    MessageBox { text: String },
    /// Teşhis (değişken metinli): uyumsuzluk ya da DRIP'in düzeltemediği sorun
    Problem { text: String },
}

#[derive(Debug, Clone)]
pub struct Evidence {
    pub line_no: usize,
    pub line: String,
    pub symptom: Symptom,
}

#[derive(Debug)]
pub struct Detection {
    pub component: &'static Component,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Tabloda karşılığı olan eksikler, ilk görülme sırasına göre
    pub detections: Vec<Detection>,
    /// Tabloda karşılığı olmayan eksik DLL'ler (programla gelmesi gereken dosyalar olabilir)
    pub unknown: Vec<Evidence>,
    /// Programın gösterdiği hata pencereleri (MessageBox), ilk görülme sırasına göre
    pub messages: Vec<Evidence>,
    /// DRIP'in kuramayacağı/ayarlayamayacağı sorunlar (Vulkan sürücüsü, 32/64-bit uyuşmazlığı …)
    pub problems: Vec<Evidence>,
    /// DXVK / vkd3d-proton satırlarının birikimi (bir kartın atlanması tek başına sorun değildir)
    pub gfx: crate::gfx::GfxLog,
    /// Yüklenen DLL'ler (+loaddll); çökme adresini dosyaya çevirmek için (crash.rs)
    pub modules: Vec<crate::crash::Module>,
    /// Adres alanı doldu (32-bit program → LAA açıklaması, `explain_memory`)
    pub out_of_memory: bool,
    pub lines_read: usize,
}

impl Report {
    fn add(&mut self, component: &'static Component, ev: Evidence) {
        if let Some(d) = self.detections.iter_mut().find(|d| d.component.id == component.id) {
            if !d.evidence.iter().any(|e| e.symptom == ev.symptom) {
                d.evidence.push(ev);
            }
        } else {
            self.detections.push(Detection { component, evidence: vec![ev] });
        }
    }

    fn add_unknown(&mut self, ev: Evidence) {
        if !self.unknown.iter().any(|e| e.symptom == ev.symptom) {
            self.unknown.push(ev);
        }
    }

    fn add_problem(&mut self, ev: Evidence) {
        if !self.problems.iter().any(|e| e.symptom == ev.symptom) {
            self.problems.push(ev);
        }
    }

    /// Program biliniyorsa genel "bellek bitti" uyarısını ona göre netleştirir (exe'ye dokunulmaz, yalnız teşhis).
    pub fn explain_memory(&mut self, exe: &crate::pe::PeInfo) {
        if !self.out_of_memory || exe.is_64 {
            return;
        }
        let text = if exe.large_address_aware {
            "this 32-bit program used up its 4 GB of address space; no Wine setting gives it more. Lower the texture \
             quality or remove mods"
        } else {
            "this 32-bit program used up its address space: it is not marked Large Address Aware, so plain Wine gives it \
             only 2 GB. Run it with Proton/GE-Proton, which gives such programs 4 GB, or use a 64-bit version if there is one"
        };
        if let Some(e) = self.problems.iter_mut().find(|e| e.line.contains("out of memory for")) {
            e.symptom = Symptom::Problem { text: text.into() };
        }
    }

    pub fn is_empty(&self) -> bool {
        self.detections.is_empty() && self.unknown.is_empty() && self.messages.is_empty() && self.problems.is_empty()
    }
}

static RE_MISSING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:Library|Loading library) (\S+?) \(which is needed by L?"([^"]*)"\) (?:not found|failed)"#,
    )
    .unwrap()
});
static RE_NO_IMPL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"No implementation for (\S+?\.(?i:dll|drv))\.(\S+) imported from L?"([^"]*)""#)
        .unwrap()
});
static RE_UNIMPL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)unimplemented function (\S+?\.(?:dll|drv))\.([^\s,]+)").unwrap()
});
static RE_MONO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Wine Mono is not installed").unwrap());
static RE_WEBVIEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(webview2|msedgewebview|corewebview).*(not found|fail|error|missing|0x80070002)")
        .unwrap()
});

/// .NET ana bilgisayarı (hostfxr) eksik çerçeveyi stderr'e ve hata penceresine yazar:
/// "Framework: 'Microsoft.WindowsDesktop.App', version '6.0.0' (x64)" (eski sürümler:
/// "The framework 'Microsoft.NETCore.App', version '3.1.0' was not found.")
static RE_DOTNET_FW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[Ff]ramework:? '(Microsoft\.[A-Za-z]+\.App)', version '(\d+)\.").unwrap()
});
/// Mono/.NET: "Could not load file or assembly 'Microsoft.Xna.Framework, Version=4.0.0.0, …"
static RE_ASSEMBLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Could not load file or assembly '(Microsoft\.Xna\.Framework[\w.]*), Version=(\d+)\.(\d+)").unwrap()
});
/// .NET Framework isteyen pencereler: "one of the following versions of the .NET Framework: v4.0.30319",
/// "requires .NET Framework 4.7.2"
static RE_NETFX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.NET Framework\b[^0-9]{0,60}v?([1-4])\.(\d)").unwrap());
/// .NET (Core) apphost: "You must install .NET Desktop Runtime 6.0 to run this application"
static RE_NET_RUNTIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)install (?:or update )?\.NET (Desktop |Core )?Runtime (\d+)").unwrap());
/// Daha yeni Windows isteyen pencereler
/// "Ekran kartı desteklenmiyor" pencereleri → dxvk.conf ile üretici kimliğini değiştir
static RE_GPU_REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:unsupported|not supported|incompatible|unknown|unrecogni[sz]ed)[^.\n]{0,30}\b(?:graphics|video|display) (?:card|adapter|hardware|device)|(?:graphics|video|display) (?:card|adapter|hardware|device)[^.\n]{0,40}(?:is not supported|not supported|unsupported|does not meet|doesn't meet|below the minimum)").unwrap()
});
static RE_WINVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:requires?|need(?:s|ed)?|only (?:runs|works) on|supported on|run on)[^.\n]{0,20}\bWindows (?:7|8|8\.1|10|11|Vista)\b|(?:operating system|windows version|os version) (?:is )?(?:not supported|unsupported|too old)|unsupported (?:operating system|windows version)").unwrap()
});
static RE_GECKO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Could not find Wine Gecko").unwrap());
static RE_BAD_EXE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Bad EXE format for (.+?)\.?\s*$").unwrap());
/// İşlemcinin desteklemediği komut (çoğunlukla AVX/AVX2)
static RE_ILLEGAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Unhandled illegal instruction at address").unwrap());

static RE_HOSTFXR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)required library hostfxr\.dll could not be found").unwrap());

/// Metindeki .NET/XNA izlerini bileşene çevirir (log satırı ya da hata penceresi metni).
fn managed_hints(report: &mut Report, text: &str, e: &Evidence) -> bool {
    let mut found = false;
    for c in RE_DOTNET_FW.captures_iter(text) {
        let major = c[2].parse().unwrap_or(0);
        match rules::dotnet_framework_component(&c[1], major) {
            Some(comp) => report.add(comp, e.clone()),
            None => report.add_unknown(e.clone()),
        }
        found = true;
    }
    for c in RE_ASSEMBLY.captures_iter(text) {
        let id = match (&c[2], &c[3]) {
            ("4", "0") => "xna40",
            ("3", "1") => "xna31",
            _ => continue,
        };
        report.add(rules::component(id), e.clone());
        found = true;
    }
    for c in RE_NETFX.captures_iter(text) {
        let id = if &c[1] == "4" { "dotnet48" } else if &c[1] == "1" { continue } else { "dotnet35" };
        report.add(rules::component(id), e.clone());
        found = true;
    }
    for c in RE_NET_RUNTIME.captures_iter(text) {
        let fw = if c.get(1).is_some_and(|m| m.as_str().eq_ignore_ascii_case("desktop ")) {
            "Microsoft.WindowsDesktop.App"
        } else {
            "Microsoft.NETCore.App"
        };
        if let Some(comp) = rules::dotnet_framework_component(fw, c[2].parse().unwrap_or(0)) {
            report.add(comp, e.clone());
            found = true;
        }
    }
    found
}

static RE_MSGBOX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"trace:msgbox:MSGBOX_OnInit L"((?:[^"\\]|\\.)*)"(\.\.\.)?"#).unwrap()
});
static RE_DLL_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9_.-]+\.(?:dll|ocx|ax)\b").unwrap());

/// wine'ın debugstr_w kaçışlarını çözer: \n \t \r \" \\ ve \XXXX (4 hane onaltılık).
pub fn decode_debugstr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('n') => { it.next(); out.push('\n'); }
            Some('t') => { it.next(); out.push('\t'); }
            Some('r') => { it.next(); }
            Some('"') => { it.next(); out.push('"'); }
            Some('\\') => { it.next(); out.push('\\'); }
            Some(h) if h.is_ascii_hexdigit() => {
                let hex: String = it.clone().take(4).collect();
                match (hex.len() == 4).then(|| u32::from_str_radix(&hex, 16).ok()).flatten().and_then(char::from_u32) {
                    Some(ch) => {
                        for _ in 0..4 { it.next(); }
                        out.push(ch);
                    }
                    None => out.push('\\'),
                }
            }
            _ => out.push('\\'),
        }
    }
    out
}

/// Log'daki çift ters bölüleri (C:\\x\\y.exe) tekleştirir.
fn unescape(s: &str) -> String {
    s.replace("\\\\", "\\")
}

static RE_GST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"GStreamer doesn't support (.+?), please install appropriate plugins").unwrap());

/// Wine'ın "winediag" uyarıları ve benzerleri: Linux tarafında eksik parça → ne kurulacağı (dağıtıma göre).
/// Metinler Wine 9.0 kaynağından (host.rs başındaki liste).
fn winediag(line: &str) -> Option<String> {
    use crate::host::{Need, install_hint};
    if let Some(c) = RE_GST.captures(line) {
        return Some(format!(
            "Wine could not play media ({}) because GStreamer plugins are missing; videos may stay black or the \
             program may crash: {}",
            c[1].trim_start_matches("GStreamer doesn't support ").trim(),
            install_hint(Need::GStreamer)
        ));
    }
    let has = |s: &str| line.contains(s);
    Some(if has("ntlm_auth was not found") {
        format!("ntlm_auth is missing (Windows sign-in/NTLM authentication fails without it): {}", install_hint(Need::NtlmAuth))
    } else if has("failed to load libgnutls") {
        format!("Wine could not load GnuTLS (HTTPS and encryption fail): {}", install_hint(Need::GnuTls))
    } else if has("winediag") && (has("Failed to load Vulkan.") || has("Failed to load Vulkan library.")) {
        format!(
            "Wine could not load Vulkan, so Direct3D 12 / DXVK cannot start: {} — for 32-bit programs: {}",
            install_hint(Need::Vulkan),
            install_hint(Need::Vulkan32)
        )
    } else if has("Too many open files, ulimit -n") {
        "the program ran out of open files; raise the limit (ulimit -n 524288, or DefaultLimitNOFILE=524288 in \
         /etc/systemd/system.conf and user.conf, then log in again)"
            .to_string()
    } else if has("No software synthesizer midi port found") {
        format!("MIDI music will be silent: no software synthesizer; {}", install_hint(Need::Midi))
    } else if has("requires libv4l2") {
        format!("the webcam cannot be used without libv4l2: {}", install_hint(Need::V4l))
    } else if has("No ODBC drivers could be found") {
        "the program wants a database (ODBC) driver; install unixODBC and the driver it needs".to_string()
    } else if has("tried to create a window, but no driver could be loaded") {
        "Wine could not open a window: no display driver. Start it from a desktop session (DISPLAY/WAYLAND_DISPLAY set); \
         if you are in one, Wine's X11 libraries (32-bit too) are missing"
            .to_string()
    } else if has("likely the result of a broken .NET installation") {
        "the program called a function that only a broken .NET installation calls; reinstall .NET in this prefix \
         (drip fix -c dotnet48) or remove the half-installed one"
            .to_string()
    } else if has("You may be missing a libnss plugin") {
        "name lookups fail (getaddrinfo EBUSY): a 32-bit NSS plugin your system uses is missing (for example the \
         :i386 / lib32 version of libnss-mdns or libnss-systemd)"
            .to_string()
    } else if has("16-bit LDT support may be missing") {
        "this is a 16-bit Windows program; it needs 16-bit LDT support in the kernel (sudo sysctl -w abi.ldt16=1); \
         some kernels are built without it"
            .to_string()
    } else if has("out of memory for ") && has(":virtual:") {
        "the program ran out of memory address space. If it is a 32-bit program: Proton/GE-Proton give 32-bit \
         programs 4 GB (WINE_LARGE_ADDRESS_AWARE=1, on by default there); plain Wine gives 4 GB only to programs marked \
         Large Address Aware, others get 2 GB"
            .to_string()
    } else {
        return None;
    })
}

pub fn analyze_line(report: &mut Report, line_no: usize, line: &str) {
    if crate::crash::feed(&mut report.modules, line) {
        return;
    }
    let ev = |symptom| Evidence { line_no, line: line.trim_end().to_string(), symptom };

    if let Some(c) = RE_MISSING.captures(line) {
        let dll = c[1].to_string();
        let needed_by = Some(unescape(&c[2])).filter(|s| !s.is_empty());
        let e = ev(Symptom::MissingDll { dll: dll.clone(), needed_by });
        match rules::component_for_dll(&dll) {
            Some(comp) => report.add(comp, e),
            None => report.add_unknown(e),
        }
        return;
    }
    if let Some(c) = RE_NO_IMPL.captures(line) {
        let dll = c[1].to_string();
        if let Some(comp) = rules::component_for_dll(&dll) {
            let needed_by = Some(unescape(&c[3])).filter(|s| !s.is_empty());
            report.add(comp, ev(Symptom::MissingFunction { dll, func: c[2].to_string(), needed_by }));
        }
        return;
    }
    if let Some(c) = RE_UNIMPL.captures(line) {
        let dll = c[1].to_string();
        if let Some(comp) = rules::component_for_dll(&dll) {
            report.add(
                comp,
                ev(Symptom::MissingFunction { dll, func: c[2].to_string(), needed_by: None }),
            );
        }
        return;
    }
    if let Some(c) = RE_MSGBOX.captures(line) {
        let mut text = decode_debugstr(&c[1]);
        if c.get(2).is_some() {
            text.push('…');
        }
        let e = ev(Symptom::MessageBox { text: text.clone() });
        managed_hints(report, &text, &e);
        if RE_WINVER.is_match(&text) {
            report.add(rules::component("winver"), e.clone());
        }
        if RE_GPU_REFUSED.is_match(&text) {
            report.add(rules::component("dxvk-conf"), e.clone());
        }
        // "MSVCP140.dll bulunamadı" türü pencerelerdeki DLL adları → bileşen
        for m in RE_DLL_NAME.find_iter(&text) {
            if let Some(comp) = rules::component_for_dll(m.as_str()) {
                report.add(comp, e.clone());
            }
        }
        if !report.messages.iter().any(|x| x.symptom == e.symptom) {
            report.messages.push(e);
        }
        return;
    }
    if RE_DOTNET_FW.is_match(line) {
        managed_hints(report, line, &ev(Symptom::Pattern { description: "the .NET host reports a missing framework" }));
        return;
    }
    if RE_ASSEMBLY.is_match(line) {
        managed_hints(report, line, &ev(Symptom::Pattern { description: "an XNA assembly could not be loaded" }));
        return;
    }
    if RE_GECKO.is_match(line) {
        report.add(
            rules::component("wine-gecko"),
            ev(Symptom::Pattern { description: "Wine Gecko is not installed (HTML pages render blank)" }),
        );
        return;
    }
    if let Some(c) = RE_BAD_EXE.captures(line) {
        report.add_problem(ev(Symptom::Problem {
            text: format!(
                "Wine refused {} (bad EXE format): a 64-bit program in a 32-bit prefix, or a damaged file. \
                 A 64-bit program needs a 64-bit prefix.",
                c[1].trim()
            ),
        }));
        return;
    }
    if let Some(text) = winediag(line) {
        report.out_of_memory |= line.contains("out of memory for ");
        report.add_problem(ev(Symptom::Problem { text }));
        return;
    }
    if RE_ILLEGAL.is_match(line) {
        report.add_problem(ev(Symptom::Problem { text: crate::cpu::illegal_instruction_text(None) }));
        return;
    }
    if let Some(c) = crate::crash::parse(line) {
        let text = crate::crash::explain(&c, &report.modules);
        report.add_problem(ev(Symptom::Problem { text }));
        return;
    }
    if report.gfx.feed(line) {
        use crate::gfx::{Layer, Problem};
        if let Some(reason) = report.gfx.no_vulkan.clone() {
            report.add_problem(ev(Symptom::Problem {
                text: format!(
                    "Vulkan could not start ({reason}). Install the Vulkan driver for your graphics card, \
                     including the 32-bit one for 32-bit games; changing the DXVK/vkd3d-proton version will not help."
                ),
            }));
        }
        if let Some(fl) = report.gfx.feature_level.clone() {
            report.add_problem(ev(Symptom::Problem {
                text: format!(
                    "the game needs Direct3D feature level {}, which this graphics card (or its driver) cannot provide",
                    fl.trim_start_matches("D3D_FEATURE_LEVEL_").replace('_', ".")
                ),
            }));
        }
        for layer in Layer::ALL {
            let l = report.gfx.layer(layer);
            if let Some(Problem::Incompatible { reason, needs_vulkan_13 }) = l.problem(layer) {
                let suggest = crate::gfx::recommend(layer, l.version.as_deref(), needs_vulkan_13);
                let ver = l.version.as_deref().map(|v| format!("{} {v}", layer.name())).unwrap_or_else(|| layer.name().into());
                report.add(
                    rules::component(layer.id()),
                    ev(Symptom::Problem {
                        text: format!(
                            "{ver} is incompatible with the graphics card: {reason} — try {}",
                            crate::gfx::version_label(layer, &suggest)
                        ),
                    }),
                );
            }
        }
        return;
    }
    if RE_HOSTFXR.is_match(line) {
        report.add_unknown(ev(Symptom::MissingDll { dll: "hostfxr.dll".into(), needed_by: None }));
        return;
    }
    if RE_MONO.is_match(line) {
        report.add(
            rules::component("wine-mono"),
            ev(Symptom::Pattern { description: "Wine Mono is not installed (.NET program)" }),
        );
        return;
    }
    if RE_WEBVIEW.is_match(line) {
        report.add(
            rules::component("webview2"),
            ev(Symptom::Pattern { description: "WebView2 error" }),
        );
    }
}

pub fn analyze<R: BufRead>(reader: R) -> std::io::Result<Report> {
    let mut report = Report::default();
    // Log'lar UTF-8 olmayan bayt içerebilir: satırı bayt olarak okuyup kayıplı çevir.
    for (i, raw) in reader.split(b'\n').enumerate() {
        let raw = raw?;
        let line = String::from_utf8_lossy(&raw);
        analyze_line(&mut report, i + 1, &line);
        report.lines_read = i + 1;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Report {
        analyze(text.as_bytes()).unwrap()
    }

    #[test]
    fn dotnet_host_and_xna_messages() {
        let r = run(concat!(
            "You must install or update .NET to run this application.\n",
            "Framework: 'Microsoft.WindowsDesktop.App', version '8.0.0' (x64)\n",
            "The framework 'Microsoft.NETCore.App', version '3.1.0' was not found.\n",
            "Unhandled Exception: System.IO.FileNotFoundException: Could not load file or assembly ",
            "'Microsoft.Xna.Framework.Game, Version=4.0.0.0, Culture=neutral' or one of its dependencies.\n",
            "A fatal error occurred. The required library hostfxr.dll could not be found.\n",
            "Framework: 'Microsoft.AspNetCore.App', version '8.0.0' (x64)\n",
        ));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["dotnetdesktop8", "dotnetcore3", "xna40"]);
        assert_eq!(r.unknown.len(), 2, "{:?}", r.unknown);

        // aynı bilgi hata penceresinde de gelir
        let r = run(r#"trace:msgbox:MSGBOX_OnInit L"Framework: 'Microsoft.NETCore.App', version '6.0.0' (x86)""#);
        assert_eq!(r.detections[0].component.id, "dotnet6");
    }

    #[test]
    fn missing_dll_maps_to_component_and_dedupes() {
        let r = run(concat!(
            "0024:err:module:import_dll Library MSVCR100.dll (which is needed by L\"C:\\\\Games\\\\x\\\\game.exe\") not found\n",
            "0024:err:module:import_dll Library MSVCR100.dll (which is needed by L\"C:\\\\Games\\\\x\\\\game.exe\") not found\n",
            "0024:err:module:import_dll Library MSVCP100.dll (which is needed by L\"C:\\\\Games\\\\x\\\\game.exe\") not found\n",
            "0024:err:module:LdrInitializeThunk Importing dlls for L\"C:\\\\Games\\\\x\\\\game.exe\" failed, status c0000135\n",
        ));
        assert_eq!(r.detections.len(), 1);
        let d = &r.detections[0];
        assert_eq!(d.component.id, "vcrun2010");
        assert_eq!(d.evidence.len(), 2);
        assert_eq!(
            d.evidence[0].symptom,
            Symptom::MissingDll {
                dll: "MSVCR100.dll".into(),
                needed_by: Some("C:\\Games\\x\\game.exe".into())
            }
        );
        assert!(r.unknown.is_empty());
    }

    #[test]
    fn proton_timestamp_prefix_and_unknown_dll() {
        let r = run(
            "12345.678:0124:0128:err:module:import_dll Library steam_api64.dll (which is needed by L\"Z:\\\\g\\\\a.exe\") not found\n",
        );
        assert!(r.detections.is_empty());
        assert_eq!(r.unknown.len(), 1);
    }

    /// wine 9'un gerçek çıktısı (tests/fixtures/wine9-gercek.log)
    #[test]
    fn real_wine9_log() {
        let r = run(include_str!("../tests/fixtures/wine9-gercek.log"));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["openal", "vcrun2010"]);
        assert_eq!(r.detections[1].evidence.len(), 1, "iki unimplemented satırı tek belirti");
        assert_eq!(r.unknown.len(), 1);
        assert!(matches!(
            &r.unknown[0].symptom,
            Symptom::MissingDll { dll, needed_by: Some(n) }
                if dll == "zzzzbase.dll" && n == "Z:\\games\\test\\missing_zzzz.exe"
        ));
    }

    #[test]
    fn no_implementation_mono_and_webview() {
        let r = run(concat!(
            "err:module:import_dll No implementation for msvcp140.dll.?_Xbad_function_call@std@@YAXXZ imported from L\"C:\\\\a.exe\", setting to 0xdeadbeef\n",
            "0030:err:mscoree:CLRRuntimeInfo_GetRuntimeHost Wine Mono is not installed\n",
            "[app] CreateCoreWebView2EnvironmentWithOptions failed: 0x80070002\n",
        ));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["vcrun2022", "wine-mono", "webview2"]);
    }

    #[test]
    fn message_box_decoded_and_mapped() {
        // msiexec /? çıktısından (wine 9, gerçek) ve DLL adı içeren bir pencere
        let r = run(concat!(
            "0100:trace:msgbox:MSGBOX_OnInit L\"Windows Y\\00fckleyici 4.5\\n\\nKullan\\0131m:\\tx \\\"q\\\"\"...\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"The code execution cannot proceed because MSVCP140.dll was not found.\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"The code execution cannot proceed because MSVCP140.dll was not found.\"\n",
        ));
        assert_eq!(r.messages.len(), 2);
        assert_eq!(
            r.messages[0].symptom,
            Symptom::MessageBox { text: "Windows Yükleyici 4.5\n\nKullanım:\tx \"q\"…".into() }
        );
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["vcrun2022"]);
    }

    #[test]
    fn gecko_dxvk_badexe_and_dialog_texts() {
        let r = run(concat!(
            // wine 9 mshtml.dll'deki metin
            "0024:err:mshtml:load_gecko Could not find Wine Gecko. HTML rendering will be disabled.\n",
            // gerçek wine 9 çıktısı (32-bit prefix'te 64-bit exe, LC_ALL=C)
            "ShellExecuteEx failed: Bad EXE format for Z:\\usr\\lib\\hostname.exe.\n",
            // DXVK kaynağındaki mesajlar
            "info:  DXVK: v2.3\n",
            "info:    Skipping: Device does not support Vulkan 1.3\n",
            "warn:  DXVK: No adapters found. Please check your device filter settings\n",
            // VB6 / .NET / Windows sürümü pencereleri
            "0024:trace:msgbox:MSGBOX_OnInit L\"Component 'MSCOMCTL.OCX' or one of its dependencies not correctly registered: a file is missing or invalid\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"To run this application, you first must install one of the following versions of the .NET Framework:\\n  v4.0.30319\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"You must install .NET Desktop Runtime 6.0.36 (x64)\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"This program requires Windows 7 or later.\"\n",
        ));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["wine-gecko", "dxvk", "comctl32ocx", "dotnet48", "dotnetdesktop6", "winver"]);
        assert_eq!(r.problems.len(), 1);
        assert!(matches!(&r.problems[0].symptom, Symptom::Problem { text } if text.contains("64-bit")));
        let dx = &r.detections[1].evidence[0].symptom;
        assert!(matches!(dx, Symptom::Problem { text } if text.contains("DXVK 2.3") && text.contains("1.10.3")), "{dx:?}");

        // Vulkan hiç yok → düzeltilemeyen sorun, DXVK bileşeni değil
        let r = run("err:   DxvkInstance::createInstance: Failed to create Vulkan instance\n");
        assert!(r.detections.is_empty());
        assert_eq!(r.problems.len(), 1);
        // vkd3d-proton (stderr, "%04x:seviye:fonksiyon:" biçimi) ve işlemci
        let r = run(concat!(
            "0124:warn:vkd3d_select_physical_device: Physical device 0 does not support required Vulkan version, ignoring.\n",
            "0124:err:vkd3d_select_physical_device: No physical device available.\n",
            // gerçek wine 9 çıktısı
            "wine: Unhandled illegal instruction at address 0000000140001450 (thread 00cc), starting debugger...\n",
        ));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["vkd3d-proton"]);
        assert!(matches!(&r.detections[0].evidence[0].symptom, Symptom::Problem { text } if text.contains("vkd3d-proton 2.8")));
        assert!(matches!(&r.problems[0].symptom, Symptom::Problem { text } if text.contains("illegal processor instruction")));
        // winediag (Wine 9.0 kaynağındaki metinler)
        let r = run(concat!(
            "0130:err:winediag:h264_decoder_create GStreamer doesn't support H.264 decoding, please install appropriate plugins\n",
            "0024:err:winediag:ntlm_check_version ntlm_auth was not found. Make sure that ntlm_auth >= 3.0.25 is in your path. Usually, you can find it in the winbind package of your distribution.\n",
            "0024:err:winediag:process_attach failed to load libgnutls, no support for encryption\n",
            "0024:err:winediag:wined3d_dll_init Setting maximum allowed wined3d GL version to 4.6.\n",
        ));
        assert!(r.detections.is_empty());
        assert_eq!(r.problems.len(), 3, "{:?}", r.problems);
        assert!(matches!(&r.problems[0].symptom, Symptom::Problem { text } if text.contains("H.264") && text.contains("GStreamer")));
        // Ekran kartını reddeden pencere → dxvk-conf; sıradan pencere değil
        let r = run(concat!(
            "0024:trace:msgbox:MSGBOX_OnInit L\"Your graphics card is not supported. Minimum: GeForce GTX 660\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"Unsupported video card detected\"\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"Please update your graphics card driver to the latest version\"\n",
        ));
        let ids: Vec<_> = r.detections.iter().map(|d| d.component.id).collect();
        assert_eq!(ids, ["dxvk-conf"]);
        assert_eq!(r.detections[0].evidence.len(), 2);
        // Bellek: genel açıklama, program bilinince netleşir
        let mut r = run("0024:err:virtual:allocate_virtual_memory out of memory for allocation, base (nil) size 10000000\n");
        assert!(r.out_of_memory && r.problems.len() == 1);
        let mut pe = crate::pe::PeInfo { is_64: false, ..Default::default() };
        r.explain_memory(&pe);
        assert!(matches!(&r.problems[0].symptom, Symptom::Problem { text } if text.contains("only 2 GB")));
        pe.large_address_aware = true;
        r.explain_memory(&pe);
        assert!(matches!(&r.problems[0].symptom, Symptom::Problem { text } if text.contains("4 GB of address space")));
        // Sorunsuz DXVK logu ve sıradan pencereler yanlış alarm vermez
        let r = run(concat!(
            "info:  DXVK: v2.1-5-g08118131\n",
            "info:    Skipping: Software driver\n",
            "0024:trace:msgbox:MSGBOX_OnInit L\"Windows Installer 4.5\"\n",
        ));
        assert!(r.detections.is_empty() && r.problems.is_empty(), "{:?}", r.detections);
    }
}
