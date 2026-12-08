//! Bir wine kurulumu hakkında sorular (prefix'ten bağımsız): hangi DLL'lerin builtin'i var,
//! paylaşılan gecko dizinleri nerede.
//!
//! Neden gerekli: Wine, system32'deki bir DLL için varsayılan olarak KENDİ (builtin) kopyasını
//! yükler. winetricks gerçek DLL'i koyup override yazar; override kaybolursa gerçek DLL dosyası
//! yerinde durur ama hiç kullanılmaz. Bunu anlamak için wine'ın o DLL'in builtin'ine sahip
//! olup olmadığını bilmek gerekir.
//!
//! Dizin düzenleri (doğrulandı):
//!   Ubuntu wine 9: /usr/lib/x86_64-linux-gnu/wine/x86_64-windows, /usr/lib/i386-linux-gnu/wine/i386-windows
//!   Proton/GE, upstream: <kök>/lib/wine/{x86_64,i386}-windows (eski wine: lib/wine/*.dll.so)

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WineInstall {
    /// bin/'in bir üstü (ör. /usr, …/GE-Proton11/files)
    pub root: PathBuf,
}

impl WineInstall {
    /// Wine ikilisinden (…/bin/wine) kurulumu bulur.
    pub fn from_wine(wine: &Path) -> Option<WineInstall> {
        let wine = std::fs::canonicalize(wine).unwrap_or_else(|_| wine.to_path_buf());
        let root = wine.parent()?.parent()?.to_path_buf();
        let w = WineInstall { root };
        (!w.windows_dirs(true).is_empty() || !w.windows_dirs(false).is_empty()).then_some(w)
    }

    /// Prefix'i çalıştıran wine: verilen ipucu → başlatıcı kaydı (Proton/Lutris/Bottles/Heroic)
    /// → PATH'teki wine. Bulunamazsa None.
    pub fn for_prefix(prefix: &Path, hint: Option<&Path>) -> Option<WineInstall> {
        hint.and_then(WineInstall::from_wine)
            .or_else(|| crate::launchers::wine_for_prefix(prefix).and_then(|d| WineInstall::from_wine(&d.wine)))
            .or_else(|| which("wine").and_then(|w| WineInstall::from_wine(&w)))
    }

    /// PE builtin DLL dizinleri (64 → x86_64-windows, 32 → i386-windows) ve eski düzen lib/wine.
    fn windows_dirs(&self, is_64: bool) -> Vec<PathBuf> {
        let arch = if is_64 { "x86_64" } else { "i386" };
        let triplet = if is_64 { "x86_64-linux-gnu" } else { "i386-linux-gnu" };
        [
            self.root.join(format!("lib/wine/{arch}-windows")),
            self.root.join(format!("lib64/wine/{arch}-windows")),
            self.root.join(format!("lib32/wine/{arch}-windows")),
            self.root.join(format!("lib/{triplet}/wine/{arch}-windows")),
            self.root.join(if is_64 { "lib64/wine" } else { "lib/wine" }),
        ]
        .into_iter()
        .filter(|d| d.is_dir())
        .collect()
    }

    /// Wine bu DLL'in builtin'ini getiriyor mu? (dll: "d3dx9_43.dll")
    pub fn has_builtin(&self, dll: &str, is_64: bool) -> bool {
        let lower = dll.to_ascii_lowercase();
        self.windows_dirs(is_64).iter().any(|d| d.join(&lower).is_file() || d.join(format!("{lower}.so")).is_file())
    }

    /// Wine'ın gecko'yu önceden açılmış olarak aradığı paylaşılan dizinler.
    pub fn gecko_dirs(&self) -> Vec<PathBuf> {
        let mut v = vec![self.root.join("share/wine/gecko"), self.root.join("share/wine/wine/gecko")];
        // Dağıtım paketleri (wine-gecko) ve /opt/wine
        v.extend(["/usr/share/wine/gecko", "/usr/share/wine/wine/gecko", "/opt/wine/gecko"].map(PathBuf::from));
        v.dedup();
        v.into_iter().filter(|d| d.is_dir()).collect()
    }
}

/// Gecko dizinleri; wine bilinmiyorsa yalnızca sistem dizinleri.
pub fn shared_gecko_dirs(wine: Option<&WineInstall>) -> Vec<PathBuf> {
    match wine {
        Some(w) => w.gecko_dirs(),
        None => ["/usr/share/wine/gecko", "/usr/share/wine/wine/gecko", "/opt/wine/gecko"]
            .map(PathBuf::from)
            .into_iter()
            .filter(|d| d.is_dir())
            .collect(),
    }
}

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_lookup_in_fake_layout() {
        let t = std::env::temp_dir().join(format!("drip-wineinst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("bin")).unwrap();
        std::fs::write(t.join("bin/wine"), b"").unwrap();
        std::fs::create_dir_all(t.join("lib/wine/x86_64-windows")).unwrap();
        std::fs::write(t.join("lib/wine/x86_64-windows/d3dx9_43.dll"), b"").unwrap();
        let w = WineInstall::from_wine(&t.join("bin/wine")).unwrap();
        assert!(w.has_builtin("D3DX9_43.dll", true));
        assert!(!w.has_builtin("d3dx9_43.dll", false));
        assert!(!w.has_builtin("openal32.dll", true));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn system_wine_if_present() {
        let Some(w) = which("wine").and_then(|w| WineInstall::from_wine(&w)) else { return };
        assert!(w.has_builtin("kernel32.dll", true) || w.has_builtin("kernel32.dll", false), "{:?}", w.root);
    }
}
