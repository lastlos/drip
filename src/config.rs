//! Kullanıcı ayarları: `$XDG_CONFIG_HOME/depfinder/config` (satır başına `anahtar=değer`).
//! CLI ve GUI ortak okur; GUI kurulumu CLI alt süreciyle yaptığı için ayarlar dosyada durmalı.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

pub const DEFAULT_BACKUPS_PER_PREFIX: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Registry yedeklerinin dizini (boş: `$XDG_STATE_HOME/depfinder/yedekler`)
    pub backup_dir: Option<PathBuf>,
    /// Prefix başına saklanacak yedek sayısı
    pub backups_per_prefix: usize,
    /// İndirilen kurucuların önbelleği (boş: `$XDG_CACHE_HOME/depfinder/downloads`)
    pub download_dir: Option<PathBuf>,
    /// GUI: yeni açılan Windows programlarını otomatik tara
    pub auto_scan: bool,
    /// GUI: günde bir kez yeni DRIP sürümü var mı bak (update.rs)
    pub check_updates: bool,
    /// GUI: koyu tema (varsayılan açık/bej)
    pub dark_theme: bool,
    /// GUI dili: auto (LANG'den) | en | tr | ru
    pub language: String,
}

/// GUI'nin desteklediği diller (`language` ayarının geçerli değerleri)
pub const LANGUAGES: &[&str] = &["auto", "en", "tr", "ru"];

impl Default for Config {
    fn default() -> Self {
        Config { backup_dir: None, backups_per_prefix: DEFAULT_BACKUPS_PER_PREFIX, download_dir: None, auto_scan: true, check_updates: true, dark_theme: false, language: "auto".into() }
    }
}

/// (anahtar, açıklama) — `drip config` listesi ve hata mesajları için
pub const KEYS: &[(&str, &str)] = &[
    ("backup_dir", "where registry backups are stored (empty = default)"),
    ("backups_per_prefix", "how many backups to keep per prefix (1-100)"),
    ("download_dir", "cache for downloaded installers (empty = default)"),
    ("auto_scan", "GUI: scan newly started Windows programs automatically (true/false)"),
    ("check_updates", "GUI: ask GitHub once a day whether a new DRIP version is out (true/false)"),
    ("dark_theme", "GUI: use the dark theme (true/false)"),
    ("language", "GUI: interface language (auto, en, tr, ru)"),
];

pub fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
    Some(base.join("depfinder/config"))
}

/// `~/x` → `$HOME/x`
fn expand(v: &str) -> PathBuf {
    match (v.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(h)) => Path::new(&h).join(rest),
        _ => PathBuf::from(v),
    }
}

fn parse_bool(key: &str, value: &str) -> Result<bool> {
    Ok(match value {
        "true" | "yes" | "1" | "on" => true,
        "false" | "no" | "0" | "off" => false,
        _ => bail!("{key} must be true or false"),
    })
}

impl Config {
    pub fn load() -> Config {
        config_path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Config {
        let mut c = Config::default();
        let Ok(text) = std::fs::read_to_string(path) else { return c };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                // Bozuk satır ayarların tamamını düşürmesin: yalnızca o satır yok sayılır.
                let _ = c.set(k.trim(), v.trim());
            }
        }
        c
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        Some(match key {
            "backup_dir" => path(&self.backup_dir),
            "backups_per_prefix" => self.backups_per_prefix.to_string(),
            "download_dir" => path(&self.download_dir),
            "auto_scan" => self.auto_scan.to_string(),
            "check_updates" => self.check_updates.to_string(),
            "dark_theme" => self.dark_theme.to_string(),
            "language" => self.language.clone(),
            _ => return None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let path = |v: &str| (!v.is_empty()).then(|| expand(v));
        match key {
            "backup_dir" => self.backup_dir = path(value),
            "download_dir" => self.download_dir = path(value),
            "backups_per_prefix" => {
                let n: usize = value.parse().with_context(|| format!("'{value}' is not a number"))?;
                if !(1..=100).contains(&n) {
                    bail!("backups_per_prefix must be between 1 and 100");
                }
                self.backups_per_prefix = n;
            }
            "auto_scan" => self.auto_scan = parse_bool(key, value)?,
            "check_updates" => self.check_updates = parse_bool(key, value)?,
            "dark_theme" => self.dark_theme = parse_bool(key, value)?,
            "language" => {
                if !LANGUAGES.contains(&value) {
                    bail!("language must be one of: {}", LANGUAGES.join(", "));
                }
                self.language = value.to_string();
            }
            _ => {
                let keys: Vec<&str> = KEYS.iter().map(|k| k.0).collect();
                bail!("unknown setting '{key}' (known: {})", keys.join(", "));
            }
        }
        Ok(())
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = config_path().context("HOME is not set")?;
        self.save_to(&path)?;
        Ok(path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).with_context(|| format!("could not create {}", d.display()))?;
        }
        let mut text = String::from("# DRIP settings (edit here, in the GUI, or with `drip config KEY VALUE`)\n");
        for (k, _) in KEYS {
            text.push_str(&format!("{k}={}\n", self.get(k).unwrap_or_default()));
        }
        // Yarım yazılmış dosya kalmasın.
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text).with_context(|| format!("could not write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("could not replace {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("depfinder-cfg-{}", std::process::id()));
        let path = dir.join("config");
        assert_eq!(Config::load_from(&path), Config::default());
        let mut c = Config::default();
        c.set("backup_dir", "/data/yedek").unwrap();
        c.set("backups_per_prefix", "25").unwrap();
        c.set("auto_scan", "false").unwrap();
        c.set("check_updates", "false").unwrap();
        c.set("dark_theme", "true").unwrap();
        assert!(c.set("dark_theme", "maybe").is_err());
        c.set("language", "tr").unwrap();
        assert!(c.set("language", "de").is_err());
        assert!(c.set("backups_per_prefix", "0").is_err());
        assert!(c.set("nope", "x").is_err());
        c.save_to(&path).unwrap();
        let back = Config::load_from(&path);
        assert_eq!(back, c);
        assert_eq!(back.download_dir, None);
        // bozuk satır diğerlerini bozmaz
        std::fs::write(&path, "backups_per_prefix=abc\nbackup_dir=/x\n").unwrap();
        let c2 = Config::load_from(&path);
        assert_eq!(c2.backups_per_prefix, DEFAULT_BACKUPS_PER_PREFIX);
        assert_eq!(c2.backup_dir, Some(PathBuf::from("/x")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
