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

    pub fn is_empty(&self) -> bool {
        self.detections.is_empty() && self.unknown.is_empty() && self.messages.is_empty()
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
    found
}

static RE_MSGBOX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"trace:msgbox:MSGBOX_OnInit L"((?:[^"\\]|\\.)*)"(\.\.\.)?"#).unwrap()
});
static RE_DLL_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9_.-]+\.dll\b").unwrap());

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

pub fn analyze_line(report: &mut Report, line_no: usize, line: &str) {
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
}
