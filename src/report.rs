//! Analiz raporunu insan okuyacağı metne çevirir (terminal ve rapor dosyası ortak).

use crate::log::{Evidence, Report, Symptom};
use std::fmt::Write;

pub fn symptom_text(s: &Symptom) -> String {
    let by = |n: &Option<String>| n.as_ref().map(|n| format!(" ← {n}")).unwrap_or_default();
    match s {
        Symptom::MissingDll { dll, needed_by } => format!("{dll} not found{}", by(needed_by)),
        Symptom::MissingFunction { dll, func, needed_by } => {
            format!("{dll} lacks {func} (Wine's own DLL is not enough){}", by(needed_by))
        }
        Symptom::Pattern { description } => description.to_string(),
        Symptom::MessageBox { text } => format!("error dialog: \"{}\"", one_line(text)),
        Symptom::Problem { text } => text.clone(),
    }
}

/// Pencere metnini tek satıra indirir.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn evidence_line(out: &mut String, e: &Evidence) {
    let _ = writeln!(out, "      line {:>5}: {}", e.line_no, symptom_text(&e.symptom));
}

pub fn render(r: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{} lines read.", r.lines_read);
    if r.is_empty() {
        let _ = writeln!(out, "No known sign of a missing dependency.");
        return out;
    }
    if !r.detections.is_empty() {
        let _ = writeln!(out, "\nMissing components:");
        for d in &r.detections {
            let _ = writeln!(
                out,
                "  ● {} ({})  →  {}",
                d.component.name,
                d.component.id,
                d.component.install_hint()
            );
            for e in &d.evidence {
                evidence_line(&mut out, e);
            }
        }
    }
    if !r.unknown.is_empty() {
        let _ = writeln!(
            out,
            "\nMissing DLLs not in the table (the program may need to ship them):"
        );
        for e in &r.unknown {
            evidence_line(&mut out, e);
        }
    }
    if !r.problems.is_empty() {
        let _ = writeln!(out, "\nProblems DRIP cannot fix by itself:");
        for e in &r.problems {
            evidence_line(&mut out, e);
        }
    }
    if !r.messages.is_empty() {
        let _ = writeln!(out, "\nError dialogs shown by the program:");
        for e in &r.messages {
            evidence_line(&mut out, e);
        }
    }
    out
}

pub fn render_scan(r: &crate::scan::ScanReport) -> String {
    use crate::scan::Certainty;
    let mut out = String::new();
    let _ = writeln!(out, "program: {} ({}-bit)", r.exe.display(), if r.is_64 { 64 } else { 32 });
    let _ = writeln!(out, "prefix : {}", r.prefix.display());
    let _ = writeln!(out, "{} PE files inspected.", r.files_scanned);

    let comps = r.components();
    if r.findings.is_empty() {
        let _ = writeln!(out, "\nNo missing dependency found.");
    } else {
        if !comps.is_empty() {
            let _ = writeln!(out, "\nComponents to install:");
            for (c, cert) in &comps {
                let tag = match cert {
                    Certainty::Certain => "REQUIRED",
                    Certainty::Likely => "optional",
                };
                let _ = writeln!(out, "  [{tag}] {} ({})  →  {}", c.name, c.id, c.install_hint());
                for f in r.findings.iter().filter(|f| f.component.is_some_and(|x| x.id == c.id)) {
                    let _ = writeln!(out, "             - {}", f.reason);
                }
            }
        }
        let problems: Vec<_> = r.findings.iter().filter(|f| f.problem).collect();
        if !problems.is_empty() {
            let _ = writeln!(out, "\nProblems DRIP cannot fix by itself:");
            for f in problems {
                let _ = writeln!(out, "  [PROBLEM ] {}", f.reason);
            }
        }
        let unknown: Vec<_> = r.findings.iter().filter(|f| f.component.is_none() && !f.problem).collect();
        if !unknown.is_empty() {
            let _ = writeln!(out, "\nMissing items with no installable component (a game file may be missing):");
            for f in unknown {
                let tag = if f.certainty == Certainty::Certain { "REQUIRED" } else { "maybe   " };
                let _ = writeln!(out, "  [{tag}] {}", f.reason);
            }
        }
    }
    for n in &r.notes {
        let _ = writeln!(out, "\nNote: {n}");
    }
    if !r.builtin_used.is_empty() {
        let list: Vec<String> = r
            .builtin_used
            .iter()
            .map(|(id, dlls)| format!("{id} ({})", dlls.iter().cloned().collect::<Vec<_>>().join(", ")))
            .collect();
        let _ = writeln!(
            out,
            "\nProvided by Wine (the requested functions exist): {}",
            list.join("; ")
        );
    }
    out
}
