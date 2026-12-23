//! Bileşen tablosu: hangi eksik DLL / log belirtisi hangi runtime'a işaret eder
//! ve o runtime nasıl kurulur.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installer {
    /// winetricks / protontricks verb'ü
    Winetricks(&'static str),
    /// winetricks'te olmayan, depfinder'ın kendi tarifiyle kurulacak bileşen
    Custom,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Component {
    pub id: &'static str,
    pub name: &'static str,
    pub installer: Installer,
}

impl Component {
    pub fn install_hint(&self) -> String {
        match self.installer {
            Installer::Winetricks(verb) => format!("winetricks {verb}"),
            Installer::Custom => match self.id {
                "dll-overrides" | "winver" => "registry setting (drip fix)".to_string(),
                _ => "custom recipe (drip fix)".to_string(),
            },
        }
    }
}

macro_rules! wt {
    ($id:literal, $name:literal) => {
        Component { id: $id, name: $name, installer: Installer::Winetricks($id) }
    };
}

pub static COMPONENTS: &[Component] = &[
    wt!("vcrun2003", "Visual C++ 2003"),
    wt!("vcrun2005", "Visual C++ 2005"),
    wt!("vcrun2008", "Visual C++ 2008"),
    wt!("vcrun2010", "Visual C++ 2010"),
    wt!("vcrun2012", "Visual C++ 2012"),
    wt!("vcrun2013", "Visual C++ 2013"),
    wt!("vcrun2022", "Visual C++ 2015-2022"),
    wt!("mfc42", "MFC 4.2"),
    wt!("vb5run", "Visual Basic 5 runtime"),
    wt!("vb6run", "Visual Basic 6 runtime"),
    wt!("d3dx9", "DirectX 9"),
    wt!("d3dx10", "DirectX 10"),
    wt!("d3dx11_43", "DirectX 11"),
    wt!("d3dcompiler_43", "D3DCompiler 43"),
    wt!("d3dcompiler_47", "D3DCompiler 47"),
    wt!("xinput", "XInput"),
    wt!("xact", "XACT / XAudio2"),
    wt!("physx", "NVIDIA PhysX"),
    wt!("openal", "OpenAL"),
    wt!("msxml4", "MS XML 4"),
    wt!("dotnet35", ".NET Framework 3.5"),
    wt!("dotnet48", ".NET Framework 4.8"),
    wt!("dotnetcore3", ".NET Core 3 runtime"),
    wt!("dotnetcoredesktop3", ".NET Core 3 Desktop runtime"),
    wt!("dotnet6", ".NET 6 runtime"),
    wt!("dotnetdesktop6", ".NET 6 Desktop runtime"),
    wt!("dotnet7", ".NET 7 runtime"),
    wt!("dotnetdesktop7", ".NET 7 Desktop runtime"),
    wt!("dotnet8", ".NET 8 runtime"),
    wt!("dotnetdesktop8", ".NET 8 Desktop runtime"),
    wt!("dotnet9", ".NET 9 runtime"),
    wt!("dotnetdesktop9", ".NET 9 Desktop runtime"),
    wt!("xna31", "XNA Framework 3.1"),
    wt!("xna40", "XNA Framework 4.0"),
    wt!("vcrun6", "Visual C++ 6 runtime"),
    wt!("mfc40", "MFC 4.0"),
    wt!("mfc70", "MFC 7.0"),
    wt!("msvcirt", "MS old iostream runtime (msvcirt)"),
    wt!("d3dcompiler_42", "D3DCompiler 42"),
    wt!("d3dcompiler_46", "D3DCompiler 46"),
    wt!("d3drm", "Direct3D Retained Mode"),
    wt!("d3dxof", "DirectX .x file loader"),
    wt!("gdiplus", "GDI+"),
    wt!("msxml3", "MS XML 3"),
    wt!("msxml6", "MS XML 6"),
    wt!("riched20", "Rich Edit 2.0"),
    wt!("msls31", "Line Services (msls31)"),
    wt!("quartz", "DirectShow (quartz)"),
    wt!("devenum", "DirectShow device enumerator"),
    wt!("amstream", "DirectShow streaming (amstream)"),
    wt!("qedit", "DirectShow editing (qedit)"),
    wt!("mf", "Media Foundation"),
    wt!("l3codecx", "MPEG Layer-3 audio codec"),
    wt!("directmusic", "DirectMusic"),
    wt!("directplay", "DirectPlay"),
    wt!("jet40", "Jet 4.0 database engine"),
    wt!("comctl32ocx", "VB6 common controls (mscomctl.ocx)"),
    wt!("comdlg32ocx", "VB6 common dialogs (comdlg32.ocx)"),
    wt!("richtx32", "VB6 rich text control (richtx32.ocx)"),
    wt!("tabctl32", "VB6 tab control (tabctl32.ocx)"),
    wt!("msflxgrd", "VB6 FlexGrid (msflxgrd.ocx)"),
    wt!("mshflxgd", "VB6 Hierarchical FlexGrid (mshflxgd.ocx)"),
    wt!("msmask", "VB6 masked edit (msmask32.ocx)"),
    wt!("corefonts", "Microsoft core fonts (Arial, Times New Roman …)"),
    wt!("cjkfonts", "Chinese, Japanese and Korean fonts"),
    Component { id: "wine-mono", name: "Wine Mono (.NET)", installer: Installer::Custom },
    Component { id: "wine-gecko", name: "Wine Gecko (HTML engine)", installer: Installer::Custom },
    Component { id: "webview2", name: "Microsoft Edge WebView2", installer: Installer::Custom },
    // Paket değil, prefix ayarı onarımı (registry); yedekle geri alınır
    Component { id: "dll-overrides", name: "DLL overrides", installer: Installer::Custom },
    Component { id: "winver", name: "Windows version for this program", installer: Installer::Custom },
    Component { id: "dxvk", name: "DXVK (Direct3D 8-11 on Vulkan)", installer: Installer::Custom },
    Component { id: "vkd3d-proton", name: "vkd3d-proton (Direct3D 12 on Vulkan)", installer: Installer::Custom },
    Component { id: "dxvk-conf", name: "DXVK settings (dxvk.conf)", installer: Installer::Custom },
    Component { id: "edgeupdate-off", name: "Turn off the EdgeUpdate services", installer: Installer::Custom },
];

pub fn find_component(id: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.id == id)
}

/// .NET (Core) paylaşılan çerçevesi + ana sürüm → winetricks bileşeni (yoksa None).
/// Microsoft.NETCore.App → dotnetN, Microsoft.WindowsDesktop.App → dotnetdesktopN (3 için dotnetcore*3).
pub fn dotnet_framework_component(framework: &str, major: u32) -> Option<&'static Component> {
    let id = match (framework, major) {
        ("Microsoft.NETCore.App", 3) => "dotnetcore3".to_string(),
        ("Microsoft.WindowsDesktop.App", 3) => "dotnetcoredesktop3".to_string(),
        ("Microsoft.NETCore.App", m) => format!("dotnet{m}"),
        ("Microsoft.WindowsDesktop.App", m) => format!("dotnetdesktop{m}"),
        _ => return None,
    };
    find_component(&id)
}

pub fn component(id: &str) -> &'static Component {
    COMPONENTS
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("not in the component table: {id}"))
}

/// Tam ad eşleşmesi (uzantısız, küçük harf) → bileşen id
static DLL_EXACT: &[(&str, &str)] = &[
    ("msvcr71", "vcrun2003"),
    ("msvcp71", "vcrun2003"),
    ("mfc71", "vcrun2003"),
    ("msvcr80", "vcrun2005"),
    ("msvcp80", "vcrun2005"),
    ("mfc80", "vcrun2005"),
    ("atl80", "vcrun2005"),
    ("msvcr90", "vcrun2008"),
    ("msvcp90", "vcrun2008"),
    ("mfc90", "vcrun2008"),
    ("atl90", "vcrun2008"),
    ("msvcr100", "vcrun2010"),
    ("msvcp100", "vcrun2010"),
    ("mfc100", "vcrun2010"),
    ("mfc100u", "vcrun2010"),
    ("atl100", "vcrun2010"),
    ("vcomp100", "vcrun2010"),
    ("msvcr110", "vcrun2012"),
    ("msvcp110", "vcrun2012"),
    ("mfc110", "vcrun2012"),
    ("mfc110u", "vcrun2012"),
    ("vcomp110", "vcrun2012"),
    ("msvcr120", "vcrun2013"),
    ("msvcp120", "vcrun2013"),
    ("mfc120", "vcrun2013"),
    ("mfc120u", "vcrun2013"),
    ("vcomp120", "vcrun2013"),
    ("vcruntime140", "vcrun2022"),
    ("vcruntime140_1", "vcrun2022"),
    ("msvcp140", "vcrun2022"),
    ("msvcp140_1", "vcrun2022"),
    ("msvcp140_2", "vcrun2022"),
    ("msvcp140_atomic_wait", "vcrun2022"),
    ("msvcp140_codecvt_ids", "vcrun2022"),
    ("mfc140", "vcrun2022"),
    ("mfc140u", "vcrun2022"),
    ("vcomp140", "vcrun2022"),
    ("concrt140", "vcrun2022"),
    ("vccorlib140", "vcrun2022"),
    ("ucrtbase", "vcrun2022"),
    ("mfc42", "mfc42"),
    ("mfc42u", "mfc42"),
    ("msvbvm50", "vb5run"),
    ("msvbvm60", "vb6run"),
    ("d3dx11_42", "d3dx11_43"),
    ("d3dx11_43", "d3dx11_43"),
    ("d3dcompiler_43", "d3dcompiler_43"),
    ("d3dcompiler_47", "d3dcompiler_47"),
    ("xinput9_1_0", "xinput"),
    ("physxloader", "physx"),
    ("physxcore", "physx"),
    ("physxcooking", "physx"),
    ("physxextensions", "physx"),
    ("openal32", "openal"),
    ("msxml4", "msxml4"),
    ("embeddedbrowserwebview", "webview2"),
    ("msvcp60", "vcrun6"),
    ("mfc40", "mfc40"),
    ("mfc40u", "mfc40"),
    ("mfc70", "mfc70"),
    ("mfc70u", "mfc70"),
    ("msvcirt", "msvcirt"),
    ("d3dcompiler_42", "d3dcompiler_42"),
    ("d3dcompiler_46", "d3dcompiler_46"),
    ("d3drm", "d3drm"),
    ("d3dxof", "d3dxof"),
    ("gdiplus", "gdiplus"),
    ("msxml3", "msxml3"),
    ("msxml6", "msxml6"),
    ("riched20", "riched20"),
    ("msls31", "msls31"),
    ("quartz", "quartz"),
    ("devenum", "devenum"),
    ("amstream", "amstream"),
    ("qedit", "qedit"),
    ("mf", "mf"),
    ("mfplat", "mf"),
    ("mfreadwrite", "mf"),
    ("mfplay", "mf"),
    ("msmpeg2vdec", "mf"),
    ("l3codecx", "l3codecx"),
    ("dmime", "directmusic"),
    ("dmusic", "directmusic"),
    ("dmusic32", "directmusic"),
    ("dmsynth", "directmusic"),
    ("dmstyle", "directmusic"),
    ("dmband", "directmusic"),
    ("dmloader", "directmusic"),
    ("dmcompos", "directmusic"),
    ("dmscript", "directmusic"),
    ("dswave", "directmusic"),
    ("dplayx", "directplay"),
    ("dpnet", "directplay"),
    ("dpwsockx", "directplay"),
    ("dpnhpast", "directplay"),
    ("msjet40", "jet40"),
    ("msjetoledb40", "jet40"),
    ("msjter40", "jet40"),
    ("msjint40", "jet40"),
    // wine'ın kendi mscoree'si Wine Mono'yu yükler; dosya yoksa (remove_mono sonrası) Mono tarifi geri getirir
    ("mscoree", "wine-mono"),
];

/// ActiveX denetimleri (.ocx) — ad DLL'lerle çakışır (comctl32.dll ≠ comctl32.ocx), ayrı tablo.
/// VB6 programları eksikte "Component 'MSCOMCTL.OCX' … not correctly registered" penceresi açar.
static OCX_EXACT: &[(&str, &str)] = &[
    ("mscomctl", "comctl32ocx"),
    ("comctl32", "comctl32ocx"),
    ("comct332", "comctl32ocx"),
    ("comdlg32", "comdlg32ocx"),
    ("richtx32", "richtx32"),
    ("tabctl32", "tabctl32"),
    ("msflxgrd", "msflxgrd"),
    ("mshflxgd", "mshflxgd"),
    ("msmask32", "msmask"),
];

/// Önek eşleşmesi → bileşen id (sıra önemli: daha özel önek önce)
/// Bir bileşenin kurduğu bilinen DLL'ler (tablodaki karşılıklar; sürüm düşürme koruması için).
pub fn dlls_of(component_id: &str) -> Vec<String> {
    DLL_EXACT
        .iter()
        .filter(|(_, id)| *id == component_id)
        .map(|(n, _)| format!("{n}.dll"))
        .chain(OCX_EXACT.iter().filter(|(_, id)| *id == component_id).map(|(n, _)| format!("{n}.ocx")))
        .collect()
}

static DLL_PREFIX: &[(&str, &str)] = &[
    ("api-ms-win-crt-", "vcrun2022"),
    ("d3dx9_", "d3dx9"),
    ("d3dx10_", "d3dx10"),
    ("xinput1_", "xinput"),
    ("xactengine", "xact"),
    ("x3daudio", "xact"),
    ("xapofx", "xact"),
    ("xaudio2_", "xact"),
];

/// "MSVCR100.dll" → vcrun2010, "MSCOMCTL.OCX" → comctl32ocx. Tabloda yoksa None.
pub fn component_for_dll(dll: &str) -> Option<&'static Component> {
    let lower = dll.to_ascii_lowercase();
    if let Some(stem) = lower.strip_suffix(".ocx") {
        return OCX_EXACT.iter().find(|(n, _)| *n == stem).map(|(_, id)| component(id));
    }
    let stem = lower
        .strip_suffix(".dll")
        .or_else(|| lower.strip_suffix(".drv"))
        .or_else(|| lower.strip_suffix(".ax"))
        .unwrap_or(&lower);
    let id = DLL_EXACT
        .iter()
        .find(|(name, _)| *name == stem)
        .or_else(|| DLL_PREFIX.iter().find(|(p, _)| stem.starts_with(p)))
        .map(|(_, id)| *id)?;
    Some(component(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_entry_points_to_existing_component() {
        for (_, id) in DLL_EXACT.iter().chain(DLL_PREFIX).chain(OCX_EXACT) {
            component(id); // yoksa panic
        }
    }

    #[test]
    fn dll_lookup() {
        assert_eq!(component_for_dll("MSVCR100.dll").unwrap().id, "vcrun2010");
        assert_eq!(component_for_dll("VCRUNTIME140_1.dll").unwrap().id, "vcrun2022");
        assert_eq!(component_for_dll("d3dx9_43.dll").unwrap().id, "d3dx9");
        assert_eq!(
            component_for_dll("api-ms-win-crt-runtime-l1-1-0.dll").unwrap().id,
            "vcrun2022"
        );
        assert_eq!(component_for_dll("XINPUT1_3.dll").unwrap().id, "xinput");
        assert!(component_for_dll("steam_api64.dll").is_none());
        assert_eq!(component_for_dll("MSCOMCTL.OCX").unwrap().id, "comctl32ocx");
        assert!(component_for_dll("comctl32.dll").is_none());
        assert_eq!(component_for_dll("l3codecx.ax").unwrap().id, "l3codecx");
        assert_eq!(component_for_dll("dmime.dll").unwrap().id, "directmusic");
    }

    #[test]
    fn every_winetricks_verb_is_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for c in COMPONENTS {
            assert!(seen.insert(c.id), "duplicate component {}", c.id);
        }
    }
}
