//! İşlemci teşhisi: Wine "Unhandled illegal instruction" verdiyse program, işlemcinin desteklemediği bir
//! komut (çoğunlukla AVX/AVX2/AVX-512) kullanmıştır. DRIP bunu düzeltemez; yalnızca açıklar.
//! Wine'ın gerçek çıktısı (2026-12-08, giriş noktasına ud2 yazılmış exe ile):
//!   "wine: Unhandled illegal instruction at address 0000000140001450 (thread 00cc), starting debugger..."

use std::fs;

/// /proc/cpuinfo'daki ilk "flags" satırı
pub fn flags() -> Vec<String> {
    let text = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    parse_flags(&text)
}

pub fn parse_flags(cpuinfo: &str) -> Vec<String> {
    cpuinfo
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == "flags").then(|| v.split_whitespace().map(str::to_string).collect())
        })
        .unwrap_or_default()
}

/// Oyunların en sık istediği, bu işlemcide OLMAYAN komut kümeleri (önem sırasıyla)
pub fn missing_common(flags: &[String]) -> Vec<&'static str> {
    if flags.is_empty() {
        return Vec::new();
    }
    let has = |f: &str| flags.iter().any(|x| x == f);
    [("avx", "AVX"), ("avx2", "AVX2"), ("fma", "FMA"), ("bmi2", "BMI2"), ("sse4_2", "SSE4.2"), ("f16c", "F16C")]
        .into_iter()
        .filter(|(f, _)| !has(f))
        .map(|(_, n)| n)
        .collect()
}

/// "illegal instruction" çöküşünün açıklaması
pub fn illegal_instruction_text(exe: Option<&str>) -> String {
    let who = exe.map(|e| format!("{e} crashed")).unwrap_or_else(|| "The program crashed".into());
    let missing = missing_common(&flags());
    if missing.is_empty() {
        format!(
            "{who} on an illegal processor instruction. Your CPU has AVX/AVX2, so this is more likely a \
             damaged file or a bug than a missing CPU feature (some games also need AVX-512)."
        )
    } else {
        format!(
            "{who} on an illegal processor instruction. Your CPU lacks {}; newer games often require \
             AVX/AVX2 and cannot run on this CPU. DRIP cannot fix this; look for a game patch or a \
             community fix that removes the requirement.",
            missing.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_and_missing() {
        let f = parse_flags("processor\t: 0\nflags\t\t: fpu sse sse2 sse4_2 avx\nprocessor\t: 1\nflags\t\t: x\n");
        assert_eq!(f, ["fpu", "sse", "sse2", "sse4_2", "avx"]);
        assert_eq!(missing_common(&f), ["AVX2", "FMA", "BMI2", "F16C"]);
        assert!(missing_common(&[]).is_empty());
    }
}
