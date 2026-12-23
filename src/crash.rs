//! Çökme teşhisi: "wine: Unhandled …" satırındaki adresi, `WINEDEBUG=+loaddll` ile görülen modüllerle
//! eşleyip hangi dosyanın içinde çöktüğünü ve ne denenebileceğini söyler. Yalnızca teşhis; hiçbir şey kurmaz.
//!
//! Metinler Wine 9.0 ikililerinden (kernelbase.dll, ntdll.dll):
//!   "wine: %s (thread %04lx), starting debugger..."  ←  "Unhandled page fault on %s access to %p", " at address %p"
//!   trace:loaddll:build_module Loaded L"C:\\windows\\system32\\ntdll.dll" at 0000000170000000: builtin
//!   trace:loaddll:free_modref Unloaded module L"…" : builtin
//!
//! %p 32-bit süreçte 8, 64-bit süreçte 16 hane basar → iki bitliğin modülleri karışmaz. Aynı adrese birden çok
//! sürecin exe'si yüklenebilir (explorer.exe, services.exe …): C:\windows dışındaki ve en son yüklenen seçilir.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// Windows yolu (Wine 80 karakterden uzununu keser)
    pub path: String,
    pub base: u64,
    pub is_64: bool,
    pub builtin: bool,
}

impl Module {
    pub fn name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }

    fn in_windows(&self) -> bool {
        self.path.to_ascii_lowercase().starts_with("c:\\windows\\")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    /// "page fault on read access to 0000000000000000", "exception 0xe06d7363 in thread 24" …
    pub what: String,
    pub address: u64,
    pub is_64: bool,
}

static RE_LOADED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"loaddll:\w+ Loaded L"((?:[^"\\]|\\.)*)"(?:\.\.\.)? at (?:0x)?([0-9A-Fa-f]+): (\w+)"#).unwrap()
});
static RE_UNLOADED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"loaddll:\w+ Unloaded module L"((?:[^"\\]|\\.)*)""#).unwrap());
static RE_CRASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"wine: Unhandled (.+?) at address (?:0x)?([0-9A-Fa-f]+)").unwrap());
static RE_ACCESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"page fault on (\w+) access to (?:0x)?([0-9A-Fa-f]+)").unwrap());
static RE_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"exception (?:0x)?([0-9A-Fa-f]{8})").unwrap());

/// `+loaddll` satırıysa modül listesini günceller. true: satır tüketildi.
pub fn feed(modules: &mut Vec<Module>, line: &str) -> bool {
    if !line.contains(":loaddll:") {
        return false;
    }
    if let Some(c) = RE_LOADED.captures(line) {
        if let Ok(base) = u64::from_str_radix(&c[2], 16) {
            let path = crate::log::decode_debugstr(&c[1]);
            modules.push(Module { path, base, is_64: c[2].len() > 8, builtin: &c[3] == "builtin" });
        }
    } else if let Some(c) = RE_UNLOADED.captures(line) {
        let path = crate::log::decode_debugstr(&c[1]);
        if let Some(i) = modules.iter().rposition(|m| m.path == path) {
            modules.remove(i);
        }
    }
    true
}

pub fn parse(line: &str) -> Option<Crash> {
    let c = RE_CRASH.captures(line)?;
    Some(Crash { what: c[1].to_string(), address: u64::from_str_radix(&c[2], 16).ok()?, is_64: c[2].len() > 8 })
}

/// Adresin içinde olduğu modül. Boyutlar logda yok: en yakın alttaki modül, makul bir uzaklık sınırıyla.
pub fn module_at(modules: &[Module], address: u64, is_64: bool) -> Option<&Module> {
    let base = modules.iter().filter(|m| m.is_64 == is_64 && m.base <= address).map(|m| m.base).max()?;
    let mut same = modules.iter().filter(|m| m.is_64 == is_64 && m.base == base);
    let m = same.clone().rfind(|m| !m.in_windows()).or_else(|| same.next_back())?;
    let limit: u64 = if m.in_windows() { 64 << 20 } else { 512 << 20 };
    (address - base < limit).then_some(m)
}

/// Çöktüğü dosyaya göre açıklama + öneri
fn advice(m: &Module) -> String {
    let lower = m.name().to_ascii_lowercase();
    let stem = lower.trim_end_matches(".dll");
    let starts = |list: &[&str]| list.iter().any(|p| stem.starts_with(p));
    if starts(&["d3d8", "d3d9", "d3d10", "d3d11", "d3d12", "dxgi", "wined3d", "winevulkan", "vulkan-1", "opengl32", "nvapi", "atidxx", "nvwgf"]) {
        "the graphics layer. Update the graphics driver, then try another DXVK / vkd3d-proton version or Wine's own \
         Direct3D (Graphics layers in the scan result, or: drip graphics <program.exe>)"
            .into()
    } else if starts(&["coreclr", "clr", "mscorwks", "mscoreei", "mono", "libmono", "hostfxr", "hostpolicy"]) {
        "the .NET runtime. Wine Mono does not run every .NET program; the real .NET Framework (drip fix -c dotnet48) \
         may help if this prefix uses Wine Mono"
            .into()
    } else if starts(&["mfplat", "mfreadwrite", "mfmediaengine", "winegstreamer", "quartz", "wmvcore", "wmvdecod", "msmpeg2vdec", "qedit", "bink"]) {
        "video playback. If it crashes at an intro or cutscene, install the GStreamer plugins (drip check shows the \
         packages) or try GE-Proton, which brings its own"
            .into()
    } else if starts(&["xaudio2", "x3daudio", "xactengine", "xapofx", "dsound", "mmdevapi", "winepulse", "winealsa", "openal32", "soft_oal", "fmod"]) {
        "sound. Check that the sound device works outside Wine; for old games xact or openal in this prefix may help".into()
    } else if starts(&["physx"]) {
        "NVIDIA PhysX. Installing it in the prefix may help (drip fix -c physx)".into()
    } else if starts(&["gameoverlayrenderer", "discordhook", "discord_hook", "rtsshooks", "graphics-hook", "reshade"]) {
        "an overlay or injected tool, not the game itself. Turn the overlay off and try again".into()
    } else if starts(&["easyanticheat", "beclient", "eossdk", "steam_api", "steamclient", "ubiorbitapi", "uplay"]) {
        "a store or anti-cheat component. Start the program through its own store client; anti-cheat must be allowed \
         on Linux by the game's developer"
            .into()
    } else if let Some(c) = crate::rules::component_for_dll(&lower) {
        if m.builtin {
            format!(
                "Wine's own copy of {lower}. If the crash repeats, the original Microsoft files may help: {} (drip fix -c {})",
                c.name, c.id
            )
        } else {
            format!("a runtime file ({}). The program most likely passed it bad data: a program bug or a damaged file", c.name)
        }
    } else if m.in_windows() || m.builtin {
        "a Wine system file. The cause is often elsewhere; a newer Wine/Proton is the first thing to try".into()
    } else if lower.ends_with(".exe") {
        "the program's own code. Look for earlier errors in this run; otherwise verify the game's files, remove mods \
         and try a newer Wine/Proton"
            .into()
    } else {
        "a file that belongs to the program (or a mod). Verify the game's files, and remove it if a mod added it".into()
    }
}

/// Yaygın istisna kodları
fn code_text(code: u32) -> Option<&'static str> {
    Some(match code {
        0xe06d7363 => "an unhandled C++ error",
        0xe0434352 | 0xe0434f4d => "an unhandled .NET error",
        0xc06d007e => "a DLL it loads on demand was not found",
        0xc06d007f => "a function it loads on demand was not found in the DLL",
        0xc0000135 => "a DLL was not found",
        0xc0000139 => "a function was not found in a DLL",
        0xc0000409 => "the program stopped itself after detecting memory corruption",
        0xc0000374 => "heap memory corruption",
        0x80000003 => "a breakpoint: the program stopped itself on an internal check",
        _ => return None,
    })
}

pub fn explain(c: &Crash, modules: &[Module]) -> String {
    let m = module_at(modules, c.address, c.is_64);
    let who = m.map(|m| format!(" in {}", m.name())).unwrap_or_default();
    let mut out = format!("the program crashed{who}: {}", c.what);
    let code = RE_CODE.captures(&c.what).and_then(|x| u32::from_str_radix(&x[1], 16).ok());
    if let Some(t) = code.and_then(code_text) {
        out.push_str(&format!(" — {t}"));
    }
    let access = RE_ACCESS.captures(&c.what);
    if access.as_ref().and_then(|a| u64::from_str_radix(&a[2], 16).ok()).is_some_and(|a| a < 0x10000) {
        out.push_str(" (it used something that was never created or failed to load)");
    }
    out.push_str(". ");
    // Yazılım istisnaları daima kernelbase'den (RaiseException) fırlatılır: dosya adı bir şey söylemez
    let raised = code.is_some() && m.is_some_and(|m| m.in_windows());
    match m {
        _ if raised => out.push_str("The program raised this error itself; the error dialogs and earlier findings of this run say more than the file name"),
        Some(m) => out.push_str(&format!("{} is part of {}", m.name(), advice(m))),
        None if modules.is_empty() => {
            out.push_str("Run it again with DRIP's own WINEDEBUG (leave WINEDEBUG unset) to see which file it crashed in")
        }
        None => out.push_str("The address is outside every loaded file: the program jumped to code that does not exist, often after an earlier error"),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOAD: &str = concat!(
        "0024:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\system32\\\\ntdll.dll\" at 0000000170000000: builtin\n",
        "0024:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\system32\\\\services.exe\" at 0000000140000000: builtin\n",
        "0110:trace:loaddll:build_module Loaded L\"Z:\\\\games\\\\demo\\\\demo.exe\" at 0000000140000000: native\n",
        "0114:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\system32\\\\explorer.exe\" at 0000000140000000: builtin\n",
        "0110:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\system32\\\\d3d11.dll\" at 00006FFFF0000000: native\n",
        "0200:trace:loaddll:build_module Loaded L\"C:\\\\windows\\\\syswow64\\\\msvcp140.dll\" at 7B600000: builtin\n",
    );

    fn mods(text: &str) -> Vec<Module> {
        let mut v = Vec::new();
        for l in text.lines() {
            assert!(feed(&mut v, l), "{l}");
        }
        v
    }

    fn why(line: &str) -> String {
        explain(&parse(line).unwrap(), &mods(LOAD))
    }

    #[test]
    fn finds_the_module() {
        // aynı adrese yüklenen Wine hizmetleri değil, programın kendisi
        let t = why("wine: Unhandled page fault on read access to 0000000000000000 at address 0000000140001450 (thread 0110), starting debugger...");
        assert!(t.contains("in demo.exe") && t.contains("own code") && t.contains("never created"), "{t}");
        let t = why("wine: Unhandled page fault on write access to 00007F0000000000 at address 00006FFFF0012345 (thread 0110), starting debugger...");
        assert!(t.contains("in d3d11.dll") && t.contains("graphics layer") && !t.contains("never created"), "{t}");
        // 32-bit süreç: 64-bit modüllerle karışmaz
        let t = why("wine: Unhandled page fault on read access to 0A000000 at address 7B601000 (thread 0200), starting debugger...");
        assert!(t.contains("vcrun2022") && t.contains("Wine's own copy"), "{t}");
        // hiçbir modülün içinde değil
        let t = why("wine: Unhandled page fault on execute access to 0000000000000000 at address 0000000000000000 (thread 0110), starting debugger...");
        assert!(t.contains("outside every loaded file"), "{t}");
    }

    #[test]
    fn exception_codes_and_unload() {
        let t = why("wine: Unhandled exception 0xe06d7363 in thread 110 at address 0000000170012345 (thread 0110), starting debugger...");
        assert!(t.contains("C++ error") && t.contains("raised this error itself"), "{t}");
        let mut v = mods(LOAD);
        assert!(feed(&mut v, "0110:trace:loaddll:free_modref Unloaded module L\"C:\\\\windows\\\\system32\\\\d3d11.dll\" : native"));
        assert!(module_at(&v, 0x6FFF_F001_2345, true).is_none());
        assert!(!feed(&mut v, "0024:err:module:import_dll x"));
        assert!(parse("wine: Read access denied for device").is_none());
        let c = parse("wine: Unhandled page fault on read access to 0000000000000000 at address 0000000140001450 (thread 0110)").unwrap();
        assert!(explain(&c, &[]).contains("WINEDEBUG"));
    }
}
