<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/drip-wordmark-dark.png">
    <img src="assets/drip-wordmark.png" alt="DRIP" height="96">
  </picture>
</p>

<p align="center"><b>DRIP Repairs Incomplete Prefixes</b></p>

<p align="center">
  <b>English</b> · <a href="README.tr.md">Türkçe</a> · <a href="README.ru.md">Русский</a>
</p>

A Windows game or app under Wine or Proton opens to a black screen, a blank window or an error dialog. Often the cause is a missing runtime, such as WebView2, Visual C++, .NET or d3dx9.

DRIP finds the missing runtime. It reads the program's files without running it, or watches its error output while it runs. It also finds the program's Wine prefix and the Wine or Proton build that created that prefix. You confirm the plan, and DRIP installs the runtime with that same build.

<p align="center"><img src="docs/screenshots/results.png" alt="Scan result: one required component missing" width="760"></p>

## Features

- **Static scan.** DRIP reads the program's files without running it. It checks the import tables (including delay-loaded DLLs) and compares them against what the prefix really provides. It also detects:
  - .NET Framework and .NET Core
  - WebView2, including statically linked loaders
  - XNA
  - Unity plugins
  - installers that ship with the game
  - Wine Gecko (the HTML engine) for programs that show web pages or HTML help
  - broken DLL overrides: an installed runtime Wine ignores, or a DLL switched off
  - a program built for a newer Windows than the one Wine reports to it
  - a DXVK or vkd3d-proton version your graphics card cannot run (from DXVK's own log, the run log or the card's Vulkan version)
  - graphics card limits: a Direct3D feature level the card cannot provide, or a game that ran on the integrated/software GPU instead of the fast one
  - anti-cheat (EasyAntiCheat, BattlEye and kernel-level ones that never run under Wine), so a refused start is not blamed on a missing runtime
  - a DLL the program needs that sits in another folder of the game: the program is started from the wrong working directory
  - problems DRIP cannot fix, such as a 64-bit program in a 32-bit prefix or a missing Vulkan driver, are still listed with what to do
- **Log analysis.** DRIP turns these traces in a Wine/Proton log into components:
  - `not found` DLLs
  - unimplemented functions
  - the text of error dialogs (missing DLL/OCX, .NET versions, "requires Windows 10")
  - Wine Gecko, DXVK, vkd3d-proton and Vulkan errors
  - crashes on an illegal CPU instruction (usually a game that needs AVX/AVX2), checked against your CPU
  - pieces missing from Linux that Wine reports itself: GStreamer plugins (video), `ntlm_auth`, GnuTLS, 32-bit Vulkan, … with the package to install for your distribution
  - a game that refuses your graphics card: DRIP writes a `dxvk.conf` that reports another vendor, or picks the right card on PRIME laptops
- **Repairs, not just packages.** DLL overrides are fixed, and the Windows version is raised for that one program only (other programs in the prefix are not affected). If an installer would replace a DLL with an older version, DRIP puts the newer one back.
- **Prefix health.** `drip check` (or **Prefix health** in the app) looks over a whole prefix without a program: an older Wine than the prefix, missing Wine Mono/Gecko, broken overrides, the EdgeUpdate service that keeps Wine from exiting, a broken WebView2, low disk space, missing fonts (Arial, Chinese/Japanese/Korean), a low `vm.max_map_count` and Linux libraries the prefix needs.
- **Bug reports.** `drip bugreport` (or **Copy report** in the app) prints a Markdown summary of your system, graphics driver, Wine and the findings, with home paths hidden, ready to paste into an issue.
- **Update notice.** The app asks GitHub once a day whether a new version is out and tells you. It never installs anything by itself, sends nothing about you, and can be turned off in Settings.
- **Graphics layers.** DXVK (Direct3D 8–11) and vkd3d-proton (Direct3D 12) translate Direct3D to Vulkan. If an update broke a game on your graphics card, `drip graphics` (or the app) switches to an older version, or turns the layer off so Wine's own Direct3D is used (slower, but needs no Vulkan 1.3). Plain Wine prefixes get it in `system32`; for Steam, Lutris and other launchers that replace these files on every start, it goes next to the game. The old files are backed up.
- **Run wrapper.** `drip run -- %command%` watches a game launched from Steam, Lutris or Heroic and reports what is missing when the game exits.
- **Run and watch.** Press **Run and watch** after a scan (or use `drip launch game.exe`): DRIP starts the program with its own prefix and Wine, and when it closes shows what was missing, which error dialogs appeared and which file it crashed in (graphics layer, .NET, video, sound, a mod, the game itself …), with what to try next.
- **The right Wine.** DRIP always installs with the Wine or Proton that created the prefix. It reads that from:
  - Proton `config_info` (Steam and umu)
  - Bottles
  - Heroic
  - Lutris
- **Safe by default.** DRIP shows the plan and asks before changing anything. It backs up the registry before every install, and you can roll back with one click. For bigger changes you can back up the whole prefix instead.
- **Running apps.** Every Windows program started through Wine is scanned automatically.
- **WebView2 done right.** DRIP picks a WebView2 version that works with your Wine, and it never downgrades a profile. A downgrade would make WebView2 delete the app's saved data.

| | |
|---|---|
| ![Scan](docs/screenshots/scan.png) | ![Install plan](docs/screenshots/install-plan.png) |
| ![Dark theme](docs/screenshots/results-dark.png) | ![Settings](docs/screenshots/settings.png) |

## Install

### AppImage (recommended)

1. Download `DRIP-<version>-x86_64.AppImage` from the [releases page](https://github.com/lastlos/drip/releases).
2. Make it executable and start it:

   ```sh
   chmod +x DRIP-*-x86_64.AppImage
   ./DRIP-*-x86_64.AppImage                 # opens the app
   ./DRIP-*-x86_64.AppImage scan game.exe   # with arguments it works as the `drip` command
   ```

If you want the `drip` command in your terminal, link it:

```sh
mkdir -p ~/.local/bin
ln -s "$PWD/DRIP-0.2.0-x86_64.AppImage" ~/.local/bin/drip
```

> AppImages need FUSE 2. If the file does not start, install `libfuse2` (Debian/Ubuntu) or `fuse2` (Arch/Fedora). You can also run it without FUSE: `./DRIP-*.AppImage --appimage-extract-and-run`.

### Arch Linux

DRIP is not in the AUR yet. Until it is, build the package from the recipe in this repository:

```sh
git clone https://github.com/lastlos/drip.git
cd drip/packaging/aur
makepkg -si
```

### From source

You need Rust 1.88 or newer.

```sh
git clone https://github.com/lastlos/drip.git
cd drip
cargo build --release --features gui
install -Dm755 target/release/drip     ~/.local/bin/drip
install -Dm755 target/release/drip-gui ~/.local/bin/drip-gui   # keep both in the same folder
```

To build the AppImage yourself, put [appimagetool](https://github.com/AppImage/appimagetool) on your `PATH` and run `packaging/build-appimage.sh`. The file is written to `dist/`.

### What else you need

| Package | Used for |
|---|---|
| `wine` (or Proton through Steam, Lutris, Heroic or Bottles) | running the installers |
| `winetricks` | most components (Visual C++, DirectX, .NET …) |
| `protontricks` | installing into Steam (Proton) prefixes |
| `zenity` | the *Browse…* file dialogs in the app |
| `notify-send` (libnotify) | desktop notifications from `drip run` when no terminal is open |

WebView2 and Wine Mono do not need winetricks. DRIP downloads them itself and keeps them in a cache.

## Using the app

1. Open **Scan & fix**. Enter the path to the game's `.exe`, or the PID of a running program, and press **Scan**.
2. DRIP finds the prefix by itself. If it is not sure, it stops and asks. You can always set the prefix with **Choose the prefix myself**.
3. Check the result: **Required** components keep the program from starting, **Optional** ones only matter for some features.
4. Press **Install**. DRIP shows the plan, backs up the registry, installs the components and checks the result.

The other pages:
- **Prefix health:** pick a prefix (or one DRIP has seen programs run in) and check it as a whole. Repair the items you select, back up the whole prefix, or copy a report for a bug report.
- **Running:** Windows programs that are running right now, each scanned automatically.
- **Backups:** registry and whole-prefix backups, which you can restore here.
- **Last run:** the report from the last program started with **Run and watch** or `drip run`.
- **Settings:** backup folder, how many backups to keep, download cache, automatic scanning, update notice, dark theme.

The terminal button in the top bar shows the installer output exactly as it is printed.

The app is available in English, Turkish and Russian. It follows your system language; change it under **Settings → Language** or with `drip config language tr`. Scan details and installer output stay in English.

## Command line

| Command | What it does |
|---|---|
| `drip ps` | Lists running Wine processes with their prefix, Wine/Proton build and Steam AppID |
| `drip scan game.exe` / `drip scan <PID>` | Inspects a program without running it |
| `drip log steam-123.log` | Turns a Wine/Proton log into a list of missing components (`-` reads stdin) |
| `drip run -- <command>` | Starts a program, watches its error output and writes a report (`--cpus 4` shows the game fewer CPU cores; Proton builds only) |
| `drip launch game.exe` | Starts a program with its own prefix and Wine and watches it like `drip run` (`-- <args>` passes arguments; Steam games need `drip run` as launch option) |
| `drip check ~/pfx` | Checks a whole prefix without a program (`--fix` repairs what it can) |
| `drip bugreport game.exe` | Prints a Markdown summary for a bug report (`--prefix ~/pfx` for a prefix, `--last` for the last run) |
| `drip fix game.exe` | Shows what is missing, asks, backs up the registry, installs and checks |
| `drip fix --last` | Installs what the last `drip run` found missing |
| `drip fix -c webview2 --prefix ~/pfx` | Installs a single component (`drip fix --list` shows all of them) |
| `drip graphics game.exe` | Shows the DXVK / vkd3d-proton in use, the graphics card's Vulkan version and whether they fit |
| `drip graphics game.exe --dxvk 1.10.3` | Switches DXVK (`--vkd3d 2.8` for vkd3d-proton, `wine` turns either off; old DLLs are backed up; `--list` shows versions) |
| `drip restore --prefix ~/pfx` | Restores the registry (and DLLs replaced by `drip graphics`) from before the last change (`--list` shows all backups) |
| `drip backup --prefix ~/pfx` | Backs up a prefix's registry by hand (`--full` backs up every file of the prefix) |
| `drip config [KEY [VALUE]]` | Shows or changes settings (the same file the app uses) |

### Use with launchers

`drip run` passes the program's error output through and returns its exit code. By default it sets `WINEDEBUG=fixme-all,+msgbox,+loaddll`, so the log also has the text of error dialogs and the list of loaded DLLs (that list is written to the log only, not to the terminal).

| Launcher | Setting |
|---|---|
| Steam | Game → Properties → Launch options: `drip run -- %command%` |
| Lutris | Configure → System options → Command prefix: `drip run --` |
| Heroic | Game settings → Advanced → Wrapper command: `drip`, arguments: `run --` |
| Plain Wine | `drip run -- wine game.exe` |

When the game exits, run `drip fix --last` or open **Last run** in the app.

### How does DRIP find the prefix?

It works with any Wine setup, without launcher-specific configuration:

1. The `.exe` is inside a prefix (`drive_c/...`).
2. The game is in a Steam library: `compatdata/<appid>/pfx`.
3. The program was **seen running**. Each time DRIP sees a running Windows program (the Running page, `drip ps` or `drip run`), it remembers which prefix and which Wine ran that `.exe`. Start the game once, from any launcher or plain `wine`, and DRIP knows its prefix from then on.
4. Lutris game settings, `WINEPREFIX`, and finally `~/.wine`.

You can always choose the prefix yourself (`--prefix`, or **Choose the prefix myself** in the app).

### Which Wine is used for installing?

The Wine or Proton that created the prefix, chosen in this order:

1. `--wine`, the Wine of the process if you gave a PID, or the Wine that was seen running the program in that prefix
2. `protontricks <appid>` for Steam prefixes (`compatdata/<appid>/pfx`)
3. The build recorded by the launcher: Proton `config_info` (Steam, umu), Bottles `bottle.yml`, Heroic and Lutris game settings
4. `wine` from your `PATH`

If the location of the `.exe` and `WINEPREFIX` point to different prefixes, DRIP stops and asks for `--prefix`.

## Safety

- Nothing changes before you confirm (`-y` skips the question on the command line).
- Before installing, DRIP copies `system.reg`, `user.reg` and `userdef.reg` to `~/.local/state/depfinder/yedekler/`. `restore` brings the registry back, but it does not delete files that were installed.
- `--full-backup` (for `fix`, `check` and `graphics`) or `drip backup --full` saves the whole prefix as a `.tar.zst` instead (at most 2 per prefix). Restoring one puts the prefix back exactly; the current prefix is not deleted but moved next to it as `.<name>.drip-old-<time>`.
- If a program is running in the prefix, `fix` warns you and `restore` refuses to run.

## Files

| Path | Contents |
|---|---|
| `~/.config/depfinder/config` | settings |
| `~/.local/state/depfinder/yedekler/` | registry backups |
| `~/.local/state/depfinder/runs/` | logs and reports from `drip run` |
| `~/.local/state/depfinder/seen` | which prefix each program was seen running in |
| `~/.cache/depfinder/downloads/` | downloaded installers |

## License

[MIT](LICENSE)
