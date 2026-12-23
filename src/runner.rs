//! Sarmalayıcı: verilen komutu (wine, proton, Steam'in %command%'i, lutris ...)
//! başlatır, stderr'ini canlı okuyup hem aynen geçirir hem analiz eder.
//! Ham log ve rapor $XDG_STATE_HOME/depfinder/runs altına kaydedilir — Steam'den
//! başlatılan oyunların terminali olmadığı için sonuç orada kalıcı olur.

use crate::log::{self, Evidence, Report};
use crate::report;
use crate::rules::Component;
use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Kullanıcı WINEDEBUG vermediyse kullanılacak değer: tüm err: mesajları açık,
/// gürültülü fixme: kapalı, programın açtığı hata pencerelerinin metni (+msgbox) ve yüklenen DLL'ler
/// (+loaddll; çökme adresini dosyaya çevirmek için, crash.rs) açık.
/// Proton WINEDEBUG'ı yalnızca boşsa "-all" yapar; bizim değerimiz bunu engeller.
pub const DEFAULT_WINEDEBUG: &str = "fixme-all,+msgbox,+loaddll";

/// Ana süreç bittikten sonra stderr'i tutan başka yazıcılar (wineserver, oyunun
/// başlattığı alt süreçler) için en fazla bu kadar sessizlik beklenir.
const DRAIN_IDLE: Duration = Duration::from_secs(3);
/// `run` sırasında çalışan Wine programlarına bu aralıkla bakılır (exe → prefix hatırlanır).
const SEEN_EVERY: Duration = Duration::from_secs(10);

pub struct RunOptions {
    /// Programın stderr'ini terminale de geçir
    pub echo: bool,
    /// Programa yalnızca bu kadar işlemci göster (WINE_CPU_TOPOLOGY; yalnız Proton tabanlı Wine'lar tanır)
    pub cpus: Option<u32>,
    /// `drip launch`: program ve prefix biliniyor (ortamdan tahmin edilmez)
    pub launch: Option<LaunchInfo>,
}

#[derive(Default)]
pub struct LaunchInfo {
    pub env: Vec<(String, OsString)>,
    pub cwd: PathBuf,
    pub exe: PathBuf,
    pub prefix: PathBuf,
    /// Kullanıcının/taramanın bildiği wine (sonraki kurulum aynısıyla yapılsın)
    pub wine: Option<PathBuf>,
}

/// Komuttaki .exe'nin Linux yolu (varsa) — `drip run -- wine game.exe`, Steam %command%
fn exe_in_command(cmd: &[OsString]) -> Option<PathBuf> {
    let p = cmd.iter().rev().map(PathBuf::from).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))?;
    fs::canonicalize(p).ok()
}

/// Logu çözümler ve program biliniyorsa bellek teşhisini ona göre yazar (GUI ve `fix --last` ile ortak).
pub fn analyze_log(log: &Path, exe: Option<&Path>) -> Result<Report> {
    let f = File::open(log).with_context(|| format!("could not open log: {}", log.display()))?;
    let mut rep = log::analyze(BufReader::new(f))?;
    if let Some(info) = exe.and_then(|e| crate::pe::read(e).ok()) {
        rep.explain_memory(&info);
    }
    Ok(rep)
}

/// WINE_CPU_TOPOLOGY değeri: "<sayı>:<mantıksal işlemci listesi>" (Proton'un wine'ı, dlls/ntdll/unix/system.c)
pub fn cpu_topology(n: u32) -> String {
    let list: Vec<String> = (0..n).map(|i| i.to_string()).collect();
    format!("{n}:{}", list.join(","))
}

pub enum NewFinding<'a> {
    Component(&'static Component, &'a Evidence),
    Unknown(&'a Evidence),
    /// Programın açtığı hata penceresi
    Message(&'a Evidence),
    /// DRIP'in düzeltemeyeceği sorun (Vulkan sürücüsü, 32/64-bit …)
    Problem(&'a Evidence),
}

pub struct RunOutcome {
    pub report: Report,
    /// Sinyalle öldüyse 128+sinyal
    pub exit_code: i32,
    pub log_path: PathBuf,
    pub report_path: PathBuf,
    pub prefix: Option<PathBuf>,
}

pub fn state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/state")))?;
    Some(base.join("depfinder"))
}

/// Bizim ortamımızdan (Steam %command% öncesi değişkenleri ayarlar) prefix'i tahmin eder.
pub fn prefix_from_env() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WINEPREFIX").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("STEAM_COMPAT_DATA_PATH")
        .filter(|v| !v.is_empty())
        .map(|c| Path::new(&c).join("pfx"))
}

/// Komut satırındaki .exe'nin adı (dosya adı için); yoksa ilk argümanın adı.
fn run_name(cmd: &[OsString]) -> String {
    let pick = cmd
        .iter()
        .rev()
        .find(|a| a.to_string_lossy().to_ascii_lowercase().ends_with(".exe"))
        .unwrap_or(&cmd[0]);
    let s = pick.to_string_lossy();
    let base = s.rsplit(['/', '\\']).next().unwrap_or(&s);
    base.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

pub fn run(
    cmd: &[OsString],
    opts: &RunOptions,
    mut on_new: impl FnMut(NewFinding),
) -> Result<RunOutcome> {
    if cmd.is_empty() {
        bail!("no command given (example: drip run -- wine game.exe)");
    }
    let runs = state_dir().context("HOME is not set")?.join("runs");
    fs::create_dir_all(&runs).with_context(|| format!("could not create {}", runs.display()))?;
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let stem = format!("{ts}-{}", run_name(cmd));
    let log_path = runs.join(format!("{stem}.log"));
    let report_path = runs.join(format!("{stem}.rapor.txt"));

    let mut command = Command::new(&cmd[0]);
    command.args(&cmd[1..]).stderr(Stdio::piped());
    if std::env::var_os("WINEDEBUG").is_none() {
        command.env("WINEDEBUG", DEFAULT_WINEDEBUG);
    }
    if let Some(n) = opts.cpus {
        command.env("WINE_CPU_TOPOLOGY", cpu_topology(n));
    }
    if let Some(l) = &opts.launch {
        command.envs(l.env.iter().map(|(k, v)| (k, v))).current_dir(&l.cwd);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("could not start: {}", cmd[0].to_string_lossy()))?;

    // Komut başladıktan sonra oluştur: başlatılamazsa geride boş log kalmasın.
    let mut log_file = File::create(&log_path)
        .with_context(|| format!("could not create {}", log_path.display()))?;

    // Ctrl+C oyunu kapatsın ama biz raporu yazabilmek için ayakta kalalım.
    // (Alt süreç spawn'dan önceki davranışı devraldı, bu yüzden spawn'dan sonra.)
    ignore_sigint();

    let stderr = child.stderr.take().expect("stderr piped");
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(buf.clone()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut rep = Report::default();
    let mut line_no = 0usize;
    let mut exit_status = None;
    let mut last_activity = Instant::now();
    let mut echo_out = std::io::stderr();
    // Oyun çalışırken exe → prefix eşleşmesini hatırla (sonra `drip fix oyun.exe` prefix'i bulur)
    let mut last_seen = Instant::now().checked_sub(SEEN_EVERY - Duration::from_secs(3)).unwrap_or_else(Instant::now);

    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(raw) => {
                last_activity = Instant::now();
                line_no += 1;
                let _ = log_file.write_all(&raw);
                let line = String::from_utf8_lossy(&raw);
                // DLL listesi bizim teşhisimiz için; terminali doldurmasın (logda duruyor)
                if opts.echo && !line.contains(":loaddll:") {
                    let _ = echo_out.write_all(&raw);
                }
                let (nd, nu, nm, np) = (rep.detections.len(), rep.unknown.len(), rep.messages.len(), rep.problems.len());
                log::analyze_line(&mut rep, line_no, &line);
                rep.lines_read = line_no;
                if rep.detections.len() > nd {
                    let d = rep.detections.last().unwrap();
                    on_new(NewFinding::Component(d.component, &d.evidence[0]));
                }
                if rep.unknown.len() > nu {
                    on_new(NewFinding::Unknown(rep.unknown.last().unwrap()));
                }
                if rep.messages.len() > nm {
                    on_new(NewFinding::Message(rep.messages.last().unwrap()));
                }
                if rep.problems.len() > np {
                    on_new(NewFinding::Problem(rep.problems.last().unwrap()));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if exit_status.is_none() && last_seen.elapsed() >= SEEN_EVERY {
            last_seen = Instant::now();
            crate::seen::record(&crate::process::find_wine_processes(true));
        }
        if exit_status.is_none() {
            if let Some(st) = child.try_wait()? {
                exit_status = Some(st);
                last_activity = Instant::now();
            }
        } else if last_activity.elapsed() > DRAIN_IDLE {
            break; // stderr'i hâlâ tutan biri var (ör. wineserver) ama söyleyeceği kalmadı
        }
    }
    let status = match exit_status {
        Some(s) => s,
        None => child.wait()?,
    };
    let exit_code = exit_code_of(status);
    let (prefix, exe) = match &opts.launch {
        Some(l) => (Some(l.prefix.clone()), Some(l.exe.clone())),
        None => (prefix_from_env(), exe_in_command(cmd)),
    };
    if let Some(info) = exe.as_deref().and_then(|e| crate::pe::read(e).ok()) {
        rep.explain_memory(&info);
    }

    let mut text = String::new();
    text.push_str(&format!(
        "command: {}\n",
        cmd.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
    ));
    text.push_str(&format!(
        "prefix : {}\n",
        prefix.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "unknown".into())
    ));
    text.push_str(&format!("exit   : {exit_code}\nlog    : {}\n\n", log_path.display()));
    text.push_str(&report::render(&rep));
    fs::write(&report_path, &text)
        .with_context(|| format!("could not write {}", report_path.display()))?;
    // `drip fix --last` buradan okur.
    let path = |p: Option<&Path>| p.map(|p| p.display().to_string()).unwrap_or_default();
    let _ = fs::write(
        runs.join("son-calistirma"),
        format!(
            "log={}\nrapor={}\nprefix={}\nexe={}\nwine={}\nexit={exit_code}\n",
            log_path.display(),
            report_path.display(),
            path(prefix.as_deref()),
            path(exe.as_deref()),
            path(opts.launch.as_ref().and_then(|l| l.wine.as_deref())),
        ),
    );

    Ok(RunOutcome { report: rep, exit_code, log_path, report_path, prefix })
}

fn exit_code_of(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

fn ignore_sigint() {
    // SAFETY: SIG_IGN atamak sinyal güvenli; başka bir handler kurulmuyor.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_name_prefers_exe() {
        let cmd: Vec<OsString> = ["wine", "C:\\Games\\My Game\\game.exe", "-windowed"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(run_name(&cmd), "game.exe");
        let cmd: Vec<OsString> = ["/usr/bin/lutris"].iter().map(OsString::from).collect();
        assert_eq!(run_name(&cmd), "lutris");
    }
}
