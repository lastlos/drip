//! Yazı tipleri: Wine sistemdeki fontları da (fontconfig) kullanır. Ne prefix'te ne sistemde Arial ya da eşdeğeri
//! varsa pencereler boş/bozuk yazıyla açılır; Çince/Japonca/Korece font yoksa o yazılar kutucuk (□) görünür.

use crate::prefix::Prefix;
use std::fs;
use std::process::Command;

/// Prefix'in font dizinindeki dosya adları (küçük harf)
pub fn in_prefix(prefix: &Prefix) -> Vec<String> {
    let dir = crate::prefix::find_case_insensitive(&prefix.windows(), "fonts").unwrap_or_else(|| prefix.windows().join("Fonts"));
    fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()).collect())
        .unwrap_or_default()
}

pub fn has_arial(files: &[String]) -> bool {
    files.iter().any(|f| f == "arial.ttf")
}

pub fn has_cjk(files: &[String]) -> bool {
    const CJK: &[&str] = &["sourcehan", "notosanscjk", "notoserifcjk", "msgothic", "msmincho", "meiryo", "yugoth", "simsun", "simhei", "msyh", "mingliu", "msjh", "gulim", "batang", "malgun", "unifont", "wqy"];
    files.iter().any(|f| CJK.iter().any(|c| f.starts_with(c)))
}

/// `fc-list` çıktısı; araç yoksa None (bilinmiyor → uyarı verilmez)
fn fc_list(args: &[&str]) -> Option<String> {
    let o = Command::new("fc-list").args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Aile listesinde Arial ya da onunla aynı ölçülerdeki bir font var mı
pub fn families_have_arial(list: &str) -> bool {
    list.lines().flat_map(|l| l.split(',')).any(|f| matches!(f.trim(), "Arial" | "Liberation Sans" | "Arimo"))
}

/// (bileşen, açıklama)
pub fn check(prefix: &Prefix) -> Vec<(&'static str, String)> {
    let files = in_prefix(prefix);
    let mut out = Vec::new();
    if !has_arial(&files) && fc_list(&[":", "family"]).is_some_and(|l| !families_have_arial(&l)) {
        out.push((
            "corefonts",
            "neither the prefix nor this system has Arial or a matching font: text in many programs is missing, cut off or badly spaced".into(),
        ));
    }
    let no_cjk = || ["ja", "ko", "zh-cn"].iter().all(|l| fc_list(&[&format!(":lang={l}"), "family"]).is_some_and(|o| o.trim().is_empty()));
    if !has_cjk(&files) && no_cjk() {
        out.push((
            "cjkfonts",
            "there is no Chinese, Japanese or Korean font in the prefix or on this system: such text shows as empty boxes".into(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_names() {
        assert!(families_have_arial("DejaVu Sans\nLiberation Sans,Liberation Sans Narrow\n"));
        assert!(families_have_arial("Arial,Arial Black\n"));
        assert!(!families_have_arial("Arial Unicode MS\nDejaVu Sans\n"));
        let f = |s: &str| vec![s.to_string()];
        assert!(has_arial(&f("arial.ttf")) && !has_arial(&f("arialbd.ttf")));
        assert!(has_cjk(&f("sourcehansans.ttc")) && !has_cjk(&f("tahoma.ttf")));
    }
}
