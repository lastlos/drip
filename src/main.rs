use clap::{Parser, Subcommand};
use drip::log as wlog;
use drip::process::{self, WineProcess};
use drip::report;
use drip::runner::{self, NewFinding, RunOptions};
use std::ffi::OsString;
use std::io::{BufReader, IsTerminal};
use std::path::PathBuf;

// Kullanıcıya görünen metinler İngilizce; eski Türkçe komut/bayrak adları alias olarak çalışır.
#[derive(Parser)]
#[command(name = "drip", version, about = "Finds and installs missing runtimes for Windows programs under Wine/Proton")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List running Wine processes with their prefix and Wine build
    Ps {
        /// Also show wineserver processes
        #[arg(long)]
        all: bool,
        /// (debug) ignore environment variables, find the prefix from the server socket
        #[arg(long, hide = true)]
        no_env: bool,
    },
    /// Analyze a Wine/Proton log file ('-' = stdin)
    Log {
        /// Log file (e.g. ~/steam-<appid>.log)
        file: PathBuf,
    },
    /// Inspect a program without running it: path to an .exe or PID of a running process
    Scan {
        /// .exe path or a PID from `drip ps`
        target: String,
        /// Prefix (default: from the PID, the exe location, the launcher, Steam or WINEPREFIX)
        #[arg(long)]
        prefix: Option<PathBuf>,
    },
    /// Show missing components, ask, and install them with the prefix's own Wine/Proton
    Fix {
        /// .exe path or PID (finds what is missing by static analysis)
        target: Option<String>,
        /// Prefix (default: from the target / the last run / WINEPREFIX)
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// Wine binary to install with (for plain Wine prefixes)
        #[arg(long)]
        wine: Option<PathBuf>,
        /// Install what the last `drip run` was missing
        #[arg(long, alias = "son")]
        last: bool,
        /// Install what this log file shows missing
        #[arg(long)]
        log: Option<PathBuf>,
        /// Install a component directly (repeatable): -c vcrun2022 -c webview2
        #[arg(short = 'c', long = "component", visible_short_alias = 'b', alias = "bilesen")]
        components: Vec<String>,
        /// Also install "optional" findings
        #[arg(long, alias = "hepsi")]
        all: bool,
        /// Do not ask for confirmation
        #[arg(short = 'y', long, alias = "evet")]
        yes: bool,
        /// List installable components and exit
        #[arg(long, alias = "liste")]
        list: bool,
        /// Skip the registry backup before installing
        #[arg(long, alias = "yedeksiz")]
        no_backup: bool,
        /// The program the fix is for (needed for the Windows version and DXVK fixes; implied by TARGET)
        #[arg(long)]
        exe: Option<PathBuf>,
        /// Back up the whole prefix first (all files), not just the registry
        #[arg(long)]
        full_backup: bool,
    },
    /// Graphics layers (DXVK for Direct3D 8-11, vkd3d-proton for Direct3D 12): what a program uses, whether it
    /// suits the graphics card; switch versions or turn a layer off ("wine": Wine's own Direct3D)
    #[command(name = "graphics", visible_alias = "gfx", alias = "dxvk")]
    Graphics {
        /// .exe path or PID
        target: Option<String>,
        /// Prefix (default: found like `scan`)
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// Switch DXVK to this version (e.g. 2.3, 1.10.3) or "wine" to turn it off; old DLLs are backed up
        /// (undo: drip restore)
        #[arg(long, alias = "install", value_name = "VERSION")]
        dxvk: Option<String>,
        /// Switch vkd3d-proton to this version (e.g. 2.8) or "wine" to turn it off
        #[arg(long, value_name = "VERSION")]
        vkd3d: Option<String>,
        /// Wine binary for the registry changes (plain Wine prefixes)
        #[arg(long)]
        wine: Option<PathBuf>,
        /// List known versions
        #[arg(long)]
        list: bool,
        /// Back up the whole prefix first (all files), not just the registry
        #[arg(long)]
        full_backup: bool,
        /// Do not ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
        /// Skip the backup
        #[arg(long)]
        no_backup: bool,
    },
    /// Check a whole prefix without a program: Wine Gecko/Mono, broken DLL overrides, EdgeUpdate, DXVK vs the
    /// graphics card, disk space and the Linux libraries Wine needs. `--fix` repairs what it can
    #[command(alias = "health")]
    Check {
        /// Prefix (default: $WINEPREFIX, then ~/.wine)
        prefix: Option<PathBuf>,
        /// Wine binary to repair with (default: the one that runs this prefix)
        #[arg(long)]
        wine: Option<PathBuf>,
        /// Repair what can be repaired (required items; add --all for the optional ones)
        #[arg(long)]
        fix: bool,
        /// With --fix: optional items too
        #[arg(long)]
        all: bool,
        /// Back up the whole prefix first (all files), not just the registry
        #[arg(long)]
        full_backup: bool,
        /// Do not ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
        /// Skip the backup
        #[arg(long)]
        no_backup: bool,
    },
    /// Print a Markdown summary for a bug report (system, graphics card and driver, Wine, prefix, findings);
    /// your home directory is shown as ~. For a program, the last `drip run`, or a whole prefix
    Bugreport {
        /// .exe path or PID (omit for a prefix check)
        target: Option<String>,
        /// Prefix
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// Use the last `drip run` log
        #[arg(long)]
        last: bool,
    },
    /// Back up a prefix's registry by hand (undo with `restore`)
    #[command(alias = "yedekle")]
    Backup {
        /// Prefix to back up
        #[arg(long)]
        prefix: PathBuf,
        /// Reason shown in the backup list
        #[arg(long, alias = "not", default_value = "manual backup")]
        note: String,
        /// Back up the whole prefix (all files, as a .tar.zst), not just the registry. Large and slow;
        /// at most 2 are kept per prefix
        #[arg(long)]
        full: bool,
    },
    /// Restore a registry backup taken before `fix`
    #[command(alias = "geri-al")]
    Restore {
        /// Backup name (from `--list`); default: the latest backup of --prefix
        name: Option<String>,
        /// Use the latest backup of this prefix
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// List backups and exit
        #[arg(long, alias = "liste")]
        list: bool,
        /// Do not ask for confirmation
        #[arg(short = 'y', long, alias = "evet")]
        yes: bool,
    },
    /// Show or change settings: `drip config`, `drip config backup_dir ~/backups`
    Config {
        /// Setting name (omit to list all)
        key: Option<String>,
        /// New value (empty string resets to the default)
        value: Option<String>,
    },
    /// Start a command, watch its error output live and report what is missing.
    /// Steam launch option: drip run -- %command%
    Run {
        /// Do not pass the program's stderr through (show findings only)
        #[arg(short, long)]
        quiet: bool,
        /// Show the program only this many CPU cores (for old games that crash or stutter on many cores).
        /// Works with Proton / GE-Proton Wine builds (WINE_CPU_TOPOLOGY); plain Wine ignores it
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=256))]
        cpus: Option<u32>,
        /// Command to run (e.g. wine game.exe)
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<OsString>,
    },
    /// Start a program with its own prefix and Wine, watch it like `run` and report what went wrong.
    /// Steam games: use `run` as the launch option instead
    Launch {
        /// Path to the program (.exe)
        target: String,
        /// Wine prefix (found automatically if possible)
        #[arg(short, long)]
        prefix: Option<PathBuf>,
        /// Wine binary to start it with (default: the one the prefix runs with)
        #[arg(long)]
        wine: Option<PathBuf>,
        /// Do not pass the program's stderr through (show findings only)
        #[arg(short, long)]
        quiet: bool,
        /// Show the program only this many CPU cores (Proton / GE-Proton Wine only)
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=256))]
        cpus: Option<u32>,
        /// Start without asking, even if a newer Wine will update the prefix
        #[arg(short, long)]
        yes: bool,
        /// Arguments for the program
        #[arg(last = true)]
        args: Vec<OsString>,
    },
}

fn main() -> anyhow::Result<()> {
    // `drip ps | head` gibi kapanan bir boruda panik yerine sessizce çık
    // SAFETY: tek iş parçacıklıyken, başka bir şey başlamadan önce sinyal davranışı ayarlanıyor
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    match cli.command {
        Command::Ps { all, no_env } => cmd_ps(all, !no_env),
        Command::Log { file } => cmd_log(&file)?,
        Command::Scan { target, prefix } => cmd_scan(&target, prefix)?,
        Command::Fix { target, prefix, wine, last, log, components, all, yes, list, no_backup, exe, full_backup } => {
            FULL_BACKUP.store(full_backup, std::sync::atomic::Ordering::Relaxed);
            if list {
                for c in drip::rules::COMPONENTS {
                    println!("{:<20} {:<32} {}", c.id, c.name, c.install_hint());
                }
                return Ok(());
            }
            let ok = cmd_fix(FixArgs { target, prefix, wine, last, log, components, all, yes, no_backup, exe })?;
            if !ok {
                std::process::exit(1);
            }
        }
        Command::Graphics { target, prefix, dxvk, vkd3d, wine, list, yes, no_backup, full_backup } => {
            FULL_BACKUP.store(full_backup, std::sync::atomic::Ordering::Relaxed);
            if list {
                for layer in drip::gfx::Layer::ALL {
                    println!("{} ({}):", layer.name(), layer.api());
                    for v in layer.known_versions().iter().rev() {
                        let note = if *v == layer.legacy_version() { "  (last one for graphics cards without Vulkan 1.3)" } else { "" };
                        println!("  {v}{note}");
                    }
                    println!("  {}  ({})", drip::gfx::WINE_OWN, layer.wine_own_name());
                }
                return Ok(());
            }
            let target = anyhow::Context::context(target, "give the program: drip graphics <program.exe | PID>")?;
            if !cmd_graphics(&target, prefix, dxvk, vkd3d, wine, yes, no_backup)? {
                std::process::exit(1);
            }
        }
        Command::Check { prefix, wine, fix, all, yes, no_backup, full_backup } => {
            FULL_BACKUP.store(full_backup, std::sync::atomic::Ordering::Relaxed);
            if !cmd_check(prefix, wine, fix, all, yes, no_backup)? {
                std::process::exit(1);
            }
        }
        Command::Bugreport { target, prefix, last } => cmd_bugreport(target, prefix, last)?,
        Command::Backup { prefix, note, full } => {
            if full {
                let b = full_backup(&prefix, &note)?;
                println!("Whole-prefix backup: {}  (undo with: drip restore {})", b.dir.display(), b.name());
            } else {
                let b = drip::backup::create(&prefix, &note)?;
                println!("Registry backup: {}  (undo with: drip restore {})", b.dir.display(), b.name());
            }
        }
        Command::Restore { name, prefix, list, yes } => cmd_restore(name, prefix, list, yes)?,
        Command::Config { key, value } => cmd_config(key, value)?,
        Command::Run { quiet, cpus, command } => {
            let code = cmd_run(command, quiet, cpus, None)?;
            std::process::exit(code);
        }
        Command::Launch { target, prefix, wine, quiet, cpus, yes, args } => {
            let code = cmd_launch(&target, prefix, wine, quiet, cpus, yes, args)?;
            std::process::exit(code);
        }
    }
    Ok(())
}

/// Terminalde e/evet/y/yes onayı ister; terminal yoksa hata.
fn confirm(question: &str) -> anyhow::Result<bool> {
    use std::io::Write;
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("confirmation needed but there is no terminal; pass -y to confirm");
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut ans = String::new();
    std::io::stdin().read_line(&mut ans)?;
    Ok(matches!(ans.trim().to_lowercase().as_str(), "y" | "yes" | "e" | "evet"))
}

fn cmd_restore(name: Option<String>, prefix: Option<PathBuf>, list: bool, yes: bool) -> anyhow::Result<()> {
    use anyhow::{Context, bail};
    use drip::backup;

    let all = backup::list();
    if list {
        if all.is_empty() {
            println!("No backups yet.");
        }
        for b in &all {
            let kind = match &b.archive {
                Some(a) => format!("\n    kind   : whole prefix ({})", drip::check::human_size(std::fs::metadata(a).map(|m| m.len()).unwrap_or(0))),
                None => String::new(),
            };
            println!("{}\n    date   : {}\n    prefix : {}\n    reason : {}{kind}", b.name(), backup::local_time(b.time), b.prefix.display(), b.reason);
        }
        return Ok(());
    }
    let b = match (&name, &prefix) {
        (Some(n), _) => all.iter().find(|b| &b.name() == n).with_context(|| format!("no backup named '{n}' (see: drip restore --list)"))?,
        (None, Some(p)) => {
            let p = backup::canonical_prefix(p);
            all.iter().find(|b| b.prefix == p).with_context(|| format!("no backup for {}", p.display()))?
        }
        (None, None) => bail!("which backup? Give a backup name or --prefix (list: drip restore --list)"),
    };
    if let (Some(_), Some(p)) = (&name, &prefix)
        && backup::canonical_prefix(p) != b.prefix
    {
        bail!("backup '{}' belongs to {}, not to the prefix given with --prefix", b.name(), b.prefix.display());
    }

    // wineserver açıkken registry'yi değiştirmek işe yaramaz: kapanırken kendi kopyasını yazar.
    let busy: Vec<_> = process::find_wine_processes(true)
        .into_iter()
        .filter(|p| p.prefix.as_deref().map(backup::canonical_prefix).as_ref() == Some(&b.prefix))
        .collect();
    if !busy.is_empty() {
        println!("Wine processes are running in this prefix; close them first (wineserver included):");
        for p in &busy {
            println!("  PID {}  {}", p.pid, p.windows_exe.as_deref().unwrap_or("wineserver"));
        }
        bail!("prefix is in use, nothing was restored");
    }

    println!("backup : {}  ({})", b.name(), backup::local_time(b.time));
    println!("prefix : {}", b.prefix.display());
    println!("reason : {}", b.reason);
    if b.is_full() {
        println!("\nThis is a WHOLE-PREFIX backup: the prefix goes back exactly to {}.", backup::local_time(b.time));
        println!("Everything written into the prefix since then is undone, including game saves stored inside it.");
        println!("The current prefix is not deleted: it is moved next to it as .<name>.drip-old-<time>.");
        if !yes && !confirm("Restore the whole prefix?")? {
            println!("Cancelled, nothing was changed.");
            return Ok(());
        }
        let old = backup::restore(b)?.unwrap_or_default();
        println!("Restored. The previous prefix was moved to: {}", old.display());
        println!("Delete it when everything works (it uses as much space as the prefix).");
        return Ok(());
    }
    let added = backup::added_files(b);
    if !added.is_empty() {
        println!("\nFiles added after the backup (kept, for information only):");
        for f in added.iter().take(30) {
            println!("  {f}");
        }
        if added.len() > 30 {
            println!("  … and {} more", added.len() - 30);
        }
    }
    println!("\nsystem.reg / user.reg / userdef.reg go back to their saved state");
    println!("(DLL overrides, Windows version, service settings, installed programs list).");
    let saved = backup::saved_file_paths(b);
    if saved.is_empty() {
        println!("Installed files are not deleted, so DRIP may still see the component as installed.");
    } else {
        println!("These files go back to their saved state too (DXVK / vkd3d-proton):");
        for f in saved.iter().take(20) {
            println!("  {}", f.display());
        }
    }
    if !yes && !confirm("Restore?")? {
        println!("Cancelled, nothing was changed.");
        return Ok(());
    }
    // Geri almanın kendisi de geri alınabilsin.
    let now = backup::create(&b.prefix, &format!("before restoring {}", b.name()))
        .context("could not back up the current state, nothing was restored")?;
    backup::save_files(&now, &backup::saved_file_paths(b)).context("could not back up the current files, nothing was restored")?;
    backup::restore(b)?;
    println!("Restored. The previous state was saved as: {}", now.name());
    Ok(())
}

/// Tam yedek: prefix'te Wine çalışmıyor olmalı (çalışırken kopyalanan registry/dosyalar tutarsız olur).
fn full_backup(prefix: &std::path::Path, note: &str) -> anyhow::Result<drip::backup::Backup> {
    use drip::backup;
    let canon = backup::canonical_prefix(prefix);
    let busy = process::find_wine_processes(true)
        .into_iter()
        .any(|p| p.prefix.as_deref().map(backup::canonical_prefix).as_ref() == Some(&canon));
    if busy {
        anyhow::bail!("Wine programs are running in this prefix; close them first (a copy taken while they run is inconsistent)");
    }
    let size = backup::dir_size(&canon);
    println!("Backing up the whole prefix ({}); this can take a while…", drip::check::human_size(size));
    if let Some(dir) = backup::backups_dir()
        && let Some(free) = drip::check::free_space(&dir)
        && free < size
    {
        anyhow::bail!("not enough free space for the backup ({} free, the prefix is {})", drip::check::human_size(free), drip::check::human_size(size));
    }
    backup::create_full(&canon, note)
}

fn cmd_graphics(
    target: &str,
    prefix_arg: Option<PathBuf>,
    dxvk_version: Option<String>,
    vkd3d_version: Option<String>,
    wine_arg: Option<PathBuf>,
    yes: bool,
    no_backup: bool,
) -> anyhow::Result<bool> {
    use drip::gfx::{self, Assessment, Layer};
    use drip::install::{self, Step};
    use drip::prefix::Prefix;
    let (exe, prefix_path, proc_wine) = resolve_target(target, prefix_arg)?;
    let prefix = Prefix::new(&prefix_path);
    let is_64 = drip::pe::read(&exe).map(|i| i.is_64).unwrap_or(true);
    println!("program : {} ({}-bit)", exe.display(), if is_64 { 64 } else { 32 });
    println!("prefix  : {}", prefix_path.display());
    for g in gfx::gpus() {
        let driver = if g.driver.is_empty() { String::new() } else { format!(", driver {}", g.driver) };
        println!("GPU     : {} — Vulkan {}.{}{driver}{}", g.name, g.api.0, g.api.1, if g.software() { " (software)" } else { "" });
    }
    if gfx::launcher_managed(&prefix_path) {
        println!("          a launcher manages this prefix and copies its own DXVK/vkd3d-proton on every start;");
        println!("          a version picked here goes next to the program instead.");
    }
    let mut steps = Vec::new();
    for (layer, wanted) in [(Layer::Dxvk, &dxvk_version), (Layer::Vkd3d, &vkd3d_version)] {
        println!("\n{} ({}):", layer.name(), layer.api());
        match gfx::effective(layer, &prefix, &exe, is_64) {
            Some((v, p)) => println!("  in use : {} ({})", v.as_deref().unwrap_or("version unknown"), p.display()),
            None => println!("  in use : no — {}", layer.wine_own_name()),
        }
        let flag = if layer == Layer::Dxvk { "--dxvk" } else { "--vkd3d" };
        match gfx::assess(layer, &prefix, &exe, is_64, None) {
            Some(Assessment::Incompatible { reason, suggest, .. }) => println!(
                "  INCOMPATIBLE: {reason}\n  Suggested: {}  (drip graphics {target} {flag} {suggest})",
                gfx::version_label(layer, &suggest)
            ),
            Some(Assessment::NoVulkan { reason }) => println!(
                "  PROBLEM: Vulkan does not start ({reason}); install the Vulkan driver (32-bit too for 32-bit games)."
            ),
            None => println!("  no problem found"),
        }
        if let Some(v) = wanted {
            let v = v.trim_start_matches('v').to_ascii_lowercase();
            steps.push(Step { component: drip::rules::component(layer.id()), action: install::gfx_action(layer, &prefix, &exe, Some(&v)) });
        }
    }
    let issues = gfx::hardware_issues(&exe, is_64);
    if !issues.is_empty() {
        println!();
        for i in issues {
            println!("PROBLEM: {i}");
        }
    }
    if steps.is_empty() {
        return Ok(true);
    }
    let wine = wine_arg.or(proc_wine);
    let src = if wine.is_some() { "given / wine of the running process" } else { "" };
    let runner = install::choose_runner(&prefix_path, wine, src)?;
    println!("\ninstalls with: {}", runner.describe());
    apply_steps(&steps, &runner, &prefix_path, yes, no_backup)
}

fn cmd_config(key: Option<String>, value: Option<String>) -> anyhow::Result<()> {
    use drip::config::{Config, KEYS, config_path};
    let mut cfg = Config::load();
    match (key, value) {
        (None, _) => {
            println!("# {}", config_path().map(|p| p.display().to_string()).unwrap_or_default());
            for (k, help) in KEYS {
                println!("{k:<20} = {:<40} # {help}", cfg.get(k).unwrap_or_default());
            }
            if let Some(d) = drip::backup::default_backups_dir() {
                println!("\n(default backup dir: {})", d.display());
            }
        }
        (Some(k), None) => match cfg.get(&k) {
            Some(v) => println!("{v}"),
            None => anyhow::bail!("unknown setting '{k}'"),
        },
        (Some(k), Some(v)) => {
            cfg.set(&k, &v)?;
            let path = cfg.save()?;
            println!("{k} = {}  (saved to {})", cfg.get(&k).unwrap_or_default(), path.display());
        }
    }
    Ok(())
}

fn cmd_ps(all: bool, use_env: bool) {
    let found = process::find_wine_processes(use_env);
    drip::seen::record(&found);
    let procs: Vec<WineProcess> = found.into_iter().filter(|p| all || !p.is_wineserver).collect();

    if procs.is_empty() {
        println!("No running Wine processes found.");
        return;
    }

    for p in &procs {
        let name = p.windows_exe.clone().unwrap_or_else(|| p.loader.display().to_string());
        println!("PID {}  {}", p.pid, name);
        match (&p.prefix, &p.prefix_source) {
            (Some(pfx), Some(src)) => println!("    prefix : {}  ({})", pfx.display(), src.label()),
            _ => println!("    prefix : not found"),
        }
        if let Some(bin) = &p.wine_bin_dir {
            println!("    wine   : {}", bin.display());
        }
        if let Some(id) = &p.steam_app_id {
            println!("    steam  : AppID {id}");
        }
    }
}

fn cmd_log(file: &PathBuf) -> anyhow::Result<()> {
    use anyhow::Context;
    let report = if file.as_os_str() == "-" {
        wlog::analyze(std::io::stdin().lock())?
    } else {
        let f = std::fs::File::open(file).with_context(|| format!("could not open log file: {}", file.display()))?;
        wlog::analyze(BufReader::new(f))?
    };
    print!("{}", report::render(&report));
    Ok(())
}

/// Terminal yoksa (Steam'den başlatıldıysa) masaüstü bildirimi gönderir.
fn notify(summary: &str, body: &str) {
    if std::io::stderr().is_terminal() {
        return;
    }
    let _ = std::process::Command::new("notify-send").args(["--app-name=DRIP", summary, body]).spawn();
}

/// Programı prefix'inin kendi wine'ıyla başlatıp izler.
fn cmd_launch(target: &str, prefix: Option<PathBuf>, wine: Option<PathBuf>, quiet: bool, cpus: Option<u32>, yes: bool, args: Vec<OsString>) -> anyhow::Result<i32> {
    if target.parse::<u32>().is_ok() {
        anyhow::bail!("give the program's .exe, not a PID");
    }
    let mut t = drip::target::resolve(target, prefix)?;
    if let Some(n) = &t.note {
        eprintln!("[drip] {n}");
    }
    t.wine = wine.or(t.wine);
    let l = drip::launch::plan(&t, &args)?;
    if let Some(n) = &l.note {
        eprintln!("[drip] note: {n}");
    }
    if let Some(w) = &l.warning {
        eprintln!("[drip] WARNING: {w}");
        if !yes && !confirm("Start it anyway?")? {
            eprintln!("Cancelled, nothing was started.");
            return Ok(1);
        }
    }
    let info = runner::LaunchInfo { env: l.env, cwd: l.cwd, exe: t.exe, prefix: t.prefix, wine: t.wine };
    cmd_run(l.command, quiet, cpus, Some(info))
}

fn cmd_run(command: Vec<OsString>, quiet: bool, cpus: Option<u32>, launch: Option<runner::LaunchInfo>) -> anyhow::Result<i32> {
    if let Some(n) = cpus {
        eprintln!(
            "[drip] showing the program {n} CPU core(s) (WINE_CPU_TOPOLOGY={}); only Proton / GE-Proton Wine builds read this",
            runner::cpu_topology(n)
        );
    }
    let opts = RunOptions { echo: !quiet, cpus, launch };
    let outcome = runner::run(&command, &opts, |f| {
        let msg = match f {
            NewFinding::Component(c, e) => {
                format!("{} looks missing: {}  →  {}", c.name, report::symptom_text(&e.symptom), c.install_hint())
            }
            NewFinding::Unknown(e) => format!("missing, not in the table: {}", report::symptom_text(&e.symptom)),
            NewFinding::Message(e) => report::symptom_text(&e.symptom),
            NewFinding::Problem(e) => report::symptom_text(&e.symptom),
        };
        eprintln!("[drip] {msg}");
        let title = match f {
            NewFinding::Message(_) => "DRIP: error dialog",
            NewFinding::Problem(_) => "DRIP: problem found",
            _ => "DRIP: missing dependency",
        };
        notify(title, &msg);
    })?;

    eprintln!("\n[drip] program exited (exit code {}).", outcome.exit_code);
    eprint!("{}", report::render(&outcome.report));
    eprintln!("[drip] report: {}", outcome.report_path.display());
    eprintln!("[drip] log   : {}", outcome.log_path.display());
    if let Some(p) = &outcome.prefix {
        eprintln!("[drip] prefix: {}", p.display());
    }
    if !outcome.report.detections.is_empty() {
        notify(
            "DRIP: report ready",
            &format!("{} missing component(s). Report: {}", outcome.report.detections.len(), outcome.report_path.display()),
        );
    }
    Ok(outcome.exit_code)
}

fn resolve_target(target: &str, prefix_arg: Option<PathBuf>) -> anyhow::Result<(PathBuf, PathBuf, Option<PathBuf>)> {
    let t = drip::target::resolve(target, prefix_arg)?;
    if let Some(n) = &t.note {
        eprintln!("[drip] {n}");
    }
    Ok((t.exe, t.prefix, t.wine))
}

fn cmd_scan(target: &str, prefix_arg: Option<PathBuf>) -> anyhow::Result<()> {
    use drip::prefix::Prefix;
    let (exe, prefix_path, _) = resolve_target(target, prefix_arg)?;
    let rep = drip::scan::scan(&exe, &Prefix::new(&prefix_path))?;
    print!("{}", report::render_scan(&rep));
    Ok(())
}

struct FixArgs {
    target: Option<String>,
    prefix: Option<PathBuf>,
    wine: Option<PathBuf>,
    last: bool,
    log: Option<PathBuf>,
    components: Vec<String>,
    all: bool,
    yes: bool,
    no_backup: bool,
    exe: Option<PathBuf>,
}

/// key=value dosyası (son-calistirma)
fn read_kv(path: &std::path::Path) -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

/// true: her şey kuruldu/doğrulandı (ya da yapılacak bir şey yoktu)
fn cmd_fix(a: FixArgs) -> anyhow::Result<bool> {
    use anyhow::{Context, bail};
    use drip::install;
    use drip::prefix::Prefix;
    use drip::rules::{self, Component};
    use drip::scan::Certainty;

    let mut wanted: Vec<(&'static Component, Certainty, String)> = Vec::new();
    let mut add = |c: &'static Component, cert: Certainty, src: &str| match wanted.iter_mut().find(|(x, _, _)| x.id == c.id) {
        Some(e) => e.1 = e.1.min(cert),
        None => wanted.push((c, cert, src.to_string())),
    };
    let mut prefix_path = a.prefix.clone();
    let mut proc_wine = None;
    let mut fix_exe = a.exe.clone().map(|e| std::fs::canonicalize(&e).unwrap_or(e));

    if let Some(t) = &a.target {
        let (exe, pfx, w) = resolve_target(t, a.prefix.clone())?;
        let rep = drip::scan::scan_with(&exe, &Prefix::new(&pfx), w.as_deref().or(a.wine.as_deref()))?;
        fix_exe.get_or_insert(exe.clone());
        for (c, cert) in rep.components() {
            add(c, cert, "static analysis");
        }
        prefix_path.get_or_insert(pfx);
        proc_wine = w;
    }
    let mut logs: Vec<PathBuf> = a.log.iter().cloned().collect();
    if a.last {
        let file = runner::state_dir().context("HOME is not set")?.join("runs/son-calistirma");
        let kv = read_kv(&file);
        let log = kv
            .get("log")
            .filter(|s| !s.is_empty())
            .with_context(|| format!("{} not found — run `drip run -- …` first", file.display()))?;
        logs.push(PathBuf::from(log));
        if prefix_path.is_none() {
            prefix_path = kv.get("prefix").filter(|s| !s.is_empty()).map(PathBuf::from);
            proc_wine = kv.get("wine").map(PathBuf::from).filter(|w| w.is_file());
        }
        if fix_exe.is_none() {
            fix_exe = kv.get("exe").map(PathBuf::from).filter(|e| e.is_file());
        }
    }
    for l in &logs {
        let f = std::fs::File::open(l).with_context(|| format!("could not open log: {}", l.display()))?;
        let rep = wlog::analyze(BufReader::new(f))?;
        for d in &rep.detections {
            add(d.component, Certainty::Certain, "log");
        }
    }
    for id in &a.components {
        let c = rules::find_component(id)
            .with_context(|| format!("unknown component '{id}' (list: drip fix --list)"))?;
        add(c, Certainty::Certain, "requested");
    }
    if a.target.is_none() && logs.is_empty() && a.components.is_empty() {
        bail!("nothing to install: give an exe/PID, --last, --log or -c <component>");
    }

    let prefix_path = prefix_path.or_else(runner::prefix_from_env).context("could not determine the prefix; pass --prefix")?;
    if !Prefix::looks_valid(&prefix_path) {
        bail!("{} is not a Wine prefix", prefix_path.display());
    }
    let prefix = Prefix::new(&prefix_path);
    let (wine, wine_source) = match (a.wine.clone(), proc_wine) {
        (Some(w), _) => (Some(w), "given with --wine"),
        (None, Some(w)) => (Some(w), "wine of the running process"),
        (None, None) => (None, ""),
    };
    let runner = install::choose_runner(&prefix_path, wine, wine_source)?;

    println!("prefix       : {}", prefix_path.display());
    println!("installs with: {}", runner.describe());

    if wanted.is_empty() {
        println!("\nNothing is missing.");
        return Ok(true);
    }

    let mut selected: Vec<&'static Component> = Vec::new();
    let mut header = false;
    for (c, cert, src) in &wanted {
        let note = |text: String, header: &mut bool| {
            if !*header {
                println!();
                *header = true;
            }
            println!("{text}");
        };
        let tag = if *cert == Certainty::Certain { "REQUIRED" } else { "optional" };
        if install::verify(c, &prefix) == Some(true) {
            note(
                format!(
                    "  [{tag}] {} ({}) — already installed, skipping (if errors persist the program may want a different version)",
                    c.name, c.id
                ),
                &mut header,
            );
        } else if *cert == Certainty::Likely && !a.all {
            note(format!("  [{tag}] {} ({}) — skipped (include with --all) [{src}]", c.name, c.id), &mut header);
        } else {
            selected.push(c);
        }
    }
    let needs_verbs = selected.iter().any(|c| matches!(c.installer, rules::Installer::Winetricks(_)));
    let verbs = if needs_verbs { install::winetricks_verbs()? } else { Default::default() };
    let steps = install::plan_for(&selected, &prefix, &verbs, &runner, fix_exe.as_deref());

    if steps.is_empty() {
        println!("\nNothing left to install.");
        return Ok(true);
    }
    apply_steps(&steps, &runner, &prefix_path, a.yes, a.no_backup)
}

fn cmd_check(prefix: Option<PathBuf>, wine: Option<PathBuf>, fix: bool, all: bool, yes: bool, no_backup: bool) -> anyhow::Result<bool> {
    use anyhow::Context;
    use drip::install;
    use drip::prefix::Prefix;
    use drip::scan::Certainty;
    let prefix_path = prefix
        .or_else(runner::prefix_from_env)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".wine")))
        .context("could not determine the prefix; pass it: drip check <prefix>")?;
    let source = if wine.is_some() { "given with --wine" } else { "" };
    let runner = install::choose_runner(&prefix_path, wine, source).ok();
    let rep = drip::check::check(&prefix_path, runner.as_ref())?;
    println!("prefix : {}", prefix_path.display());
    for i in &rep.info {
        println!("         {i}");
    }
    if rep.launcher {
        println!("         managed by a launcher (Steam/Proton, Lutris …): it sets DLL overrides and graphics layers at start");
    }
    if rep.is_healthy() {
        println!("\nNo problems found.");
        return Ok(true);
    }
    println!();
    for f in &rep.findings {
        let tag = match (f.problem, f.certainty) {
            (true, _) => "PROBLEM ",
            (false, Certainty::Certain) => "REQUIRED",
            (false, Certainty::Likely) => "optional",
        };
        let what = f.component.map(|c| format!("{}: ", c.name)).unwrap_or_default();
        println!("  [{tag}] {what}{}", f.reason);
    }
    let comps = rep.components();
    if comps.is_empty() {
        println!("\nNothing DRIP can repair by itself; the problems above say what to do.");
        return Ok(true);
    }
    if !fix {
        let ids: Vec<&str> = comps.iter().map(|(c, _)| c.id).collect();
        println!("\nRepair: drip check {} --fix{}   (or: drip fix --prefix {} -c {})",
            prefix_path.display(),
            if comps.iter().any(|(_, c)| *c == Certainty::Likely) { " [--all]" } else { "" },
            prefix_path.display(),
            ids.join(" -c "));
        return Ok(true);
    }
    let runner = runner.context("no Wine found to repair with; pass --wine")?;
    let prefix = Prefix::new(&prefix_path);
    let selected: Vec<&'static drip::rules::Component> =
        comps.iter().filter(|(_, c)| all || *c == Certainty::Certain).map(|(c, _)| *c).collect();
    if selected.is_empty() {
        println!("\nOnly optional items; add --all to repair them.");
        return Ok(true);
    }
    let needs_verbs = selected.iter().any(|c| matches!(c.installer, drip::rules::Installer::Winetricks(_)));
    let verbs = if needs_verbs { install::winetricks_verbs()? } else { Default::default() };
    let steps = install::plan_for(&selected, &prefix, &verbs, &runner, None);
    println!("\ninstalls with: {}", runner.describe());
    apply_steps(&steps, &runner, &prefix_path, yes, no_backup)
}

fn cmd_bugreport(target: Option<String>, prefix: Option<PathBuf>, last: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    use drip::bugreport::{Subject, markdown};
    if last {
        let kv = read_kv(&runner::state_dir().context("HOME is not set")?.join("runs/son-calistirma"));
        let log = kv.get("log").map(PathBuf::from).context("no `drip run` yet")?;
        let pfx = prefix
            .or_else(|| kv.get("prefix").filter(|s| !s.is_empty()).map(PathBuf::from))
            .context("the last run has no prefix; pass --prefix")?;
        let rep = runner::analyze_log(&log, kv.get("exe").map(std::path::Path::new))?;
        print!("{}", markdown(&Subject::Log { report: &rep, log: Some(&log) }, &pfx, None));
        return Ok(());
    }
    if let Some(t) = target {
        let (exe, pfx, wine) = resolve_target(&t, prefix)?;
        let rep = drip::scan::scan_with(&exe, &drip::prefix::Prefix::new(&pfx), wine.as_deref())?;
        print!("{}", markdown(&Subject::Scan(&rep), &pfx, wine.as_deref()));
        return Ok(());
    }
    let pfx = prefix
        .or_else(runner::prefix_from_env)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".wine")))
        .context("pass a program, --last or --prefix")?;
    let runner = drip::install::choose_runner(&pfx, None, "").ok();
    let rep = drip::check::check(&pfx, runner.as_ref())?;
    print!("{}", markdown(&Subject::Health(&rep), &pfx, None));
    Ok(())
}

fn step_label(s: &drip::install::Step) -> String {
    use drip::install::Action;
    match &s.action {
        Action::DisableEdgeUpdate => "EdgeUpdate services".to_string(),
        Action::Gfx { layer, version, .. } => format!("{} → {}", layer.name(), drip::gfx::version_label(*layer, version)),
        _ => format!("{} ({})", s.component.name, s.component.id),
    }
}

/// Planı göster → onay → yedek (registry + değişecek dosyalar) → uygula → doğrula → özet.
/// `--full-backup`: apply_steps registry yedeği yerine tam prefix yedeği alır
static FULL_BACKUP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn apply_steps(
    steps: &[drip::install::Step],
    runner: &drip::install::Runner,
    prefix_path: &std::path::Path,
    yes: bool,
    no_backup: bool,
) -> anyhow::Result<bool> {
    use anyhow::bail;
    use drip::install::{self, Action};
    use drip::prefix::Prefix;
    let prefix = Prefix::new(prefix_path);
    let runner = runner.clone();
    let a_yes = yes;
    println!("\nInstall plan:");
    for (i, s) in steps.iter().enumerate() {
        match s.action {
            Action::DisableEdgeUpdate => println!("  {}. {}", i + 1, s.describe()),
            _ => println!("  {}. {} ({})  →  {}", i + 1, s.component.name, s.component.id, s.describe()),
        }
    }
    let runnable: Vec<_> = steps.iter().filter(|s| !matches!(s.action, Action::Unavailable(_))).collect();
    if !runnable.is_empty()
        && let Some(w) = install::plan_warning(&runner, &prefix)
    {
        println!("\nWARNING: {w}");
    }
    if runnable.is_empty() {
        println!("\nNo step can be installed.");
        return Ok(false);
    }

    // Prefix'te çalışan program varsa uyar
    let busy: Vec<_> = process::find_wine_processes(true)
        .into_iter()
        .filter(|p| !p.is_wineserver && p.prefix.as_deref() == Some(prefix_path))
        .filter(|p| p.windows_exe.as_deref().is_some_and(|e| !e.to_ascii_lowercase().starts_with("c:\\windows\\")))
        .collect();
    if !busy.is_empty() {
        println!("\nWARNING: programs are running in this prefix — closing them before installing is recommended:");
        for p in &busy {
            println!("  PID {}  {}", p.pid, p.windows_exe.as_deref().unwrap_or("?"));
        }
    }

    if !a_yes && !confirm(&format!("\nApply {} step(s)?", runnable.len()))? {
        println!("Cancelled, nothing was changed.");
        return Ok(false);
    }

    if !no_backup {
        let ids: Vec<&str> = runnable.iter().map(|s| s.component.id).collect();
        let full = FULL_BACKUP.load(std::sync::atomic::Ordering::Relaxed);
        let reason = format!("fix {}", ids.join(" "));
        let made = if full { full_backup(prefix_path, &reason) } else { drip::backup::create(prefix_path, &reason) };
        match made {
            Ok(b) => {
                let what = if full { "Whole-prefix backup" } else { "Registry backup" };
                println!("\n{what}: {}  (undo with: drip restore {})", b.dir.display(), b.name());
                let files: Vec<PathBuf> = runnable.iter().flat_map(|s| install::files_touched(s, &prefix)).collect();
                if let Err(e) = drip::backup::save_files(&b, &files) {
                    bail!("could not back up the files this changes: {e:#}\nPass --no-backup to install anyway.");
                }
                if !files.is_empty() {
                    println!("Files that change are backed up too ({}).", files.len());
                }
            }
            // Yedeksiz devam etmek kullanıcının kararı olmalı.
            Err(e) => bail!("could not back up the registry: {e:#}\nPass --no-backup to install anyway."),
        }
    }

    let mut results: Vec<(String, String)> = Vec::new();
    let mut all_ok = true;
    for s in &runnable {
        match s.action {
            Action::DisableEdgeUpdate => println!("\n=== Disabling the EdgeUpdate services…"),
            Action::DllOverrides(_) | Action::AppWinver { .. } => println!("\n=== Changing {} ({})…", s.component.name, s.component.id),
            _ => println!("\n=== Installing {} ({})…", s.component.name, s.component.id),
        }
        let res = install::execute(s, &runner, &prefix);
        // Registry önbelleğe alınmış olabilir: doğrulamayı diskten taze okuyarak yap.
        let fresh = Prefix::new(prefix_path);
        let check = install::verify_step(s, &fresh);
        let label = step_label(s);
        let status = match (res, check) {
            (Err(e), Some(true)) => format!("installed ✓ (the command failed but the component is in place: {e})"),
            (Err(e), _) => {
                all_ok = false;
                format!("FAILED: {e}")
            }
            (Ok(()), Some(true)) if matches!(s.action, Action::DisableEdgeUpdate) => "disabled ✓ (verified)".to_string(),
            (Ok(()), Some(true)) if matches!(s.action, Action::DllOverrides(_) | Action::AppWinver { .. }) => {
                "changed ✓ (verified)".to_string()
            }
            (Ok(()), Some(true)) => "installed ✓ (verified)".to_string(),
            (Ok(()), Some(false)) => {
                all_ok = false;
                "the command finished but the change is not in place ✗".to_string()
            }
            (Ok(()), None) => "command succeeded (no way to verify)".to_string(),
        };
        results.push((label, status));
    }
    println!("\nSummary:");
    for (label, st) in &results {
        println!("  {label}: {st}");
    }
    for s in steps.iter().filter(|s| matches!(s.action, Action::Unavailable(_))) {
        all_ok = false;
        println!("  {} ({}): {}", s.component.name, s.component.id, s.describe());
    }
    Ok(all_ok)
}
