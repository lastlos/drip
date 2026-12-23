//! Linux tarafı: Wine'ın kullandığı sistem kütüphaneleri ve dağıtıma göre paket adları.
//! DRIP bunları kurmaz (root gerekir); yalnızca eksik olanı ve hangi paketin kurulacağını söyler.
//!
//! Wine 9.0 kaynağındaki `ERR_(winediag)` mesajları (log.rs bunları yakalar):
//!   "GStreamer doesn't support H.264 decoding, please install appropriate plugins" (WMA/WMV/MPEG-1/video conversion/
//!   audio resampling), "ntlm_auth was not found. Make sure that ntlm_auth >= 3.0.25 is in your path.",
//!   "failed to load libgnutls, no support for encryption" / "… pfx import/export", "Failed to load Vulkan.",
//!   "Failed to load Vulkan library.", "Too many open files, ulimit -n probably needs to be increased",
//!   "No software synthesizer midi port found, Midi sound output probably won't work.",
//!   "Reading from %s requires libv4l2", "No ODBC drivers could be found.",
//!   "Application tried to create a window, but no driver could be loaded.",
//!   "If this function is called, it is likely the result of a broken .NET installation",
//!   "getaddrinfo() returned EBUSY. You may be missing a libnss plugin",
//!   "Failed to create module for %s, 16-bit LDT support may be missing."

use std::fs;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Debian,
    Arch,
    Fedora,
    Suse,
    Other,
}

/// /etc/os-release → (aile, görünen ad)
pub fn distro() -> (Family, String) {
    let text = fs::read_to_string("/etc/os-release").unwrap_or_default();
    parse_os_release(&text)
}

pub fn parse_os_release(text: &str) -> (Family, String) {
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_default()
    };
    let ids = format!("{} {}", get("ID"), get("ID_LIKE")).to_ascii_lowercase();
    let has = |w: &str| ids.split_whitespace().any(|x| x == w);
    let family = if has("debian") || has("ubuntu") {
        Family::Debian
    } else if has("arch") {
        Family::Arch
    } else if has("fedora") || has("rhel") {
        Family::Fedora
    } else if has("suse") || has("opensuse") || ids.contains("opensuse") {
        Family::Suse
    } else {
        Family::Other
    };
    let name = Some(get("PRETTY_NAME")).filter(|s| !s.is_empty()).unwrap_or_else(|| get("ID"));
    (family, name)
}

/// Sistemde eksik olabilecek parçalar
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    GStreamer,
    NtlmAuth,
    GnuTls,
    Vulkan,
    Vulkan32,
    Midi,
    V4l,
}

/// Bu dağıtımda kurulacak paket(ler)
pub fn packages(need: Need, family: Family) -> &'static str {
    use Family::*;
    use Need::*;
    match (need, family) {
        (GStreamer, Debian) => {
            "gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav (add the :i386 ones for 32-bit programs)"
        }
        (GStreamer, Arch) => "gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav (lib32-gst-plugins-good/base for 32-bit programs)",
        (GStreamer, Fedora) => "gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-ugly-free gstreamer1-plugin-libav",
        (GStreamer, Suse) => "gstreamer-plugins-good gstreamer-plugins-bad gstreamer-plugins-ugly gstreamer-plugins-libav",
        (GStreamer, Other) => "the GStreamer good/bad/ugly and libav plugins (32-bit ones too for 32-bit programs)",
        (NtlmAuth, Debian) => "winbind",
        (NtlmAuth, Arch) => "samba",
        (NtlmAuth, Fedora) => "samba-winbind-clients",
        (NtlmAuth, Suse) => "samba-winbind",
        (NtlmAuth, Other) => "Samba's winbind (it provides ntlm_auth)",
        (GnuTls, Debian) => "libgnutls30 libgnutls30:i386",
        (GnuTls, Arch) => "gnutls lib32-gnutls",
        (GnuTls, Fedora) => "gnutls gnutls.i686",
        (GnuTls, Suse) => "libgnutls30 libgnutls30-32bit",
        (GnuTls, Other) => "GnuTLS (64-bit and 32-bit)",
        (Vulkan, Debian) => "libvulkan1 and the Vulkan driver (mesa-vulkan-drivers for AMD/Intel, the NVIDIA driver for NVIDIA)",
        (Vulkan, Arch) => "vulkan-icd-loader and vulkan-radeon / vulkan-intel / nvidia-utils",
        (Vulkan, Fedora) => "vulkan-loader and mesa-vulkan-drivers (NVIDIA: the RPM Fusion driver)",
        (Vulkan, _) => "the Vulkan loader and your graphics card's Vulkan driver",
        (Vulkan32, Debian) => "libvulkan1:i386 and mesa-vulkan-drivers:i386 (AMD/Intel) or libnvidia-gl-<version>:i386 (NVIDIA)",
        (Vulkan32, Arch) => "lib32-vulkan-icd-loader and lib32-vulkan-radeon / lib32-vulkan-intel / lib32-nvidia-utils",
        (Vulkan32, Fedora) => "vulkan-loader.i686 and mesa-vulkan-drivers.i686 (NVIDIA: xorg-x11-drv-nvidia-libs.i686)",
        (Vulkan32, _) => "the 32-bit Vulkan loader and 32-bit Vulkan driver",
        (Midi, Debian) => "fluidsynth and fluid-soundfont-gm (or timidity)",
        (Midi, Arch) => "fluidsynth and soundfont-fluid (or timidity++)",
        (Midi, _) => "a software MIDI synthesizer such as FluidSynth with a General MIDI soundfont",
        (V4l, Debian) => "libv4l-0 (libv4l-0:i386 for 32-bit programs)",
        (V4l, Arch) => "v4l-utils (lib32-v4l-utils for 32-bit programs)",
        (V4l, Fedora) => "libv4l",
        (V4l, _) => "libv4l",
    }
}

/// "… install <paketler>" metni (dağıtım adıyla)
pub fn install_hint(need: Need) -> String {
    let (family, name) = distro();
    let pkgs = packages(need, family);
    if family == Family::Other {
        format!("install {pkgs}")
    } else {
        format!("on {name} install: {pkgs}")
    }
}

/// `ldconfig -p` çıktısı (bir kez okunur)
fn ldconfig() -> &'static str {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        ["ldconfig", "/sbin/ldconfig", "/usr/sbin/ldconfig"]
            .iter()
            .find_map(|c| Command::new(c).arg("-p").output().ok().filter(|o| o.status.success()))
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    })
}

/// Kütüphane sistemde var mı? None: ldconfig okunamadı (bilinmiyor).
pub fn has_library(soname: &str, is_64: bool) -> Option<bool> {
    let text = ldconfig();
    if text.is_empty() {
        return None;
    }
    Some(lib_in_ldconfig(text, soname, is_64))
}

pub fn lib_in_ldconfig(text: &str, soname: &str, is_64: bool) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        let Some((name, rest)) = l.split_once(' ') else { return false };
        if name != soname {
            return false;
        }
        // "(libc6,x86-64)" 64-bit; "(libc6)" 32-bit x86. Diğer mimarileri (aarch64 …) sayma.
        let tag = rest.split(')').next().unwrap_or_default();
        if is_64 { tag.contains("x86-64") } else { tag.trim() == "(libc6" }
    })
}

pub fn which(cmd: &str) -> bool {
    crate::wineinst::which(cmd).is_some()
}

/// Sistem kontrolü sonucu: eksik parça ve açıklaması
#[derive(Debug, Clone)]
pub struct HostIssue {
    pub need: Need,
    pub text: String,
}

/// Wine'ın sistemden aldığı ve sık eksik kalan parçalar. Proton/Steam kendi çalışma ortamını getirdiği
/// için onun prefix'lerinde çağrılmamalı.
pub fn check(prefix_is_64: bool) -> Vec<HostIssue> {
    let mut out = Vec::new();
    let mut lib = |soname: &str, need: Need, what: &str| {
        for is_64 in [true, false] {
            // 64-bit prefix 32-bit programları da çalıştırır; 32-bit prefix 64-bit kütüphaneye ihtiyaç duymaz
            if is_64 && !prefix_is_64 {
                continue;
            }
            if has_library(soname, is_64) == Some(false) {
                let bits = if is_64 { "64-bit" } else { "32-bit" };
                let n = if is_64 || need != Need::Vulkan { need } else { Need::Vulkan32 };
                out.push(HostIssue { need: n, text: format!("{bits} {what} is missing ({soname}): {}", install_hint(n)) });
            }
        }
    };
    lib("libgnutls.so.30", Need::GnuTls, "GnuTLS (Wine uses it for HTTPS and encryption)");
    lib("libvulkan.so.1", Need::Vulkan, "Vulkan loader (needed by DXVK, vkd3d-proton and Wine's Direct3D 12)");
    if !which("ntlm_auth") {
        out.push(HostIssue {
            need: Need::NtlmAuth,
            text: format!(
                "ntlm_auth is not installed; programs that sign in with Windows (NTLM) authentication, some launchers \
                 and installers fail without it: {}",
                install_hint(Need::NtlmAuth)
            ),
        });
    }
    if which("gst-inspect-1.0") {
        let has_libav = Command::new("gst-inspect-1.0").arg("libav").output().is_ok_and(|o| o.status.success());
        if !has_libav {
            out.push(HostIssue {
                need: Need::GStreamer,
                text: format!(
                    "GStreamer's libav plugin is missing; in-game videos (H.264, WMV) may stay black or crash: {}",
                    install_hint(Need::GStreamer)
                ),
            });
        }
    } else if has_library("libgstreamer-1.0.so.0", true) == Some(false) {
        out.push(HostIssue {
            need: Need::GStreamer,
            text: format!("GStreamer is not installed; in-game videos will not play: {}", install_hint(Need::GStreamer)),
        });
    }
    out
}

/// Dağıtımların bugünkü varsayılanı (Ubuntu 24.04, Fedora 39, Arch); çekirdeğin kendi varsayılanı 65530
const MAP_COUNT_WANTED: u64 = 1048576;

/// Bazı büyük oyunlar çekirdeğin bellek eşleme sınırına takılıp çöker
pub fn map_count_issue() -> Option<String> {
    map_count_text(fs::read_to_string("/proc/sys/vm/max_map_count").ok()?.trim().parse().ok()?)
}

fn map_count_text(n: u64) -> Option<String> {
    (n < MAP_COUNT_WANTED).then(|| {
        format!(
            "the kernel limit vm.max_map_count is {n}; some large games crash while loading below {MAP_COUNT_WANTED}. \
             Raise it: sudo sysctl -w vm.max_map_count={MAP_COUNT_WANTED} (to keep it, put \
             vm.max_map_count={MAP_COUNT_WANTED} in /etc/sysctl.d/99-games.conf)"
        )
    })
}

/// Sistem bilgisi (hata raporu için)
pub fn kernel() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn cpu_model() -> String {
    fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_default()
}

pub fn memory_gb() -> Option<f64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let kb: f64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.split_whitespace().next()?.parse().ok()?;
    Some(kb / 1024.0 / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_families() {
        assert_eq!(parse_os_release("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nPRETTY_NAME=\"Linux Mint 22.3\"\n"), (Family::Debian, "Linux Mint 22.3".into()));
        assert_eq!(parse_os_release("ID=cachyos\nID_LIKE=arch\n").0, Family::Arch);
        assert_eq!(parse_os_release("ID=nobara\nID_LIKE=\"rhel centos fedora\"\n").0, Family::Fedora);
        assert_eq!(parse_os_release("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n").0, Family::Suse);
        assert_eq!(parse_os_release("ID=gentoo\n").0, Family::Other);
    }

    #[test]
    fn map_count() {
        assert!(map_count_text(65530).unwrap().contains("65530"));
        assert!(map_count_text(1048576).is_none() && map_count_text(2147483642).is_none());
    }

    #[test]
    fn ldconfig_arch_tags() {
        let t = "\tlibvulkan.so.1 (libc6,x86-64) => /lib/x86_64-linux-gnu/libvulkan.so.1\n\tlibgnutls.so.30 (libc6) => /lib/i386-linux-gnu/libgnutls.so.30\n\tlibvulkan.so.1 (libc6,AArch64) => /x\n";
        assert!(lib_in_ldconfig(t, "libvulkan.so.1", true));
        assert!(!lib_in_ldconfig(t, "libvulkan.so.1", false));
        assert!(lib_in_ldconfig(t, "libgnutls.so.30", false));
        assert!(!lib_in_ldconfig(t, "libgnutls.so.30", true));
    }
}
