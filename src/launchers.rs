//! Çalışan süreç olmadan bir prefix'in hangi wine ile oluşturulduğunu bulmak.
//!
//! Kurulum her zaman prefix'i oluşturan wine ile yapılmalı (yeni wine eski prefix'i
//! sessizce günceller, Proton prefix'ine sistem wine'ı ile kurulum bozabilir).
//! Kaynaklar, öncelik sırasıyla:
//!   1. Proton `config_info` (prefix'te ya da bir üstünde): 2. satır `<proton>/files/share/fonts/`
//!      → Steam compatdata ve umu (umu-launcher, Faugus ...) prefix'leri
//!   2. Bottles: `<bottle>/bottle.yml` → `Runner:` → `<bottles>/runners/<ad>/bin/wine`
//!   3. Heroic: `config.json` (defaultSettings) ve `GamesConfig/*.json` → winePrefix ↔ wineVersion.bin
//!   4. Lutris: `games/*.yml` → game.prefix ↔ wine.version → `<lutris>/runners/wine/<sürüm>/bin/wine`

use crate::backup::canonical_prefix;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedWine {
    /// Çalıştırılacak wine ikilisi
    pub wine: PathBuf,
    /// İnsan okuyacağı kaynak açıklaması ("Proton config_info: GE-Proton9-20" gibi)
    pub source: String,
}

pub fn wine_for_prefix(prefix: &Path) -> Option<DetectedWine> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    wine_for_prefix_in(prefix, &home)
}

/// `home` test için değiştirilebilir.
pub fn wine_for_prefix_in(prefix: &Path, home: &Path) -> Option<DetectedWine> {
    let prefix = canonical_prefix(prefix);
    from_proton_config_info(&prefix)
        .or_else(|| from_bottles(&prefix, home))
        .or_else(|| from_heroic(&prefix, home))
        .or_else(|| from_lutris(&prefix, home))
}

fn existing(p: PathBuf) -> Option<PathBuf> {
    p.is_file().then_some(p)
}

fn from_proton_config_info(prefix: &Path) -> Option<DetectedWine> {
    let candidates = [Some(prefix.join("config_info")), prefix.parent().map(|p| p.join("config_info"))];
    for f in candidates.into_iter().flatten() {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        let mut lines = text.lines();
        let version = lines.next().unwrap_or("").trim().to_string();
        for l in lines {
            if let Some(i) = l.find("/files/") {
                let root = Path::new(&l[..i]);
                if let Some(wine) = existing(root.join("files/bin/wine")) {
                    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(version.clone());
                    return Some(DetectedWine { wine, source: format!("Proton config_info: {name}") });
                }
            }
        }
    }
    None
}

/// Basit YAML okuma: `anahtar: değer` (tırnaklar atılır). Tam YAML ayrıştırıcıya gerek yok.
fn yaml_value(line: &str, key: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix(key)?.strip_prefix(':')?;
    let v = rest.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    (!v.is_empty()).then_some(v)
}

fn bottles_dirs(home: &Path) -> [PathBuf; 2] {
    [home.join(".local/share/bottles"), home.join(".var/app/com.usebottles.bottles/data/bottles")]
}

fn from_bottles(prefix: &Path, home: &Path) -> Option<DetectedWine> {
    let text = fs::read_to_string(prefix.join("bottle.yml")).ok()?;
    let runner = text.lines().find_map(|l| if l.starts_with("Runner:") { yaml_value(l, "Runner") } else { None })?;
    if runner.starts_with("sys-") {
        let wine = which("wine")?;
        return Some(DetectedWine { wine, source: format!("Bottles: {runner} (system wine)") });
    }
    // Bottle genelde <bottles>/bottles/<ad>; runners kardeş dizinde. Değilse bilinen yerlere bak.
    let mut roots: Vec<PathBuf> = prefix.parent().and_then(Path::parent).map(Path::to_path_buf).into_iter().collect();
    roots.extend(bottles_dirs(home));
    roots.into_iter().find_map(|r| {
        let wine = existing(r.join("runners").join(&runner).join("bin/wine"))?;
        Some(DetectedWine { wine, source: format!("Bottles: {runner}") })
    })
}

fn heroic_dirs(home: &Path) -> [PathBuf; 2] {
    [home.join(".config/heroic"), home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic")]
}

/// Heroic ayar nesnesi: {winePrefix, wineVersion: {bin, type, name}}
fn heroic_match(v: &serde_json::Value, prefix: &Path) -> Option<DetectedWine> {
    let pfx = v.get("winePrefix")?.as_str()?;
    // Heroic Proton için winePrefix'i compatdata gibi verir; asıl prefix <winePrefix>/pfx
    let p = canonical_prefix(Path::new(pfx));
    if p != prefix && canonical_prefix(&p.join("pfx")) != prefix {
        return None;
    }
    let ver = v.get("wineVersion")?;
    let bin = PathBuf::from(ver.get("bin")?.as_str()?);
    let name = ver.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_string();
    let wine = if ver.get("type").and_then(|t| t.as_str()) == Some("proton") {
        // bin = <proton>/proton betiği
        existing(bin.parent()?.join("files/bin/wine"))?
    } else {
        existing(bin)?
    };
    Some(DetectedWine { wine, source: format!("Heroic: {name}") })
}

fn from_heroic(prefix: &Path, home: &Path) -> Option<DetectedWine> {
    for dir in heroic_dirs(home) {
        // Oyuna özel ayar varsayılandan önce gelir.
        if let Ok(rd) = fs::read_dir(dir.join("GamesConfig")) {
            for e in rd.flatten() {
                let Ok(text) = fs::read_to_string(e.path()) else { continue };
                let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                if let Some(obj) = json.as_object()
                    && let Some(d) = obj.values().find_map(|v| heroic_match(v, prefix)) {
                        return Some(d);
                    }
            }
        }
        if let Ok(text) = fs::read_to_string(dir.join("config.json"))
            && let Ok(json) = serde_json::from_str::<serde_json::Value>(&text)
                && let Some(d) = json.get("defaultSettings").and_then(|v| heroic_match(v, prefix)) {
                    return Some(d);
                }
    }
    None
}

fn lutris_dirs(home: &Path) -> Vec<(PathBuf, PathBuf)> {
    // (oyun yml dizini, veri dizini)
    let native = home.join(".local/share/lutris");
    let flat = home.join(".var/app/net.lutris.Lutris/data/lutris");
    vec![
        (native.join("games"), native.clone()),
        (home.join(".config/lutris/games"), native),
        (flat.join("games"), flat.clone()),
        (home.join(".var/app/net.lutris.Lutris/config/lutris/games"), flat),
    ]
}

/// Lutris oyun yml'inden (game.prefix, wine.version)
fn lutris_game(text: &str) -> (Option<String>, Option<String>) {
    let (mut section, mut prefix, mut version) = (String::new(), None, None);
    for l in text.lines() {
        if !l.starts_with(' ') && !l.starts_with('\t') && l.ends_with(':') {
            section = l.trim_end_matches(':').to_string();
            continue;
        }
        match section.as_str() {
            "game" => prefix = prefix.or_else(|| yaml_value(l, "prefix")),
            "wine" => version = version.or_else(|| yaml_value(l, "version")),
            _ => {}
        }
    }
    (prefix, version)
}

fn from_lutris(prefix: &Path, home: &Path) -> Option<DetectedWine> {
    for (games, data) in lutris_dirs(home) {
        let Ok(rd) = fs::read_dir(&games) else { continue };
        for e in rd.flatten() {
            let Ok(text) = fs::read_to_string(e.path()) else { continue };
            let (Some(p), version) = lutris_game(&text) else { continue };
            let p = p.replacen('~', &home.to_string_lossy(), 1);
            if canonical_prefix(Path::new(&p)) != prefix {
                continue;
            }
            let Some(v) = version else {
                // Oyun kendi sürümünü vermiyorsa Lutris'in varsayılanı geçerli; onu bilemiyoruz.
                continue;
            };
            if let Some(wine) = existing(data.join("runners/wine").join(&v).join("bin/wine")) {
                return Some(DetectedWine { wine, source: format!("Lutris: {v}") });
            }
        }
    }
    None
}

/// Exe'yi başlatıcı kayıtlarında arar → prefix (Lutris `games/*.yml`: game.exe → game.prefix). Steam ve "exe prefix içinde" durumları scan.rs'te.
pub fn prefix_for_exe(exe: &Path) -> Option<(PathBuf, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    prefix_for_exe_in(exe, &home)
}

pub fn prefix_for_exe_in(exe: &Path, home: &Path) -> Option<(PathBuf, String)> {
    let exe = canonical_prefix(exe);
    lutris_prefix_for_exe(&exe, home)
}

fn lutris_prefix_for_exe(exe: &Path, home: &Path) -> Option<(PathBuf, String)> {
    for (games, _) in lutris_dirs(home) {
        let Ok(rd) = fs::read_dir(&games) else { continue };
        for e in rd.flatten() {
            let Ok(text) = fs::read_to_string(e.path()) else { continue };
            let mut section = String::new();
            let (mut gexe, mut gpfx) = (None, None);
            for l in text.lines() {
                if !l.starts_with(' ') && l.ends_with(':') {
                    section = l.trim_end_matches(':').to_string();
                } else if section == "game" {
                    gexe = gexe.or_else(|| yaml_value(l, "exe"));
                    gpfx = gpfx.or_else(|| yaml_value(l, "prefix"));
                }
            }
            let (Some(x), Some(p)) = (gexe, gpfx) else { continue };
            let h = home.to_string_lossy();
            let p = PathBuf::from(p.replacen('~', &h, 1));
            // exe yml'de göreli (prefix'e göre) de olabilir
            let x = PathBuf::from(x.replacen('~', &h, 1));
            let x = if x.is_absolute() { x } else { p.join(x) };
            if canonical_prefix(&x) == exe {
                return Some((p, format!("Lutris: {}", e.file_name().to_string_lossy())));
            }
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "").unwrap();
    }

    #[test]
    fn detects_all_launchers() {
        let t = std::env::temp_dir().join(format!("depfinder-launchers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let home = t.join("home");

        // 1. umu tarzı: prefix/pfx -> . , config_info prefix'in içinde
        let proton = t.join("compat/GE-Proton11-16");
        touch(&proton.join("files/bin/wine"));
        let umu = t.join("prefixes/oyun");
        fs::create_dir_all(&umu).unwrap();
        fs::write(umu.join("config_info"), format!("11.0-100\n{}/files/share/fonts/\n", proton.display())).unwrap();
        std::os::unix::fs::symlink(".", umu.join("pfx")).unwrap();
        let d = wine_for_prefix_in(&umu.join("pfx/"), &home).unwrap();
        assert_eq!(d.wine, proton.join("files/bin/wine"));
        assert_eq!(d.source, "Proton config_info: GE-Proton11-16");

        // Steam compatdata: config_info bir üstte
        let cd = t.join("compatdata/123");
        fs::create_dir_all(cd.join("pfx")).unwrap();
        fs::write(cd.join("config_info"), format!("GE-Proton9-20\n{}/files/share/fonts/\n", proton.display())).unwrap();
        assert!(wine_for_prefix_in(&cd.join("pfx"), &home).is_some());

        // 2. Bottles
        let bdata = home.join(".local/share/bottles");
        touch(&bdata.join("runners/soda-7.0-9/bin/wine"));
        let bottle = bdata.join("bottles/Oyunlar");
        fs::create_dir_all(&bottle).unwrap();
        fs::write(bottle.join("bottle.yml"), "Arch: win64\nName: Oyunlar\nRunner: soda-7.0-9\nVersioning: false\n").unwrap();
        assert_eq!(wine_for_prefix_in(&bottle, &home).unwrap().source, "Bottles: soda-7.0-9");

        // 3. Heroic (oyuna özel wine, tür proton)
        let hpfx = t.join("Heroic/Prefixes/Oyun");
        fs::create_dir_all(hpfx.join("pfx")).unwrap();
        let hproton = t.join("heroic-tools/proton/GE-Proton8-26");
        touch(&hproton.join("files/bin/wine"));
        let gc = home.join(".config/heroic/GamesConfig/abc.json");
        fs::create_dir_all(gc.parent().unwrap()).unwrap();
        fs::write(
            &gc,
            serde_json::json!({"abc": {"winePrefix": hpfx, "wineVersion": {"bin": hproton.join("proton"), "name": "Proton - GE-Proton8-26", "type": "proton"}}}).to_string(),
        )
        .unwrap();
        let d = wine_for_prefix_in(&hpfx.join("pfx"), &home).unwrap();
        assert_eq!(d.wine, hproton.join("files/bin/wine"));

        // 4. Lutris
        let ldata = home.join(".local/share/lutris");
        touch(&ldata.join("runners/wine/wine-ge-8-26-x86_64/bin/wine"));
        let lpfx = home.join("Games/oyun");
        fs::create_dir_all(&lpfx).unwrap();
        fs::create_dir_all(ldata.join("games")).unwrap();
        fs::write(
            ldata.join("games/oyun-1.yml"),
            "game:\n  exe: /x/a.exe\n  prefix: ~/Games/oyun\nsystem: {}\nwine:\n  version: wine-ge-8-26-x86_64\n",
        )
        .unwrap();
        assert_eq!(wine_for_prefix_in(&lpfx, &home).unwrap().source, "Lutris: wine-ge-8-26-x86_64");

        // Lutris: exe → prefix
        touch(&lpfx.join("drive_c/x/a.exe"));
        fs::write(ldata.join("games/oyun-1.yml"), "game:\n  exe: drive_c/x/a.exe\n  prefix: ~/Games/oyun\nwine:\n  version: v\n").unwrap();
        assert_eq!(prefix_for_exe_in(&lpfx.join("drive_c/x/a.exe"), &home).unwrap().0, lpfx);

        // Bilinmeyen prefix
        let other = t.join("baska");
        fs::create_dir_all(&other).unwrap();
        assert_eq!(wine_for_prefix_in(&other, &home), None);
        let _ = fs::remove_dir_all(&t);
    }
}
