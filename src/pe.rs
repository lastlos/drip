//! PE (exe/dll) okuyucu — `object` crate'i üzerine ince katman.
//! İhtiyacımız olanlar: bitlik, import edilen DLL'ler ve fonksiyonlar (normal + gecikmeli),
//! export edilen fonksiyon adları, .NET (CLR) başlığı ve runtime sürümü.

use anyhow::{Context, Result, bail};
use object::LittleEndian as LE;
use object::pe::{self, ImageNtHeaders32, ImageNtHeaders64};
use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, Import, PeFile};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ImportedDll {
    /// Küçük harf (örn. "msvcp140.dll")
    pub dll: String,
    /// İsimle import edilen fonksiyonlar (sıralı ile olanlar atlanır)
    pub functions: Vec<String>,
    /// Gecikmeli yükleme: yalnızca çağrılırsa yüklenir, eksikliği kesin sorun değildir
    pub delay: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PeInfo {
    pub is_64: bool,
    pub is_dll: bool,
    pub imports: Vec<ImportedDll>,
    /// .NET derlemesi ise CLR metadata sürümü (örn. "v4.0.30319"); sürüm okunamazsa "?"
    pub clr_version: Option<String>,
    /// Alt sistem sürümü (MajorSubsystemVersion.Minor): programın istediği en eski Windows (6.0 = Vista)
    pub subsystem_version: (u16, u16),
    /// IMAGE_FILE_LARGE_ADDRESS_AWARE: 32-bit programda 2 GB yerine 4 GB adres alanı
    pub large_address_aware: bool,
}

pub fn read(path: &Path) -> Result<PeInfo> {
    let data = std::fs::read(path).with_context(|| format!("could not read: {}", path.display()))?;
    parse(&data)
}

pub fn parse(data: &[u8]) -> Result<PeInfo> {
    if let Ok(f) = PeFile::<ImageNtHeaders64>::parse(data) {
        return info(&f, data, true);
    }
    match PeFile::<ImageNtHeaders32>::parse(data) {
        Ok(f) => info(&f, data, false),
        Err(e) => bail!("not a PE file: {e}"),
    }
}

fn info<Pe: ImageNtHeaders>(f: &PeFile<Pe>, data: &[u8], is_64: bool) -> Result<PeInfo> {
    let chars = f.nt_headers().file_header().characteristics.get(LE);
    let mut imports = Vec::new();

    if let Some(table) = f.import_table()? {
        let mut descs = table.descriptors()?;
        while let Some(d) = descs.next()? {
            let dll = String::from_utf8_lossy(table.name(d.name.get(LE))?).to_ascii_lowercase();
            let first = match d.original_first_thunk.get(LE) {
                0 => d.first_thunk.get(LE),
                n => n,
            };
            let mut functions = Vec::new();
            if let Ok(mut thunks) = table.thunks(first) {
                while let Ok(Some(t)) = thunks.next::<Pe>() {
                    if let Ok(Import::Name(_, name)) = table.import::<Pe>(t) {
                        functions.push(String::from_utf8_lossy(name).into_owned());
                    }
                }
            }
            imports.push(ImportedDll { dll, functions, delay: false });
        }
    }
    if let Some(table) = f.delay_load_import_table()? {
        let mut descs = table.descriptors()?;
        while let Some(d) = descs.next()? {
            let dll =
                String::from_utf8_lossy(table.name(d.dll_name_rva.get(LE))?).to_ascii_lowercase();
            let mut functions = Vec::new();
            if let Ok(mut thunks) = table.thunks(d.import_name_table_rva.get(LE)) {
                while let Ok(Some(t)) = thunks.next::<Pe>() {
                    if let Ok(Import::Name(_, name)) = table.import::<Pe>(t) {
                        functions.push(String::from_utf8_lossy(name).into_owned());
                    }
                }
            }
            imports.push(ImportedDll { dll, functions, delay: true });
        }
    }

    Ok(PeInfo {
        is_64,
        is_dll: (chars & pe::IMAGE_FILE_DLL) != pe::FileFlags(0),
        imports,
        clr_version: clr_version(f, data),
        subsystem_version: {
            let oh = f.nt_headers().optional_header();
            (oh.major_subsystem_version(), oh.minor_subsystem_version())
        },
        large_address_aware: (chars & pe::IMAGE_FILE_LARGE_ADDRESS_AWARE) != pe::FileFlags(0),
    })
}

/// .NET başlığı varsa metadata kökündeki sürüm dizesini döndürür.
fn clr_version<Pe: ImageNtHeaders>(f: &PeFile<Pe>, data: &[u8]) -> Option<String> {
    let dir = f.data_directory(pe::IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR)?;
    let sections = f.section_table();
    let cor = dir.data(data, &sections).ok()?;
    // IMAGE_COR20_HEADER: cb(4) major(2) minor(2) MetaData{rva(4) size(4)}
    let unknown = || Some("?".to_string());
    if cor.len() < 16 {
        return unknown();
    }
    let md_rva = u32::from_le_bytes(cor[8..12].try_into().ok()?);
    let Some(md) = sections.pe_data_at(data, md_rva) else {
        return unknown();
    };
    // Metadata kökü: "BSJB" imza(4) major(2) minor(2) reserved(4) length(4) version[length]
    if md.len() < 16 || &md[0..4] != b"BSJB" {
        return unknown();
    }
    let len = u32::from_le_bytes(md[12..16].try_into().ok()?) as usize;
    let raw = md.get(16..16 + len)?;
    let v = String::from_utf8_lossy(raw).trim_end_matches('\0').to_string();
    Some(if v.is_empty() { "?".into() } else { v })
}

/// DLL'in export ettiği fonksiyon adları.
pub fn export_names(data: &[u8]) -> Result<BTreeSet<String>> {
    fn collect<Pe: ImageNtHeaders>(f: &PeFile<Pe>) -> Result<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        if let Some(t) = f.export_table()? {
            for e in t.exports()? {
                if let Some(n) = e.name {
                    out.insert(String::from_utf8_lossy(n).into_owned());
                }
            }
        }
        Ok(out)
    }
    if let Ok(f) = PeFile::<ImageNtHeaders64>::parse(data) {
        return collect(&f);
    }
    collect(&PeFile::<ImageNtHeaders32>::parse(data)?)
}

/// VS_FIXEDFILEINFO'daki dosya sürümü (a.b.c.d). Kaynak bölümünü ayrıştırmak yerine imzayı arar:
/// 0xFEEF04BD, dwStrucVersion, dwFileVersionMS, dwFileVersionLS.
pub fn file_version(data: &[u8]) -> Option<[u16; 4]> {
    const SIG: [u8; 4] = 0xFEEF04BDu32.to_le_bytes();
    let pos = data.windows(4).position(|w| w == SIG)?;
    let word = |o: usize| data.get(pos + o..pos + o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (ms, ls) = (word(8)?, word(12)?);
    Some([(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16])
}

pub fn file_version_of(path: &Path) -> Option<[u16; 4]> {
    file_version(&std::fs::read(path).ok()?)
}

pub fn version_string(v: [u16; 4]) -> String {
    format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3])
}

/// Wine'ın prefix'e koyduğu kendi DLL'lerinde 0x40'ta bu imzalardan biri bulunur.
pub fn is_wine_builtin(data: &[u8]) -> bool {
    data.get(0x40..0x60).is_some_and(|h| {
        h.starts_with(b"Wine builtin DLL") || h.starts_with(b"Wine placeholder DLL")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTNAME: &str = "/usr/lib/x86_64-linux-gnu/wine/x86_64-windows/hostname.exe";

    #[test]
    fn reads_wine_builtin_exe_if_present() {
        let Ok(data) = std::fs::read(HOSTNAME) else {
            eprintln!("{HOSTNAME} yok, test atlandı");
            return;
        };
        let info = parse(&data).unwrap();
        assert!(info.is_64 && !info.is_dll);
        assert!(info.imports.iter().any(|i| i.dll == "kernel32.dll" && !i.functions.is_empty()));
        assert!(info.clr_version.is_none());
        assert!(is_wine_builtin(&data));
        // hostname.exe'de sürüm kaynağı yok; wine'ın kernel32'si Windows 10 sürümünü taşır
        assert_eq!(file_version(&data), None);
        let k32 = Path::new(HOSTNAME).with_file_name("kernel32.dll");
        if let Some(v) = file_version_of(&k32) {
            assert_eq!(v[0], 10, "{v:?}");
        }
    }

    #[test]
    fn fixed_file_info_signature() {
        let mut d = vec![0u8; 16];
        d.extend_from_slice(&0xFEEF04BDu32.to_le_bytes());
        d.extend_from_slice(&0x0001_0000u32.to_le_bytes());
        d.extend_from_slice(&((14u32 << 16) | 44).to_le_bytes());
        d.extend_from_slice(&((35208u32 << 16) | 2).to_le_bytes());
        assert_eq!(file_version(&d), Some([14, 44, 35208, 2]));
        assert_eq!(file_version(b"yok"), None);
    }

    #[test]
    fn rejects_non_pe() {
        assert!(parse(b"bu bir exe degil").is_err());
    }
}
