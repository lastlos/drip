//! depfinder masaüstü arayüzü (egui/eframe 0.38).
//!
//! İş mantığı kütüphanede: tarama/çözümleme doğrudan çağrılır; kurulum ve geri alma ise
//! `drip` CLI'sı alt süreç olarak çalıştırılıp çıktısı canlı gösterilir (yedek, doğrulama,
//! sürüm kuralları ve zaman sınırları CLI ile birebir aynı kalsın diye).
//!
//! Gizli test ortam değişkenleri:
//!   DEPFINDER_GUI_SCREENSHOT=<png>  iş bitince pencerenin görüntüsünü yazar ve kapanır
//!   DEPFINDER_GUI_TAB=running|scan|last|backups|settings
//!   DEPFINDER_GUI_TARGET=<exe|pid>  açılışta tarar (Scan sayfası)
//!   DEPFINDER_GUI_PREFIX=<prefix>   tarama için prefix
//!   DEPFINDER_GUI_AUTO=run|live     tarama bitince "Run and watch"a bas (live: görüntü program çalışırken)
//!   DEPFINDER_GUI_AUTO=plan|install tarama bitince "Install"a bas (install: onayla da)
//!   DEPFINDER_GUI_THEME=light|dark   ayardaki temayı geçersiz kılar
//!   DEPFINDER_GUI_LANG=en|tr|ru      ayardaki dili geçersiz kılar
//!   DEPFINDER_GUI_TERMINAL=1         terminal paneli açık başlar
//!   DEPFINDER_GUI_SIZE=1800x1000     pencere boyutu

mod i18n;

use drip::install::{self, Action};
use drip::prefix::Prefix;
use drip::process::{self, WineProcess};
use drip::scan::{Certainty, ScanReport};
use drip::config::Config;
use drip::{backup, runner, target};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Stroke, Vec2};
use egui_phosphor::regular as icon;
use i18n::{t, tf};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------- tema
//
// Swiss stil: bej zemin, logodaki siyah, şarap kırmızısı vurgu; çizgi yok, bölümler yumuşak dolgulu
// bloklar; köşesiz düğmeler. Koyu temada yalnızca zemin ve yazı
// renkleri yer değiştirir (şarap kırmızısı küçük yazıda okunabilsin diye biraz açılır).

#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    ink: Color32,
    muted: Color32,
    /// ince ayırıcılar ve kutu kenarları
    faint: Color32,
    /// fare üstü / seçili satır zemini
    hover: Color32,
    code_bg: Color32,
    /// düğme dolgusu (iki temada aynı şarap kırmızısı)
    wine: Color32,
    /// şarap kırmızısı yazı
    wine_text: Color32,
    ok: Color32,
    warn: Color32,
}

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xf2, 0xeb, 0xe1),
    ink: Color32::from_rgb(0x1d, 0x16, 0x18),
    muted: Color32::from_rgb(0x6d, 0x62, 0x5a),
    faint: Color32::from_rgb(0xcf, 0xc4, 0xb6),
    hover: Color32::from_rgb(0xe8, 0xde, 0xd1),
    code_bg: Color32::from_rgb(0xe9, 0xe0, 0xd4),
    wine: Color32::from_rgb(0x8c, 0x1c, 0x3a),
    wine_text: Color32::from_rgb(0x8c, 0x1c, 0x3a),
    ok: Color32::from_rgb(0x2c, 0x6a, 0x3e),
    warn: Color32::from_rgb(0x8f, 0x5c, 0x08),
};

const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x1d, 0x16, 0x18),
    ink: Color32::from_rgb(0xf2, 0xeb, 0xe1),
    muted: Color32::from_rgb(0xa7, 0x9c, 0x92),
    faint: Color32::from_rgb(0x45, 0x3b, 0x3d),
    hover: Color32::from_rgb(0x2a, 0x21, 0x24),
    code_bg: Color32::from_rgb(0x15, 0x10, 0x12),
    wine: Color32::from_rgb(0x8c, 0x1c, 0x3a),
    wine_text: Color32::from_rgb(0xd9, 0x5d, 0x79),
    ok: Color32::from_rgb(0x8f, 0xc9, 0x9c),
    warn: Color32::from_rgb(0xe3, 0xb2, 0x55),
};

static DARK_THEME: AtomicBool = AtomicBool::new(false);

fn pal() -> Palette {
    if DARK_THEME.load(Ordering::Relaxed) { DARK } else { LIGHT }
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn setup_fonts(ctx: &egui::Context) {
    // Swiss: Nimbus Sans (Helvetica karşılığı, urw-base35); yoksa Inter, o da yoksa egui varsayılanı.
    // DejaVu Sans geniş glif kapsamı için yedek (→ ✓ gibi karakterler).
    let mut fonts = egui::FontDefinitions::default();
    let mut load = |name: &str, paths: &[&str]| -> bool {
        for p in paths {
            if let Ok(bytes) = std::fs::read(p) {
                let mut data = egui::FontData::from_owned(bytes);
                // Nimbus Sans satırda yüksek oturuyor: yazı ikonlardan ve logodan yukarıda kalıyordu
                if p.contains("NimbusSans") {
                    data.tweak.y_offset_factor = 0.12;
                }
                fonts.font_data.insert(name.into(), data.into());
                return true;
            }
        }
        false
    };
    let regular = load(
        "sans",
        &[
            // Debian/Ubuntu, Fedora, Arch (gsfonts)
            "/usr/share/fonts/opentype/urw-base35/NimbusSans-Regular.otf",
            "/usr/share/fonts/urw-base35/NimbusSans-Regular.otf",
            "/usr/share/fonts/gsfonts/NimbusSans-Regular.otf",
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        ],
    );
    let heavy = load(
        "sans-bold",
        &[
            "/usr/share/fonts/opentype/urw-base35/NimbusSans-Bold.otf",
            "/usr/share/fonts/urw-base35/NimbusSans-Bold.otf",
            "/usr/share/fonts/gsfonts/NimbusSans-Bold.otf",
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        ],
    );
    let mono = load(
        "mono",
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        ],
    );
    let dejavu = load(
        "dejavu",
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ],
    );
    {
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        if dejavu {
            prop.insert(0, "dejavu".into());
        }
        if regular {
            prop.insert(0, "sans".into());
        }
    }
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    let mut b = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if heavy {
        b.insert(0, "sans-bold".into());
    }
    fonts.families.insert(bold(), b);
    // İkonlar Unicode özel kullanım alanında; metin fontlarının da orada glifleri var, Phosphor'da
    // ise (ligatür için) a-z harfleri → Phosphor yalnızca kendi ailesinde; ikonlar `job()` ile çizilir.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    // Phosphor glifleri yazının yanında aşağıda kalıyor → yukarı kaydır (pencere düğmeleri bunu telafi eder)
    if let Some(data) = fonts.font_data.get("phosphor") {
        let mut d = (**data).clone();
        d.tweak.y_offset_factor = ICON_Y_OFFSET;
        fonts.font_data.insert("phosphor".into(), d.into());
    }
    for fam in [FontFamily::Proportional, bold()] {
        fonts.families.entry(fam).or_default().retain(|n| n != "phosphor");
    }
    fonts.families.insert(icons(), vec!["phosphor".into()]);
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    DARK_THEME.store(dark, Ordering::Relaxed);
    let p = pal();
    ctx.global_style_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles = [
            (Heading, FontId::new(30.0, bold())),
            (Body, FontId::new(15.0, FontFamily::Proportional)),
            (Button, FontId::new(15.0, FontFamily::Proportional)),
            (Small, FontId::new(12.5, FontFamily::Proportional)),
            (Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = Vec2::new(10.0, 8.0);
        s.spacing.button_padding = Vec2::new(18.0, 11.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.icon_width = 18.0;
        s.spacing.icon_width_inner = 10.0;
        let v = &mut s.visuals;
        *v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.bg;
        v.window_fill = p.bg;
        v.window_stroke = Stroke::new(2.0, p.ink);
        v.window_corner_radius = CornerRadius::ZERO;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.extreme_bg_color = p.bg;
        v.text_edit_bg_color = Some(p.bg);
        v.faint_bg_color = p.hover;
        v.override_text_color = Some(p.ink);
        v.selection.bg_fill = p.wine.gamma_multiply(0.35);
        // odaktaki metin alanı: şarap kırmızısı kenar
        v.selection.stroke = Stroke::new(2.0, p.wine);
        v.hyperlink_color = p.wine_text;
        v.slider_trailing_fill = true;
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::ZERO;
            w.fg_stroke = Stroke::new(1.5, p.ink);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.faint);
        v.widgets.noninteractive.bg_fill = p.bg;
        v.widgets.inactive.weak_bg_fill = p.bg;
        v.widgets.inactive.bg_fill = p.bg;
        // metin alanları ve onay kutuları düğmelerle aynı kalın, koyu kenarı taşısın
        v.widgets.inactive.bg_stroke = Stroke::new(2.0, p.ink);
        v.widgets.hovered.weak_bg_fill = p.hover;
        v.widgets.hovered.bg_fill = p.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(2.0, p.ink);
        v.widgets.hovered.expansion = 0.0;
        v.widgets.active.weak_bg_fill = p.hover;
        v.widgets.active.bg_fill = p.hover;
        v.widgets.active.bg_stroke = Stroke::new(2.0, p.ink);
        v.widgets.active.expansion = 0.0;
        v.widgets.open.bg_stroke = Stroke::new(2.0, p.ink);
    });
}

// ---------------------------------------------------------------------- küçük bileşenler

/// Phosphor ikonlarının dikey kaydırması (yazı boyunun oranı; eksi = yukarı).
const ICON_Y_OFFSET: f32 = -0.22;

fn icons() -> FontFamily {
    FontFamily::Name("phosphor".into())
}

fn is_icon(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// Metni çizer; içindeki Phosphor ikonları (özel kullanım alanı) ikon fontuyla.
fn job(text: &str, size: f32, color: Color32, family: FontFamily) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::default();
    let mut buf = String::new();
    let mut buf_icon = false;
    let flush = |j: &mut egui::text::LayoutJob, buf: &mut String, icon: bool| {
        if !buf.is_empty() {
            let fam = if icon { icons() } else { family.clone() };
            j.append(buf, 0.0, egui::TextFormat::simple(FontId::new(size, fam), color));
            buf.clear();
        }
    };
    for c in text.chars() {
        if is_icon(c) != buf_icon {
            flush(&mut j, &mut buf, buf_icon);
            buf_icon = is_icon(c);
        }
        buf.push(c);
    }
    flush(&mut j, &mut buf, buf_icon);
    j
}

fn glyph(g: &str, size: f32, color: Color32) -> RichText {
    RichText::new(g).size(size).color(color).family(icons())
}

/// Bölüm: kenarsız, zeminden bir ton koyu blok.
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal().hover)
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Tıklanabilir kart: üzerine gelince koyulaşır.
fn click_card(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let id = egui::Id::unique(id);
    let hot = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let fill = if hot { pal().hover.gamma_multiply(1.8) } else { pal().hover };
    let inner = egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let r = ui.interact(inner.response.rect, id, egui::Sense::click());
    ui.ctx().data_mut(|d| d.insert_temp(id, r.hovered()));
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// Durum etiketi: kutusuz, kalın renkli yazı.
fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(job(&tl(text), 13.0, color, bold()));
}

/// Başında ikon olabilen metni çevirir: "✓  All good" → "✓  Sorun yok".
fn tl(text: &str) -> String {
    let rest = text.trim_start_matches(|c: char| is_icon(c) || c == ' ');
    let head = &text[..text.len() - rest.len()];
    format!("{head}{}", t(rest))
}

/// Düğme yazısı: ikonlar atılır (Swiss konseptte düğmeler yalnızca yazı).
fn button_text(text: String) -> String {
    text.chars().filter(|c| !is_icon(*c)).collect::<String>().trim().to_string()
}

/// Köşesiz, ikonsuz düğme (Swiss).
/// Düğme ve metin alanlarının ortak yüksekliği: yan yana durunca kenarları hizalı olsun.
const CONTROL_H: f32 = 42.0;

/// Tek satırlık metin alanı; düğmelerle aynı yükseklikte, yazı dikeyde ortalı.
fn text_field(ui: &mut egui::Ui, buf: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add_sized(
        Vec2::new(width, CONTROL_H),
        egui::TextEdit::singleline(buf).hint_text(t(hint)).align(egui::Align2::LEFT_CENTER).margin(Margin::symmetric(12, 0)),
    )
}

fn flat_button(ui: &mut egui::Ui, enabled: bool, text: String, filled: bool) -> egui::Response {
    let p = pal();
    let text = t(&button_text(text)).to_string();
    let col = match (filled, enabled) {
        (true, _) => LIGHT.bg,
        (false, true) => p.ink,
        (false, false) => p.muted,
    };
    let galley = ui.painter().layout_job(job(&text, 15.0, col, bold()));
    let size = Vec2::new(galley.size().x + 36.0, CONTROL_H);
    let (rect, r) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let hot = enabled && r.hovered();
    let painter = ui.painter();
    if filled {
        let fill = match (enabled, hot) {
            (false, _) => p.wine.gamma_multiply(0.4),
            (true, true) => Color32::from_rgb(0x74, 0x15, 0x2f),
            (true, false) => p.wine,
        };
        painter.rect_filled(rect, 0.0, fill);
    } else {
        if hot {
            painter.rect_filled(rect, 0.0, p.hover);
        }
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0, col), egui::StrokeKind::Inside);
    }
    let pos = rect.center() - galley.size() / 2.0;
    painter.galley(pos, galley, col);
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

fn primary(ui: &mut egui::Ui, enabled: bool, text: impl Into<String>) -> egui::Response {
    flat_button(ui, enabled, text.into(), true)
}

fn secondary(ui: &mut egui::Ui, enabled: bool, text: impl Into<String>) -> egui::Response {
    flat_button(ui, enabled, text.into(), false)
}

fn title(ui: &mut egui::Ui, text: &str, subtitle: &str) {
    ui.label(RichText::new(t(text)).heading());
    if !subtitle.is_empty() {
        ui.label(RichText::new(t(subtitle)).color(pal().muted));
    }
    ui.add_space(14.0);
}

fn muted(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.label(job(&tl(&text.into()), 14.0, pal().muted, FontFamily::Proportional))
}

fn empty_state(ui: &mut egui::Ui, _icon_char: &str, head: &str, hint: &str) {
    ui.add_space(40.0);
    ui.label(RichText::new(t(head)).size(24.0).family(bold()));
    ui.add_space(4.0);
    ui.label(RichText::new(t(hint)).color(pal().muted));
}

/// Durum bildirimi: hafif renkli zemin, kalın başlık, soluk açıklama.
fn banner(ui: &mut egui::Ui, color: Color32, icon_char: &str, head: &str, body: &str) {
    egui::Frame::new().fill(color.gamma_multiply(0.10)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(glyph(icon_char, 22.0, color));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(t(head)).size(17.0).family(bold()).color(color));
                if !body.is_empty() {
                    ui.label(RichText::new(t(body)).color(pal().muted));
                }
            });
        });
    });
}

// ---------------------------------------------------------------------- uygulama durumu

/// Tarama sayfasının adımları (antivirüs akışı gibi tek ekran tek iş).
#[derive(PartialEq, Clone, Copy)]
enum Stage {
    Pick,
    Results,
    Installing,
    Done,
    /// "Run and watch": program çalışıyor / kapandı, raporu
    Running,
    Report,
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Running,
    Scan,
    LastRun,
    Backups,
    Settings,
    Health,
}

/// Prefix sağlığı sonucu (check::check) ve seçili onarımlar
struct HealthView {
    report: drip::check::HealthReport,
    selected: Vec<(&'static str, bool)>,
    wine: Option<PathBuf>,
    /// "Copy report" metni (wine --version çağırdığı için iş parçacığında hazırlanır)
    report_md: String,
}

struct ScanView {
    target: target::Target,
    report: ScanReport,
    runner: String,
    selected: Vec<(&'static str, bool)>,
    /// Grafik katmanları (DXVK, vkd3d-proton): yalnızca programla ilgili olanlar
    gfx: Vec<GfxRow>,
    report_md: String,
}

/// "Run and watch" sonucu
struct RunView {
    report: drip::log::Report,
    target: target::Target,
    exit: String,
    /// (bileşen, seçili, zaten kurulu)
    comps: Vec<(&'static drip::rules::Component, bool, bool)>,
    report_md: String,
}

struct GfxRow {
    layer: drip::gfx::Layer,
    /// Programın kullandığı sürüm: None = kullanılmıyor (Wine'ın kendisi), Some(None) = var ama sürüm bilinmiyor
    current: Option<Option<String>>,
    /// Tarama bu katmanı uyumsuz buldu
    flagged: bool,
    /// Elle seçilen sürüm (gfx::WINE_OWN: kapat)
    pick: String,
}

/// Onay penceresindeki plan: adımlar ve (kurulumu engellemeyen) uyarı.
#[derive(Clone)]
struct PlanText {
    steps: Vec<String>,
    warning: Option<String>,
}

enum Msg {
    Scanned { key: String, result: Result<Box<ScanView>, String> },
    Plan(Result<PlanText, String>),
    Health(Result<Box<HealthView>, String>),
    Copy(String),
    RunReport(Result<Box<RunView>, String>),
    Update(Result<Option<String>, String>),
    Log(String),
    JobDone { ok: bool },
}

#[derive(Clone)]
enum Confirm {
    /// full: kurulumdan önce tam prefix yedeği (`--full-backup`)
    Install { args: Vec<String>, plan: Option<Result<PlanText, String>>, busy: Vec<String>, full: bool },
    Restore { name: String, prefix: PathBuf, full: bool },
    FixLast,
    /// Daha yeni bir Wine prefix'i güncelleyecek: başlatmadan önce sor
    Launch { target: target::Target, warning: String },
    /// Steam oyunu: buradan başlatılamaz, başlatma seçeneğini göster
    SteamOption,
}

#[derive(Clone)]
enum AutoScan {
    Running,
    Done { missing: usize, required: usize },
    Failed(String),
}

struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
    page: Page,

    procs: Vec<WineProcess>,
    procs_at: Option<Instant>,
    show_system: bool,
    auto: HashMap<u32, AutoScan>,
    auto_views: HashMap<u32, Box<ScanView>>,

    exe_input: String,
    prefix_input: String,
    show_advanced: bool,
    scanning: bool,
    view: Option<Box<ScanView>>,
    /// her yeni sonuçta artar → sonuç listesinin kaydırması başa döner
    view_gen: u64,
    scan_error: Option<String>,

    confirm: Option<Confirm>,
    job_running: bool,
    job_log: Vec<String>,
    job_title: String,
    job_result: Option<bool>,
    terminal_open: bool,
    stage: Stage,
    /// kurulmakta olan bileşenlerin adları (kurulum ekranı için)
    install_names: Vec<String>,
    show_wine_debug: bool,
    rescan_after_job: Option<(String, Option<PathBuf>)>,

    backups: Vec<backup::Backup>,
    /// düzenlenen ayarlar ve diskteki hâli
    settings: Config,
    settings_saved: Config,
    settings_msg: Option<Result<String, String>>,
    last_run: Option<(HashMap<String, String>, String)>,

    health_input: String,
    health_checking: bool,
    health: Option<Box<HealthView>>,
    health_error: Option<String>,
    /// iş bitince prefix yeniden denetlensin
    health_after_job: bool,
    known_prefixes: Vec<PathBuf>,
    /// "Copied" geri bildirimi
    copied_at: Option<Instant>,

    run_view: Option<Box<RunView>>,
    run_target: Option<target::Target>,
    run_error: Option<String>,
    run_started: Option<Instant>,
    /// rapor hazırlanıyor
    run_loading: bool,
    /// yeni DRIP sürümü (numara) ve elle denetimin sonucu
    update: Option<String>,
    update_checking: bool,
    update_msg: Option<Result<String, String>>,

    screenshot: Option<PathBuf>,
    frames: u32,
    auto_click: Option<String>,
    /// test: ekran görüntüsü program çalışırken alınsın
    live_shot: bool,
    logo_light: egui::TextureHandle,
    logo_dark: egui::TextureHandle,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        setup_fonts(ctx);
        let settings = Config::load();
        let dark = match std::env::var("DEPFINDER_GUI_THEME").as_deref() {
            Ok("dark") => true,
            Ok("light") => false,
            _ => settings.dark_theme,
        };
        apply_theme(ctx, dark);
        i18n::set(&std::env::var("DEPFINDER_GUI_LANG").unwrap_or_else(|_| settings.language.clone()));
        let (tx, rx) = channel();
        let mut app = App {
            tx,
            rx,
            ctx: ctx.clone(),
            page: Page::Running,
            procs: Vec::new(),
            procs_at: None,
            show_system: false,
            auto: HashMap::new(),
            auto_views: HashMap::new(),
            exe_input: String::new(),
            prefix_input: String::new(),
            show_advanced: false,
            scanning: false,
            view: None,
            view_gen: 0,
            scan_error: None,
            confirm: None,
            job_running: false,
            job_log: Vec::new(),
            job_title: String::new(),
            job_result: None,
            terminal_open: std::env::var_os("DEPFINDER_GUI_TERMINAL").is_some(),
            stage: Stage::Pick,
            install_names: Vec::new(),
            show_wine_debug: false,
            rescan_after_job: None,
            backups: Vec::new(),
            settings: Config { dark_theme: dark, ..settings.clone() },
            settings_saved: Config { dark_theme: dark, ..settings },
            settings_msg: None,
            last_run: None,
            health_input: String::new(),
            health_checking: false,
            health: None,
            health_error: None,
            health_after_job: false,
            known_prefixes: Vec::new(),
            copied_at: None,
            run_view: None,
            run_target: None,
            run_error: None,
            run_started: None,
            run_loading: false,
            update: None,
            update_checking: false,
            update_msg: None,
            screenshot: std::env::var_os("DEPFINDER_GUI_SCREENSHOT").map(PathBuf::from),
            frames: 0,
            auto_click: std::env::var("DEPFINDER_GUI_AUTO").ok(),
            live_shot: false,
            logo_light: load_png(ctx, "logo-light", include_bytes!("../../../assets/drip-wordmark.png")),
            logo_dark: load_png(ctx, "logo-dark", include_bytes!("../../../assets/drip-wordmark-dark.png")),
        };
        app.page = match std::env::var("DEPFINDER_GUI_TAB").as_deref() {
            Ok("scan") => Page::Scan,
            Ok("last") => Page::LastRun,
            Ok("backups") => Page::Backups,
            Ok("settings") => Page::Settings,
            Ok("health") => Page::Health,
            _ => Page::Running,
        };
        app.reload_known_prefixes();
        if let Ok(p) = std::env::var("DEPFINDER_GUI_PREFIX") {
            app.health_input = p.clone();
            app.prefix_input = p;
            app.show_advanced = true;
            if app.page == Page::Health {
                app.start_health_check();
            }
        }
        if let Ok(t) = std::env::var("DEPFINDER_GUI_TARGET") {
            app.exe_input = t;
            app.page = Page::Scan;
            app.start_scan();
        }
        app.reload_backups();
        app.reload_last_run();
        if app.settings_saved.check_updates {
            app.check_update(false);
        }
        app
    }

    // ------------------------------------------------------------------ arka plan işleri

    fn spawn_scan(&self, key: String, target_str: String, prefix: Option<PathBuf>) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = scan_target(&target_str, prefix).map(Box::new);
            let _ = tx.send(Msg::Scanned { key, result });
            ctx.request_repaint();
        });
    }

    fn start_scan(&mut self) {
        let t = self.exe_input.trim().to_string();
        if t.is_empty() {
            return;
        }
        let pfx = Some(self.prefix_input.trim()).filter(|s| !s.is_empty()).map(PathBuf::from);
        self.scanning = true;
        self.scan_error = None;
        self.spawn_scan("manual".into(), t, pfx);
    }

    /// Seçici için bilinen prefix'ler: çalışırken görülenler, çalışan süreçlerinki, ~/.wine
    fn reload_known_prefixes(&mut self) {
        let mut v: Vec<PathBuf> = Vec::new();
        let mut add = |p: PathBuf| {
            let c = backup::canonical_prefix(&p);
            if c.join("system.reg").is_file() && !v.contains(&c) {
                v.push(c);
            }
        };
        for p in self.procs.iter().filter_map(|p| p.prefix.clone()) {
            add(p);
        }
        for p in drip::seen::prefixes() {
            add(p);
        }
        if let Some(h) = std::env::var_os("HOME") {
            add(PathBuf::from(h).join(".wine"));
        }
        self.known_prefixes = v;
    }

    fn start_health_check(&mut self) {
        let p = self.health_input.trim().to_string();
        if p.is_empty() {
            return;
        }
        self.health_checking = true;
        self.health_error = None;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<Box<HealthView>, String> {
                let prefix = PathBuf::from(&p);
                if !prefix.join("system.reg").is_file() {
                    return Err(tf("{} is not a Wine prefix (no system.reg).", &[&p]));
                }
                // prefix'i hangi wine'ın çalıştırdığı biliniyorsa (DRIP görmüşse) o; yoksa choose_runner arar
                let wine = drip::seen::wine_for_prefix(&prefix);
                let src = if wine.is_some() { "the Wine this prefix last ran with" } else { "" };
                let runner = install::choose_runner(&prefix, wine.clone(), src).ok();
                let report = drip::check::check(&prefix, runner.as_ref()).map_err(|e| format!("{e:#}"))?;
                let selected = report.components().iter().map(|(c, cert)| (c.id, *cert == Certainty::Certain)).collect();
                let report_md = drip::bugreport::markdown(&drip::bugreport::Subject::Health(&report), &prefix, wine.as_deref());
                Ok(Box::new(HealthView { report, selected, wine, report_md }))
            })();
            let _ = tx.send(Msg::Health(res));
            ctx.request_repaint();
        });
    }

    /// Son çalıştırmanın raporu: logu yeniden çözümler (iş parçacığında; wine --version da çağrılır)
    fn copy_last_run_report(&self, log: PathBuf, prefix: PathBuf, exe: Option<PathBuf>) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let text = match runner::analyze_log(&log, exe.as_deref()) {
                Ok(rep) => drip::bugreport::markdown(&drip::bugreport::Subject::Log { report: &rep, log: Some(&log) }, &prefix, None),
                Err(e) => format!("{e:#}"),
            };
            let _ = tx.send(Msg::Copy(text));
            ctx.request_repaint();
        });
    }

    /// Yeni DRIP sürümü var mı (GitHub; günde en çok bir kez, `force`: elle)
    fn check_update(&mut self, force: bool) {
        self.update_checking = force;
        self.update_msg = None;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Update(drip::update::check(force).map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// Taranan programı kendi prefix'i ve wine'ıyla başlatır; engel ya da uyarı varsa önce onu gösterir.
    fn ask_run(&mut self, target: target::Target) {
        self.run_error = None;
        if install::steam_appid_of(&target.prefix).is_some() {
            self.confirm = Some(Confirm::SteamOption);
            return;
        }
        match drip::launch::plan(&target, &[]) {
            Err(e) => self.run_error = Some(format!("{e:#}")),
            Ok(l) => match l.warning {
                Some(warning) => self.confirm = Some(Confirm::Launch { target, warning }),
                None => self.start_run(target),
            },
        }
    }

    fn start_run(&mut self, target: target::Target) {
        let mut args = vec!["launch".to_string(), "--quiet".into(), "--yes".into(), "--prefix".into(), target.prefix.display().to_string()];
        if let Some(w) = &target.wine {
            args.push("--wine".into());
            args.push(w.display().to_string());
        }
        args.push(target.exe.display().to_string());
        self.run_target = Some(target);
        self.run_view = None;
        self.run_error = None;
        self.run_started = Some(Instant::now());
        self.rescan_after_job = None;
        self.stage = Stage::Running;
        self.run_cli("Watching", args);
    }

    /// Program kapandı: logu çözümle (iş parçacığında). Log yenilenmediyse program hiç başlamamıştır.
    fn load_run_report(&mut self) {
        let old_log = self.last_run.as_ref().and_then(|(kv, _)| kv.get("log").cloned());
        self.reload_last_run();
        let Some(target) = self.run_target.clone() else { return };
        let kv = self.last_run.as_ref().map(|(kv, _)| kv.clone()).unwrap_or_default();
        let log = kv.get("log").cloned().filter(|l| !l.is_empty() && Some(l) != old_log.as_ref());
        let Some(log) = log.map(PathBuf::from) else {
            let last = self.job_log.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
            self.run_error = Some(last);
            self.stage = Stage::Results;
            return;
        };
        self.run_loading = true;
        let exit = kv.get("exit").cloned().unwrap_or_default();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let res = runner::analyze_log(&log, Some(&target.exe)).map_err(|e| format!("{e:#}")).map(|report| {
                let pfx = Prefix::new(&target.prefix);
                let comps = report
                    .detections
                    .iter()
                    .map(|d| {
                        let there = install::verify(d.component, &pfx) == Some(true);
                        (d.component, !there, there)
                    })
                    .collect();
                let subject = drip::bugreport::Subject::Log { report: &report, log: Some(&log) };
                let report_md = drip::bugreport::markdown(&subject, &target.prefix, target.wine.as_deref());
                Box::new(RunView { report, target, exit, comps, report_md })
            });
            let _ = tx.send(Msg::RunReport(res));
            ctx.request_repaint();
        });
    }

    /// Seçilen bileşenler için kurulum planı penceresini açar (tarama ve çalıştırma sonucu ortak).
    fn ask_install(&mut self, comps: Vec<&'static drip::rules::Component>, target: &target::Target) {
        let ids: Vec<&'static str> = comps.iter().map(|c| c.id).collect();
        let mut args = vec!["fix".to_string()];
        for id in &ids {
            args.push("--component".into());
            args.push((*id).into());
        }
        args.push("--prefix".into());
        args.push(target.prefix.display().to_string());
        // Windows sürümü ve DXVK onarımı programa özeldir
        args.push("--exe".into());
        args.push(target.exe.display().to_string());
        if let Some(w) = &target.wine {
            args.push("--wine".into());
            args.push(w.display().to_string());
        }
        args.push("--yes".into());
        let busy = busy_in_prefix(&self.procs, &target.prefix);
        self.rescan_after_job = Some((self.exe_input.clone(), Some(target.prefix.clone())));
        self.install_names = comps.iter().map(|c| c.name.to_string()).collect();
        self.confirm = Some(Confirm::Install { args, plan: None, busy, full: false });
        self.compute_plan(ids, target.prefix.clone(), target.wine.clone(), Some(target.exe.clone()));
    }

    fn copy_text(&mut self, text: String) {
        self.ctx.copy_text(text);
        self.copied_at = Some(Instant::now());
    }

    /// "Copy report" düğmesi; kopyalandıktan sonra 2 sn "Copied"
    fn copy_label(&self) -> &'static str {
        if self.copied_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { "Copied" } else { "Copy report" }
    }

    fn run_cli(&mut self, title: &str, args: Vec<String>) {
        self.job_running = true;
        self.job_result = None;
        self.job_title = title.to_string();
        self.job_log = vec![format!("$ drip {}", args.join(" "))];
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let child = Command::new(cli_path())
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            let mut child = match child {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(Msg::Log(format!("could not start drip: {e}")));
                    let _ = tx.send(Msg::JobDone { ok: false });
                    ctx.request_repaint();
                    return;
                }
            };
            let pipes: Vec<Box<dyn Read + Send>> =
                vec![Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
            let readers: Vec<_> = pipes
                .into_iter()
                .map(|p| {
                    let tx = tx.clone();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        for line in BufReader::new(p).split(b'\n').map_while(Result::ok) {
                            let line = String::from_utf8_lossy(&line);
                            // ilerleme çubukları \r ile kendi üstüne yazar: son parçayı al
                            let last = line.rsplit('\r').find(|s| !s.trim().is_empty()).unwrap_or("");
                            if !last.trim().is_empty() {
                                let _ = tx.send(Msg::Log(last.trim_end().to_string()));
                                ctx.request_repaint();
                            }
                        }
                    })
                })
                .collect();
            for r in readers {
                let _ = r.join();
            }
            let ok = child.wait().map(|s| s.success()).unwrap_or(false);
            let _ = tx.send(Msg::JobDone { ok });
            ctx.request_repaint();
        });
    }

    fn compute_plan(&self, ids: Vec<&'static str>, prefix: PathBuf, wine: Option<PathBuf>, exe: Option<PathBuf>) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<PlanText, String> {
                let comps: Vec<_> = ids.iter().filter_map(|id| drip::rules::find_component(id)).collect();
                let needs = comps.iter().any(|c| matches!(c.installer, drip::rules::Installer::Winetricks(_)));
                let verbs = if needs { install::winetricks_verbs().map_err(|e| format!("{e:#}"))? } else { Default::default() };
                let pfx = Prefix::new(&prefix);
                let src = if wine.is_some() { "the Wine this program runs with" } else { "" };
                let runner = install::choose_runner(&prefix, wine, src).map_err(|e| format!("{e:#}"))?;
                let steps = install::plan_for(&comps, &pfx, &verbs, &runner, exe.as_deref());
                let runnable = steps.iter().any(|s| !matches!(s.action, Action::Unavailable(_)));
                Ok(PlanText {
                    steps: steps
                        .iter()
                        .map(|s| match s.action {
                            Action::DisableEdgeUpdate => glyphs(&s.describe()),
                            _ => format!("{}  —  {}", s.component.name, glyphs(&s.describe())),
                        })
                        .collect(),
                    warning: install::plan_warning(&runner, &pfx).filter(|_| runnable),
                })
            })();
            let _ = tx.send(Msg::Plan(res));
            ctx.request_repaint();
        });
    }

    fn handle_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Scanned { key, result } => {
                    if key == "manual" {
                        self.scanning = false;
                        match result {
                            Ok(v) => {
                                self.view = Some(v);
                                self.view_gen += 1;
                                // kurulumdan sonraki yeniden tarama "bitti" ekranını değiştirmez
                                if self.stage == Stage::Pick {
                                    self.stage = Stage::Results;
                                }
                            }
                            Err(e) => {
                                self.view = None;
                                self.scan_error = Some(e);
                            }
                        }
                    } else if let Some(pid) = key.strip_prefix("pid:").and_then(|p| p.parse().ok()) {
                        match result {
                            Ok(v) => {
                                let comps = v.report.components();
                                let required = comps.iter().filter(|(_, c)| *c == Certainty::Certain).count();
                                self.auto.insert(pid, AutoScan::Done { missing: comps.len(), required });
                                self.auto_views.insert(pid, v);
                            }
                            Err(e) => {
                                self.auto.insert(pid, AutoScan::Failed(e));
                            }
                        }
                    }
                }
                Msg::Health(res) => {
                    self.health_checking = false;
                    match res {
                        Ok(v) => {
                            self.health = Some(v);
                            self.health_error = None;
                        }
                        Err(e) => {
                            self.health = None;
                            self.health_error = Some(e);
                        }
                    }
                }
                Msg::Copy(text) => self.copy_text(text),
                Msg::RunReport(res) => {
                    self.run_loading = false;
                    match res {
                        Ok(v) => {
                            self.run_view = Some(v);
                            self.view_gen += 1;
                            self.stage = Stage::Report;
                        }
                        Err(e) => {
                            self.run_error = Some(e);
                            self.stage = Stage::Results;
                        }
                    }
                }
                Msg::Update(res) => {
                    let manual = std::mem::take(&mut self.update_checking);
                    match res {
                        Ok(v) => {
                            if manual && v.is_none() {
                                self.update_msg = Some(Ok(t("DRIP is up to date.").to_string()));
                            }
                            self.update = v;
                        }
                        // sessiz denetim: internet yoksa kullanıcıyı rahatsız etme
                        Err(e) if manual => self.update_msg = Some(Err(e)),
                        Err(_) => {}
                    }
                }
                Msg::Plan(p) => {
                    if let Some(Confirm::Install { plan, .. }) = &mut self.confirm {
                        *plan = Some(p);
                    }
                }
                Msg::Log(l) => {
                    self.job_log.push(l);
                    if self.job_log.len() > 5000 {
                        self.job_log.drain(..1000);
                    }
                }
                Msg::JobDone { ok } => {
                    self.job_running = false;
                    self.job_result = Some(ok);
                    if self.stage == Stage::Installing {
                        self.stage = Stage::Done;
                    }
                    if self.stage == Stage::Running {
                        self.load_run_report();
                    }
                    self.reload_backups();
                    if std::mem::take(&mut self.health_after_job) {
                        self.start_health_check();
                    }
                    if let Some((t, p)) = self.rescan_after_job.take() {
                        self.exe_input = t;
                        self.prefix_input = p.map(|p| p.display().to_string()).unwrap_or_default();
                        self.start_scan();
                    }
                }
            }
        }
    }

    fn refresh_procs(&mut self) {
        if self.procs_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.procs_at = Some(Instant::now());
        let found = process::find_wine_processes(true);
        drip::seen::record(&found);
        self.procs = found.into_iter().filter(|p| !p.is_wineserver).collect();
        let live: Vec<u32> = self.procs.iter().map(|p| p.pid).collect();
        self.auto.retain(|pid, _| live.contains(pid));
        self.auto_views.retain(|pid, _| live.contains(pid));
        if !self.settings_saved.auto_scan {
            return;
        }
        let new: Vec<u32> =
            self.procs.iter().filter(|p| !is_system(p) && !self.auto.contains_key(&p.pid)).map(|p| p.pid).collect();
        for pid in new {
            self.auto.insert(pid, AutoScan::Running);
            self.spawn_scan(format!("pid:{pid}"), pid.to_string(), None);
        }
    }

    fn reload_backups(&mut self) {
        self.backups = backup::list();
    }

    fn reload_last_run(&mut self) {
        self.last_run = runner::state_dir().and_then(|d| {
            let text = std::fs::read_to_string(d.join("runs/son-calistirma")).ok()?;
            let kv: HashMap<String, String> =
                text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
            let report = kv.get("rapor").and_then(|r| std::fs::read_to_string(r).ok()).unwrap_or_default();
            Some((kv, report))
        });
    }

    // ------------------------------------------------------------------ üst çubuk (pencere başlığı)

    fn ui_header(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let full = ui.max_rect();
        let ctx = ui.ctx().clone();
        // Boş alanda sürükle = pencereyi taşı, çift tık = büyüt/küçült (sistem çerçevesi yok).
        let drag = ui.interact(full, egui::Id::unique("titlebar"), egui::Sense::click_and_drag());
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        let running = self.procs.iter().filter(|p| !is_system(p)).count();
        let issues = self.auto.values().any(|a| matches!(a, AutoScan::Done { missing, .. } if *missing > 0));
        // pencere düğmeleri: panelin iç boşluğunu aşıp tam sağ üst köşeye (tema/terminal satırının üstüne)
        let corner = full.right() + HEADER_MARGIN;
        let buttons: [(&str, &str, bool, egui::ViewportCommand); 3] = [
            (icon::X, "Close", true, egui::ViewportCommand::Close),
            (
                if maximized { icon::CORNERS_IN } else { icon::SQUARE },
                if maximized { "Restore size" } else { "Maximize" },
                false,
                egui::ViewportCommand::Maximized(!maximized),
            ),
            (icon::MINUS, "Minimize", false, egui::ViewportCommand::Minimized(true)),
        ];
        for (i, (g, tip, close, cmd)) in buttons.into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(corner - WIN_BUTTON.x * (i as f32 + 1.0), full.top() - HEADER_TOP),
                WIN_BUTTON,
            );
            if win_button_at(ui, rect, g, close).on_hover_text(t(tip)).clicked() {
                ctx.send_viewport_cmd(cmd);
            }
        }
        ui.horizontal_centered(|ui| {
            let tex = if DARK_THEME.load(Ordering::Relaxed) { &self.logo_dark } else { &self.logo_light };
            let h = 34.0;
            let size = tex.resolution_vec2();
            ui.add(egui::Image::new((tex.id(), Vec2::new(size.x * h / size.y, h)))).on_hover_text("DRIP Repairs Incomplete Prefixes");
            ui.add_space(26.0);
            ui.spacing_mut().item_spacing.x = 24.0;
            let items = [
                (Page::Scan, "Scan & fix", None),
                (Page::Health, "Prefix health", None),
                (Page::Running, "Running", Some((running, if issues { p.wine_text } else { p.muted }))),
                (Page::Backups, "Backups", Some((self.backups.len(), p.muted))),
                (Page::LastRun, "Last run", None),
                (Page::Settings, "Settings", self.update.as_ref().map(|_| (1, p.wine_text))),
            ];
            for (page, label, badge) in items {
                let on = self.page == page;
                let col = if on { p.ink } else { p.muted };
                let mut j = job(t(label), 15.0, col, if on { bold() } else { FontFamily::Proportional });
                if let Some((n, c)) = badge
                    && n > 0
                {
                    let mut f = egui::TextFormat::simple(FontId::new(10.5, bold()), c);
                    f.valign = egui::Align::TOP;
                    j.append(&format!(" {n}"), 0.0, f);
                }
                let r = ui.add(egui::Label::new(j).sense(egui::Sense::click()));
                if r.clicked() {
                    self.page = page;
                }
                if r.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if on {
                    ui.painter().hline(r.rect.x_range(), r.rect.bottom() + 6.0, Stroke::new(3.0, p.wine));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let dark = DARK_THEME.load(Ordering::Relaxed);
                let (g, tip) = if dark { (icon::SUN, "Light theme") } else { (icon::MOON, "Dark theme") };
                if win_button(ui, g, false).on_hover_text(t(tip)).clicked() {
                    self.set_theme(!dark);
                }
                let tip = if self.terminal_open { "Hide terminal" } else { "Show terminal" };
                if win_button(ui, icon::TERMINAL_WINDOW, false).on_hover_text(t(tip)).clicked() {
                    self.terminal_open = !self.terminal_open;
                }
                if self.job_running {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t(&self.job_title)).size(13.0).color(p.muted));
                    ui.add(egui::Spinner::new().size(14.0).color(p.wine));
                }
            });
        });
    }

    /// Dili hemen uygular ve yalnızca `language` anahtarını kaydeder (tema gibi).
    fn set_language(&mut self, code: &str) {
        i18n::set(code);
        self.settings.language = code.to_string();
        self.settings_saved.language = code.to_string();
        let mut on_disk = Config::load();
        on_disk.language = code.to_string();
        if let Err(e) = on_disk.save() {
            self.settings_msg = Some(Err(format!("{e:#}")));
        }
    }

    fn set_theme(&mut self, dark: bool) {
        apply_theme(&self.ctx, dark);
        self.settings.dark_theme = dark;
        self.settings_saved.dark_theme = dark;
        // yalnızca tema anahtarı yazılır; Settings sayfasındaki kaydedilmemiş düzenlemeler dosyaya gitmez
        let mut on_disk = Config::load();
        on_disk.dark_theme = dark;
        if let Err(e) = on_disk.save() {
            self.settings_msg = Some(Err(format!("{e:#}")));
        }
    }

    // ------------------------------------------------------------------ sayfalar

    fn ui_running(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| title(ui, "Running apps", "Every Windows program started through Wine or Proton is scanned automatically."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.checkbox(&mut self.show_system, t("Show Wine services"));
            });
        });
        let procs: Vec<WineProcess> = self.procs.iter().filter(|p| self.show_system || !is_system(p)).cloned().collect();
        if procs.is_empty() {
            empty_state(
                ui,
                icon::GAME_CONTROLLER,
                "No Windows programs running",
                "Start a game or app through Steam, Lutris, Heroic, Bottles or plain Wine — it shows up here.",
            );
            return;
        }
        let mut open: Option<u32> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for p in &procs {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(glyph(icon::APP_WINDOW, 26.0, pal().muted));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let exe = p.windows_exe.as_deref().unwrap_or("?");
                            let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
                            ui.label(RichText::new(name).size(15.5).family(bold())).on_hover_text(exe);
                            let wine = p.wine_bin_dir.as_deref().map(wine_name).unwrap_or_else(|| "unknown Wine".into());
                            let pfx = p.prefix.as_deref().map(|x| short_path(x, 60)).unwrap_or_else(|| t("prefix not found").into());
                            ui.label(RichText::new(format!("PID {}  ·  {wine}  ·  {pfx}", p.pid)).size(12.5).color(pal().muted));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.auto.get(&p.pid) {
                            None => {
                                muted(ui, "system process");
                            }
                            Some(AutoScan::Running) => {
                                muted(ui, "scanning…");
                                ui.spinner();
                            }
                            Some(AutoScan::Done { missing: 0, .. }) => {
                                if secondary(ui, true, "Details").clicked() {
                                    open = Some(p.pid);
                                }
                                pill(ui, &format!("{}  All good", icon::CHECK), pal().ok);
                            }
                            Some(AutoScan::Done { missing, required }) => {
                                if primary(ui, true, format!("{}  Review & fix", icon::WRENCH)).clicked() {
                                    open = Some(p.pid);
                                }
                                if *required > 0 {
                                    pill(ui, &tf("{} required", &[&required]), pal().wine_text);
                                }
                                if missing > required {
                                    pill(ui, &tf("{} optional", &[&(missing - required)]), pal().warn);
                                }
                            }
                            Some(AutoScan::Failed(e)) => {
                                ui.label(RichText::new(t("could not scan")).color(pal().muted)).on_hover_text(e);
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });
        if let Some(pid) = open
            && let Some(v) = self.auto_views.remove(&pid) {
                self.exe_input = pid.to_string();
                self.prefix_input.clear();
                self.view = Some(v);
                self.view_gen += 1;
                self.scan_error = None;
                self.stage = Stage::Results;
                self.page = Page::Scan;
                self.auto.remove(&pid);
            }
    }

    fn ui_scan(&mut self, ui: &mut egui::Ui) {
        match self.stage {
            Stage::Installing | Stage::Done => self.ui_scan_progress(ui),
            Stage::Running => self.ui_run_live(ui),
            Stage::Report if self.run_view.is_some() => self.ui_run_report(ui),
            _ if self.scanning => self.ui_scan_busy(ui),
            Stage::Results if self.view.is_some() => self.ui_scan_results(ui),
            _ => self.ui_scan_pick(ui),
        }
    }

    /// 1. adım: program seçimi — ortada tek bir kutu.
    fn ui_scan_pick(&mut self, ui: &mut egui::Ui) {
        let top = (ui.available_height() * 0.16).max(20.0);
        column(ui, 640.0, |ui| {
            ui.add_space(top);
            ui.label(RichText::new(t("Scan a Windows program")).heading());
            ui.label(RichText::new(t("DRIP reads the program's files without running it and finds the runtimes it needs.")).color(pal().muted));
            ui.add_space(22.0);
            let r = text_field(ui, &mut self.exe_input, "Path to a .exe, or the PID of a running program", ui.available_width());
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.start_scan();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let can = !self.scanning && !self.exe_input.trim().is_empty();
                if primary(ui, can, "Scan").clicked() {
                    self.start_scan();
                }
                if secondary(ui, true, "Browse…").clicked()
                    && let Some(p) = pick_file("Choose the program to scan", true)
                {
                    self.exe_input = p;
                }
            });
            ui.add_space(14.0);
            let caret = if self.show_advanced { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            if ui
                .add(egui::Label::new(job(&format!("{caret}  {}", t("Choose the prefix myself")), 14.0, pal().muted, FontFamily::Proportional)).sense(egui::Sense::click()))
                .clicked()
            {
                self.show_advanced = !self.show_advanced;
            }
            if self.show_advanced {
                ui.add_space(4.0);
                // düğme sağa yaslı, alan kalan genişliği doldurur → satır üstteki alanla aynı genişlikte
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), CONTROL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary(ui, true, "Browse…").clicked()
                        && let Some(p) = pick_file("Choose the Wine prefix", false)
                    {
                        self.prefix_input = p;
                    }
                    text_field(ui, &mut self.prefix_input, "Detected automatically (Steam, Lutris, Heroic, Bottles)", ui.available_width());
                });
            }
            if let Some(e) = &self.scan_error {
                ui.add_space(18.0);
                banner(ui, pal().wine_text, icon::X_CIRCLE, "Scan failed", &glyphs(e));
            }
            if let Some(v) = &self.update {
                ui.add_space(26.0);
                update_line(ui, v);
            }
        });
    }

    fn ui_scan_busy(&mut self, ui: &mut egui::Ui) {
        let name = Path::new(self.exe_input.trim()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let top = (ui.available_height() * 0.24).max(20.0);
        column(ui, 640.0, |ui| {
            ui.add_space(top);
            ui.add(egui::Spinner::new().size(40.0).color(pal().wine));
            ui.add_space(14.0);
            ui.label(RichText::new(tf("Scanning {}", &[&name])).heading());
            ui.label(RichText::new(t("Checking imports, runtimes and bundled installers…")).color(pal().muted));
        });
    }

    /// 2. adım: sonuç — büyük sayı, seçilebilir bileşenler, ayrıntılar katlanmış.
    fn ui_scan_results(&mut self, ui: &mut egui::Ui) {
        let job_running = self.job_running;
        let copy_label = self.copy_label();
        let mut copy: Option<String> = None;
        let Some(v) = &mut self.view else { return };
        let comps = v.report.components();
        let required = comps.iter().filter(|(_, c)| *c == Certainty::Certain).count();
        // DRIP'in düzeltemediği sorunlar da listede kart olarak görünür (ör. 32-bit prefix, Vulkan sürücüsü)
        let problems: Vec<(String, Certainty)> =
            v.report.findings.iter().filter(|f| f.problem).map(|f| (f.reason.clone(), f.certainty)).collect();
        let n_sel = v.selected.iter().filter(|(_, on)| *on).count();
        let mut install_clicked = false;
        let mut gfx_switch: Option<(drip::gfx::Layer, String)> = None;
        let mut again = false;
        let mut run_clicked = false;
        let run_error = self.run_error.clone();
        let p = pal();

        egui::Panel::bottom("scan_actions")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 0, right: 0, top: 12, bottom: 12 }))
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| {
                column(ui, 820.0, |ui| {
                    ui.horizontal(|ui| {
                        if job_running {
                            muted(ui, "Another job is running.");
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !comps.is_empty() {
                                let label = if n_sel == 1 { t("Install 1 component").to_string() } else { tf("Install {} components", &[&n_sel]) };
                                if primary(ui, n_sel > 0 && !job_running, label).clicked() {
                                    install_clicked = true;
                                }
                            }
                            if secondary(ui, !job_running, "Run and watch").on_hover_text(t("Starts the program with its own prefix and Wine. When it closes, DRIP shows what was missing or why it crashed.")).clicked() {
                                run_clicked = true;
                            }
                            if secondary(ui, true, "Scan another program").clicked() {
                                again = true;
                            }
                            if secondary(ui, true, copy_label).on_hover_text(t("Copies a summary for a bug report (system, GPU, Wine, findings); home paths are hidden.")).clicked() {
                                copy = Some(v.report_md.clone());
                            }
                        });
                    });
                });
            });

        egui::ScrollArea::vertical().id_salt(("scan-results", self.view_gen)).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 820.0, |ui| {
                let exe_name = v.report.exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let game = exe_name.trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let only_problems = comps.is_empty() && !problems.is_empty();
                    let shown = if only_problems { problems.len() } else if required > 0 { required } else { comps.len() };
                    let col = if required > 0 || only_problems {
                        p.wine_text
                    } else if comps.is_empty() {
                        p.ok
                    } else {
                        p.ink
                    };
                    let all_clear = comps.is_empty() && problems.is_empty();
                    let big = if all_clear { icon::CHECK.to_string() } else { shown.to_string() };
                    if all_clear {
                        ui.label(glyph(&big, 96.0, col));
                    } else {
                        ui.label(RichText::new(big).size(120.0).family(bold()).color(col));
                    }
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add_space(26.0);
                        let plural = shown != 1;
                        let (head, body) = if only_problems {
                            (
                                t(if plural { "problems found" } else { "problem found" }).to_string(),
                                t("DRIP cannot fix this by itself; the card below says what to do.").to_string(),
                            )
                        } else if comps.is_empty() {
                            (tf("{} has everything it needs", &[&game]), t("Nothing to install in this prefix.").to_string())
                        } else if required > 0 {
                            (
                                t(if plural { "required components missing" } else { "required component missing" }).to_string(),
                                tf(
                                    if required > 1 {
                                        "{} will most likely not start, or show a blank window, until they are installed."
                                    } else {
                                        "{} will most likely not start, or show a blank window, until it is installed."
                                    },
                                    &[&game],
                                ),
                            )
                        } else {
                            (
                                t(if plural { "optional components suggested" } else { "optional component suggested" }).to_string(),
                                if plural {
                                    tf("{} starts without them; some features may need them.", &[&game])
                                } else {
                                    tf("{} starts without it; some features may need it.", &[&game])
                                },
                            )
                        };
                        ui.label(RichText::new(head).size(26.0).family(bold()));
                        ui.add(egui::Label::new(RichText::new(body).color(p.muted)).wrap());
                    });
                });
                ui.add_space(16.0);
                if let Some(e) = &run_error {
                    banner(ui, p.wine_text, icon::X_CIRCLE, "Could not start the program", &glyphs(e));
                    ui.add_space(10.0);
                }
                for (c, cert) in &comps {
                    let sel = v.selected.iter_mut().find(|(id, _)| *id == c.id);
                    card(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            if let Some((_, on)) = sel {
                                ui.checkbox(on, "");
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(c.name).size(17.0).family(bold()));
                                    match cert {
                                        Certainty::Certain => pill(ui, "Required", p.wine_text),
                                        Certainty::Likely => {
                                            ui.label(RichText::new(t("Optional")).size(13.0).color(p.muted));
                                        }
                                    }
                                });
                                for f in v.report.findings.iter().filter(|f| f.component.is_some_and(|x| x.id == c.id)) {
                                    ui.add(egui::Label::new(RichText::new(glyphs(&f.reason)).size(13.5).color(p.muted)).wrap());
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
                for (reason, cert) in &problems {
                    card(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t("Problem")).size(17.0).family(bold()));
                                match cert {
                                    Certainty::Certain => pill(ui, "Can't fix", p.wine_text),
                                    Certainty::Likely => pill(ui, "Maybe", p.warn),
                                }
                            });
                            ui.add(egui::Label::new(RichText::new(glyphs(reason)).size(13.5).color(p.muted)).wrap());
                        });
                    });
                    ui.add_space(6.0);
                }
                ui.add_space(10.0);
                egui::CollapsingHeader::new(RichText::new(t("Details")).family(bold())).id_salt("details").show(ui, |ui| {
                    egui::Grid::new("meta").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
                        let row = |ui: &mut egui::Ui, k: &str, val: String| {
                            muted(ui, k);
                            ui.add(egui::Label::new(val).wrap());
                            ui.end_row();
                        };
                        row(ui, "Program", format!("{}  ({}-bit)", v.report.exe.display(), if v.report.is_64 { 64 } else { 32 }));
                        row(ui, "Prefix", v.target.prefix.display().to_string());
                        if let Some(n) = &v.target.note {
                            row(ui, "Found via", glyphs(n));
                        }
                        row(ui, "Installs with", glyphs(&v.runner));
                        row(ui, "Inspected", tf("{} PE files", &[&v.report.files_scanned]));
                        for (c, _) in &comps {
                            row(ui, c.name, glyphs(&c.install_hint()));
                        }
                        for n in &v.report.notes {
                            row(ui, "Note", glyphs(n));
                        }
                    });
                });

            // Grafik katmanları: elle sürüm değiştirme ya da kapatma (ekran kartı yeni sürümle sorun çıkarırsa)
            if !v.gfx.is_empty() {
                ui.add_space(8.0);
                let flagged = v.gfx.iter().any(|g| g.flagged);
                egui::CollapsingHeader::new(RichText::new(t("Graphics layers")).family(bold())).id_salt("gfx").default_open(flagged).show(ui, |ui| {
                    muted(ui, "These translate Direct3D to Vulkan. If the game broke after an update or your graphics card is older, pick an older version, or Wine's own (slower, no Vulkan 1.3 needed). The old files are backed up.");
                    for g in &mut v.gfx {
                        ui.add_space(6.0);
                        let cur = match &g.current {
                            Some(Some(ver)) => ver.clone(),
                            Some(None) => t("version unknown").to_string(),
                            None => t("off — Wine's own").to_string(),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("{} ({})", g.layer.name(), g.layer.api())).family(bold()));
                            if g.flagged {
                                pill(ui, "Incompatible", pal().wine_text);
                            }
                        });
                        muted(ui, tf("In use: {}", &[&cur]));
                        let label = |ver: &str| if ver == drip::gfx::WINE_OWN { t("Wine's own (turn off)").to_string() } else { ver.to_string() };
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt(("gfx-version", g.layer.id())).selected_text(label(&g.pick)).show_ui(ui, |ui| {
                                for ver in g.layer.known_versions().iter().rev() {
                                    ui.selectable_value(&mut g.pick, ver.to_string(), *ver);
                                }
                                ui.selectable_value(&mut g.pick, drip::gfx::WINE_OWN.to_string(), label(drip::gfx::WINE_OWN));
                            });
                            if secondary(ui, !job_running, "Switch").clicked() {
                                gfx_switch = Some((g.layer, g.pick.clone()));
                            }
                        });
                    }
                });
            }
            let unknown: Vec<_> = v.report.findings.iter().filter(|f| f.component.is_none() && !f.problem).collect();
            if !unknown.is_empty() {
                ui.add_space(8.0);
                egui::CollapsingHeader::new(RichText::new(tf("Other findings ({})", &[&unknown.len()])).family(bold()))
                    .id_salt("other")
                    .show(ui, |ui| {
                        muted(ui, "Nothing installable — a game file may be missing, or a newer Wine/Proton may be needed.");
                        for f in unknown {
                            ui.horizontal_wrapped(|ui| {
                                match f.certainty {
                                    Certainty::Certain => pill(ui, "Required", pal().wine_text),
                                    Certainty::Likely => pill(ui, "Maybe", pal().warn),
                                }
                                ui.label(RichText::new(glyphs(&f.reason)).size(12.5));
                            });
                        }
                    });
            }
            if !v.report.builtin_used.is_empty() {
                egui::CollapsingHeader::new(RichText::new(t("Provided by Wine")).family(bold())).id_salt("builtin").show(ui, |ui| {
                    for (id, dlls) in &v.report.builtin_used {
                        let list: Vec<&str> = dlls.iter().map(String::as_str).collect();
                        ui.label(RichText::new(format!("{id}: {}", list.join(", "))).size(12.5).color(pal().muted));
                    }
                });
            }
            ui.add_space(20.0);
            });
        });

        if let Some(text) = copy {
            self.ctx.copy_text(text);
            self.copied_at = Some(Instant::now());
        }
        if again {
            self.view = None;
            self.scan_error = None;
            self.run_error = None;
            self.stage = Stage::Pick;
            return;
        }
        if matches!(self.auto_click.as_deref(), Some("run" | "live")) && !job_running {
            self.live_shot = self.auto_click.take().as_deref() == Some("live");
            run_clicked = true;
        }
        if run_clicked {
            let target = v.target.clone();
            self.ask_run(target);
            return;
        }
        if self.auto_click.is_some() && !self.scanning && self.confirm.is_none() && !job_running && self.job_result.is_none() {
            install_clicked = n_sel > 0;
            if self.auto_click.as_deref() == Some("plan") || n_sel == 0 {
                self.auto_click = None;
            }
        }
        if let Some((layer, ver)) = gfx_switch {
            let flag = if layer == drip::gfx::Layer::Dxvk { "--dxvk" } else { "--vkd3d" };
            let mut args = vec!["graphics".to_string(), v.report.exe.display().to_string(), "--prefix".into()];
            args.push(v.target.prefix.display().to_string());
            args.extend([flag.to_string(), ver.clone()]);
            if let Some(w) = &v.target.wine {
                args.push("--wine".into());
                args.push(w.display().to_string());
            }
            args.push("--yes".into());
            let pfx = Prefix::new(&v.target.prefix);
            let step = install::Step {
                component: drip::rules::component(layer.id()),
                action: install::gfx_action(layer, &pfx, &v.report.exe, Some(&ver)),
            };
            let plan = PlanText { steps: vec![format!("{}  —  {}", step.component.name, glyphs(&step.describe()))], warning: None };
            let busy = busy_in_prefix(&self.procs, &v.target.prefix);
            self.rescan_after_job = Some((self.exe_input.clone(), Some(v.target.prefix.clone())));
            self.install_names = vec![drip::gfx::version_label(layer, &ver)];
            self.confirm = Some(Confirm::Install { args, plan: Some(Ok(plan)), busy, full: false });
        }
        if install_clicked {
            let picked = comps.iter().map(|(c, _)| *c).filter(|c| v.selected.iter().any(|(id, on)| *on && *id == c.id)).collect();
            let target = v.target.clone();
            self.ask_install(picked, &target);
        }
    }

    /// 3./4. adım: kuruluyor → bitti. Ayrıntı terminalde (istenirse açılır).
    fn ui_scan_progress(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let names = if self.install_names.is_empty() { "components".to_string() } else { self.install_names.join(", ") };
        let top = (ui.available_height() * 0.2).max(20.0);
        let mut go: Option<Stage> = None;
        column(ui, 640.0, |ui| {
            ui.add_space(top);
            if self.stage == Stage::Installing {
                ui.add(egui::Spinner::new().size(40.0).color(p.wine));
                ui.add_space(14.0);
                ui.add(egui::Label::new(RichText::new(tf("Installing {}", &[&names])).heading()).wrap());
                ui.label(RichText::new(t("WebView2 and .NET can take a few minutes. Keep the program closed meanwhile.")).color(p.muted));
                ui.add_space(10.0);
                if let Some(last) = self.job_log.iter().rev().find(|l| !is_wine_debug(l) && !l.trim().is_empty()) {
                    ui.add(egui::Label::new(RichText::new(glyphs(last)).size(13.0).color(p.muted)).truncate());
                }
                ui.add_space(18.0);
                let label = if self.terminal_open { "Hide terminal" } else { "Show terminal" };
                if secondary(ui, true, label).clicked() {
                    self.terminal_open = !self.terminal_open;
                }
            } else {
                let ok = self.job_result == Some(true);
                let (g, col, head, body) = if ok {
                    (icon::CHECK_CIRCLE, p.ok, "Installed", "The program should start now. A registry backup is kept under Backups.")
                } else {
                    (
                        icon::X_CIRCLE,
                        p.wine_text,
                        "Installation failed",
                        "Nothing is lost: the registry was backed up first. The terminal shows what went wrong.",
                    )
                };
                ui.label(glyph(g, 64.0, col));
                ui.add_space(8.0);
                ui.label(RichText::new(head).heading());
                ui.add(egui::Label::new(RichText::new(names.clone()).family(bold())).wrap());
                ui.add(egui::Label::new(RichText::new(body).color(p.muted)).wrap());
                ui.add_space(22.0);
                ui.horizontal(|ui| {
                    if self.scanning {
                        ui.add(egui::Spinner::new().color(p.wine));
                        muted(ui, "Scanning again…");
                    } else if primary(ui, self.view.is_some(), "See results").clicked() {
                        go = Some(Stage::Results);
                    }
                    if secondary(ui, true, "Scan another program").clicked() {
                        go = Some(Stage::Pick);
                    }
                    let label = if self.terminal_open { "Hide terminal" } else { "Show terminal" };
                    if secondary(ui, true, label).clicked() {
                        self.terminal_open = !self.terminal_open;
                    }
                });
            }
        });
        if let Some(st) = go {
            self.stage = st;
            self.job_result = None;
            if st == Stage::Pick {
                self.view = None;
                self.scan_error = None;
            }
        }
    }

    /// Program çalışırken: canlı bulgular. Kapanınca rapor ekranına geçer.
    fn ui_run_live(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let Some(tg) = self.run_target.clone() else { return };
        let name = file_label(&tg.exe);
        let top = (ui.available_height() * 0.16).max(20.0);
        let mut kill: Vec<u32> = Vec::new();
        // DRIP'in çalışırken yazdığı bulgular (rapor/log yolları ve kapanış satırları değil)
        let found: Vec<String> = self
            .job_log
            .iter()
            .filter_map(|l| l.strip_prefix("[drip] "))
            .take_while(|l| !l.starts_with("program exited"))
            .map(glyphs)
            .collect();
        column(ui, 720.0, |ui| {
            ui.add_space(top);
            ui.add(egui::Spinner::new().size(40.0).color(p.wine));
            ui.add_space(14.0);
            if self.run_loading {
                ui.label(RichText::new(t("Reading what happened…")).heading());
                return;
            }
            ui.label(RichText::new(tf("{} is running", &[&name])).heading());
            ui.add(egui::Label::new(RichText::new(t("Use the program until the problem appears, then close it. The report opens here.")).color(p.muted)).wrap());
            ui.add_space(14.0);
            let pids: Vec<u32> = self
                .procs
                .iter()
                .filter(|x| x.prefix.as_deref().map(backup::canonical_prefix) == Some(backup::canonical_prefix(&tg.prefix)))
                .filter(|x| x.windows_exe.as_deref().and_then(|e| e.rsplit(['\\', '/']).next()).is_some_and(|n| n.eq_ignore_ascii_case(&name)))
                .map(|x| x.pid)
                .collect();
            if secondary(ui, !pids.is_empty(), "Force quit").on_hover_text(t("Ends the program if it hangs; unsaved progress in it is lost.")).clicked() {
                kill = pids;
            }
            ui.add_space(14.0);
            egui::ScrollArea::vertical().id_salt("run-live").auto_shrink([false, false]).show(ui, |ui| {
                for l in &found {
                    card(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(l).size(13.5)).wrap());
                    });
                    ui.add_space(4.0);
                }
            });
        });
        if !kill.is_empty() {
            // yalnızca bu programın süreçleri; wineserver'a dokunulmaz
            let _ = Command::new("kill").args(kill.iter().map(u32::to_string)).status();
        }
    }

    /// Program kapandıktan sonra: neden çöktü, ne eksikti, ne kurulabilir.
    fn ui_run_report(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let job_running = self.job_running;
        let copy_label = self.copy_label();
        let Some(v) = &mut self.run_view else { return };
        let name = file_label(&v.target.exe);
        let n_sel = v.comps.iter().filter(|(_, on, _)| *on).count();
        let (mut install, mut again, mut back, mut copy) = (false, false, false, false);
        egui::Panel::bottom("run_actions")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::symmetric(0, 12)))
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| {
                column(ui, 820.0, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !v.comps.is_empty() {
                            let label = if n_sel == 1 { t("Install 1 component").to_string() } else { tf("Install {} components", &[&n_sel]) };
                            install = primary(ui, n_sel > 0 && !job_running, label).clicked();
                        }
                        again = secondary(ui, !job_running, "Run again").clicked();
                        back = secondary(ui, true, "Back to scan").clicked();
                        copy = secondary(ui, true, copy_label)
                            .on_hover_text(t("Copies a summary for a bug report (system, GPU, Wine, findings); home paths are hidden."))
                            .clicked();
                    });
                });
            });
        egui::ScrollArea::vertical().id_salt(("run-report", self.view_gen)).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 820.0, |ui| {
                ui.add_space(20.0);
                let clean = v.report.is_empty();
                let ok = clean && v.exit == "0";
                ui.label(glyph(if ok { icon::CHECK_CIRCLE } else { icon::WARNING_CIRCLE }, 64.0, if ok { p.ok } else { p.wine_text }));
                ui.add_space(6.0);
                let head = if clean { tf("DRIP saw no problem in {}", &[&name]) } else { tf("What happened in {}", &[&name]) };
                ui.add(egui::Label::new(RichText::new(head).heading()).wrap());
                let body = if ok {
                    t("It closed normally and nothing was missing.").to_string()
                } else if clean {
                    tf("It closed with code {}, but nothing it printed explains why.", &[&v.exit])
                } else {
                    tf("The program closed with code {}.", &[&v.exit])
                };
                ui.add(egui::Label::new(RichText::new(body).color(p.muted)).wrap());
                ui.add_space(16.0);
                let entry = |ui: &mut egui::Ui, title: &str, color: Color32, lines: Vec<String>| {
                    card(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(RichText::new(t(title)).size(17.0).family(bold()).color(color));
                        for l in lines {
                            ui.add(egui::Label::new(RichText::new(glyphs(&l)).size(13.5).color(p.muted)).wrap());
                        }
                    });
                    ui.add_space(6.0);
                };
                let text = |e: &drip::log::Evidence| drip::report::symptom_text(&e.symptom);
                for e in &v.report.problems {
                    entry(ui, "Problem", p.ink, vec![text(e)]);
                }
                for (c, on, there) in &mut v.comps {
                    let lines: Vec<String> = v
                        .report
                        .detections
                        .iter()
                        .filter(|d| d.component.id == c.id)
                        .flat_map(|d| d.evidence.iter().take(4).map(text))
                        .collect();
                    card(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.checkbox(on, "");
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(c.name).size(17.0).family(bold()));
                                    if *there {
                                        pill(ui, "Already installed", p.muted);
                                    } else {
                                        pill(ui, "Missing", p.wine_text);
                                    }
                                });
                                for l in lines {
                                    ui.add(egui::Label::new(RichText::new(glyphs(&l)).size(13.5).color(p.muted)).wrap());
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
                if !v.report.messages.is_empty() {
                    let lines = v.report.messages.iter().map(|e| match &e.symptom {
                        drip::log::Symptom::MessageBox { text } => drip::report::one_line(text),
                        _ => text(e),
                    });
                    entry(ui, "Error dialogs it showed", p.ink, lines.collect());
                }
                if !v.report.unknown.is_empty() {
                    entry(ui, "Missing files the program should bring itself", p.ink, v.report.unknown.iter().map(text).collect());
                }
                ui.add_space(20.0);
            });
        });
        let target = v.target.clone();
        if copy {
            let md = v.report_md.clone();
            self.copy_text(md);
        } else if install {
            let picked = v.comps.iter().filter(|(_, on, _)| *on).map(|(c, _, _)| *c).collect();
            self.ask_install(picked, &target);
        } else if again {
            self.ask_run(target);
        } else if back {
            self.stage = if self.view.is_some() { Stage::Results } else { Stage::Pick };
        }
    }

    fn ui_last_run(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| title(ui, "Last run", "Report of the last program DRIP started or watched."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                if secondary(ui, true, format!("{}  Refresh", icon::ARROW_CLOCKWISE)).clicked() {
                    self.reload_last_run();
                }
            });
        });
        let Some((kv, report)) = &self.last_run else {
            empty_state(
                ui,
                icon::PULSE,
                "No runs recorded yet",
                "Scan a program and press Run and watch, or launch a Steam game with `drip run -- %command%`.",
            );
            return;
        };
        let can = !self.job_running && kv.get("log").is_some_and(|l| !l.is_empty());
        let mut fix = false;
        let mut copy = false;
        let copy_label = self.copy_label();
        card(ui, |ui| {
            egui::Grid::new("lastrun").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
                for (k, label) in [("exe", "Program"), ("prefix", "Prefix"), ("log", "Log"), ("rapor", "Report")] {
                    if let Some(v) = kv.get(k).filter(|v| !v.is_empty()) {
                        muted(ui, label);
                        ui.label(v);
                        ui.end_row();
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                fix = primary(ui, can, format!("{}  Install what this run was missing", icon::DOWNLOAD_SIMPLE)).clicked();
                copy = secondary(ui, kv.get("log").is_some_and(|l| !l.is_empty()), copy_label)
                    .on_hover_text(t("Copies a summary for a bug report (system, GPU, Wine, findings); home paths are hidden."))
                    .clicked();
            });
        });
        if copy {
            let log = PathBuf::from(kv.get("log").cloned().unwrap_or_default());
            let prefix = PathBuf::from(kv.get("prefix").cloned().unwrap_or_default());
            let exe = kv.get("exe").filter(|e| !e.is_empty()).map(PathBuf::from);
            self.copy_last_run_report(log, prefix, exe);
        }
        if fix {
            self.confirm = Some(Confirm::FixLast);
        }
        ui.add_space(8.0);
        egui::Frame::new().fill(pal().code_bg).corner_radius(10).inner_margin(Margin::same(14)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.label(RichText::new(glyphs(report)).monospace().color(pal().ink));
            });
        });
    }

    fn ui_backups(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                title(ui, "Backups", "The prefix registry is saved before every install. Restoring does not delete installed files.")
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                if secondary(ui, true, format!("{}  Refresh", icon::ARROW_CLOCKWISE)).clicked() {
                    self.reload_backups();
                }
            });
        });
        if self.backups.is_empty() {
            empty_state(ui, icon::ARCHIVE, "No backups yet", "One is created automatically before each installation.");
            return;
        }
        let mut restore: Option<(String, PathBuf, bool)> = None;
        let job_running = self.job_running;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for b in &self.backups {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(glyph(icon::ARCHIVE, 22.0, pal().muted));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(glyphs(&b.reason)).family(bold()));
                                if b.is_full() {
                                    pill(ui, "Whole prefix", pal().wine_text);
                                }
                            });
                            ui.label(
                                RichText::new(format!("{}  ·  {}", backup::local_time(b.time), short_path(&b.prefix, 70)))
                                    .size(12.5)
                                    .color(pal().muted),
                            )
                            .on_hover_text(b.name());
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary(ui, !job_running, format!("{}  Restore", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                                restore = Some((b.name(), b.prefix.clone(), b.is_full()));
                            }
                        });
                    });
                });
                ui.add_space(2.0);
            }
        });
        if let Some((name, prefix, full)) = restore {
            self.confirm = Some(Confirm::Restore { name, prefix, full });
        }
    }

    // ------------------------------------------------------------------ prefix sağlığı

    fn ui_health(&mut self, ui: &mut egui::Ui) {
        if self.health_checking {
            let name = Path::new(self.health_input.trim()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let top = (ui.available_height() * 0.24).max(20.0);
            column(ui, 640.0, |ui| {
                ui.add_space(top);
                ui.add(egui::Spinner::new().size(40.0).color(pal().wine));
                ui.add_space(14.0);
                ui.label(RichText::new(tf("Checking {}", &[&name])).heading());
                ui.label(RichText::new(t("Wine parts, DLL overrides, services and Linux libraries…")).color(pal().muted));
            });
        } else if self.health.is_some() {
            self.ui_health_results(ui);
        } else {
            self.ui_health_pick(ui);
        }
    }

    /// 1. adım: prefix seçimi — elle yol ya da bilinen prefix'lerden biri.
    fn ui_health_pick(&mut self, ui: &mut egui::Ui) {
        let top = (ui.available_height() * 0.12).max(20.0);
        let mut pick: Option<PathBuf> = None;
        egui::ScrollArea::vertical().id_salt("health-pick").auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 640.0, |ui| {
                ui.add_space(top);
                ui.label(RichText::new(t("Check a prefix")).heading());
                ui.add(
                    egui::Label::new(
                        RichText::new(t("DRIP looks over a whole Wine prefix, no program needed: missing Wine parts, broken DLL overrides, services that never stop and libraries missing from Linux."))
                            .color(pal().muted),
                    )
                    .wrap(),
                );
                ui.add_space(22.0);
                let r = text_field(ui, &mut self.health_input, "Path to a Wine prefix (the folder with drive_c)", ui.available_width());
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    pick = Some(PathBuf::from(self.health_input.trim()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary(ui, !self.health_input.trim().is_empty(), "Check").clicked() {
                        pick = Some(PathBuf::from(self.health_input.trim()));
                    }
                    if secondary(ui, true, "Browse…").clicked()
                        && let Some(p) = pick_file("Choose the Wine prefix", false)
                    {
                        self.health_input = p;
                    }
                });
                if let Some(e) = &self.health_error {
                    ui.add_space(18.0);
                    banner(ui, pal().wine_text, icon::X_CIRCLE, "Check failed", &glyphs(e));
                }
                if !self.known_prefixes.is_empty() {
                    ui.add_space(26.0);
                    ui.label(RichText::new(t("Known prefixes")).size(17.0).family(bold()));
                    muted(ui, "Prefixes DRIP has seen programs run in, and ~/.wine.");
                    ui.add_space(6.0);
                    for p in &self.known_prefixes {
                        if click_card(ui, ("known-prefix", p), |ui| {
                            ui.horizontal(|ui| {
                                ui.label(glyph(icon::FOLDER, 18.0, pal().muted));
                                ui.label(RichText::new(short_path(p, 80)).size(14.5));
                            });
                        })
                        .clicked()
                        {
                            pick = Some(p.clone());
                        }
                        ui.add_space(2.0);
                    }
                }
            });
        });
        if let Some(p) = pick {
            self.health_input = p.display().to_string();
            self.start_health_check();
        }
    }

    /// 2. adım: sonuç — taramadaki gibi büyük sayı, seçilebilir onarımlar, sorun kartları, bilgi satırları.
    fn ui_health_results(&mut self, ui: &mut egui::Ui) {
        let job_running = self.job_running;
        let copy_label = self.copy_label();
        let last_line = self.job_log.iter().rev().find(|l| !is_wine_debug(l) && !l.trim().is_empty()).cloned();
        let failed = !job_running && self.job_result == Some(false);
        let Some(v) = &mut self.health else { return };
        let comps = v.report.components();
        let required = comps.iter().filter(|(_, c)| *c == Certainty::Certain).count();
        let problems: Vec<(String, Certainty)> =
            v.report.findings.iter().filter(|f| f.problem).map(|f| (f.reason.clone(), f.certainty)).collect();
        let n_sel = v.selected.iter().filter(|(_, on)| *on).count();
        let prefix = v.report.prefix.clone();
        let (mut repair, mut full_backup, mut again, mut recheck, mut copy) = (false, false, false, false, None);
        let p = pal();

        egui::Panel::bottom("health_actions")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 0, right: 0, top: 12, bottom: 12 }))
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| {
                column(ui, 820.0, |ui| {
                    ui.horizontal(|ui| {
                        if job_running {
                            ui.add(egui::Spinner::new().color(p.wine));
                            if let Some(l) = &last_line {
                                ui.add(egui::Label::new(RichText::new(glyphs(l)).size(13.0).color(p.muted)).truncate());
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !comps.is_empty() {
                                let label = if n_sel == 1 { t("Repair 1 item").to_string() } else { tf("Repair {} items", &[&n_sel]) };
                                repair = primary(ui, n_sel > 0 && !job_running, label).clicked();
                            }
                            full_backup = secondary(ui, !job_running, "Back up whole prefix")
                                .on_hover_text(t("Saves every file of the prefix (as a .tar.zst) so it can be put back exactly. Large; at most 2 are kept per prefix."))
                                .clicked();
                            if secondary(ui, true, copy_label).on_hover_text(t("Copies a summary for a bug report (system, GPU, Wine, findings); home paths are hidden.")).clicked() {
                                copy = Some(v.report_md.clone());
                            }
                            again = secondary(ui, !job_running, "Check another prefix").clicked();
                        });
                    });
                });
            });

        egui::ScrollArea::vertical().id_salt("health-results").auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 820.0, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let all_clear = comps.is_empty() && problems.is_empty();
                    let shown = comps.len() + problems.len();
                    let serious = required > 0 || problems.iter().any(|(_, c)| *c == Certainty::Certain);
                    let col = if all_clear { p.ok } else if serious { p.wine_text } else { p.ink };
                    if all_clear {
                        ui.label(glyph(icon::CHECK, 96.0, col));
                    } else {
                        ui.label(RichText::new(shown.to_string()).size(120.0).family(bold()).color(col));
                    }
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add_space(26.0);
                        let (head, body) = if all_clear {
                            ("This prefix looks healthy", "Nothing to repair.")
                        } else if serious {
                            (
                                if shown == 1 { "item needs attention" } else { "items need attention" },
                                "Programs in this prefix may fail to start until these are dealt with.",
                            )
                        } else {
                            (
                                if shown == 1 { "item worth a look" } else { "items worth a look" },
                                "Nothing here is known to stop programs from starting.",
                            )
                        };
                        ui.label(RichText::new(t(head)).size(26.0).family(bold()));
                        ui.add(egui::Label::new(RichText::new(t(body)).color(p.muted)).wrap());
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(short_path(&prefix, 90)).family(bold()));
                    if secondary(ui, !job_running, format!("{}  Check again", icon::ARROW_CLOCKWISE)).clicked() {
                        recheck = true;
                    }
                });
                for i in &v.report.info {
                    ui.label(RichText::new(glyphs(i)).size(13.5).color(p.muted));
                }
                if v.report.launcher {
                    ui.add(
                        egui::Label::new(
                            RichText::new(t("Managed by a launcher (Steam/Proton, Lutris …): it sets DLL overrides and graphics layers when a game starts."))
                                .size(13.5)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                }
                if failed {
                    ui.add_space(10.0);
                    banner(ui, p.wine_text, icon::X_CIRCLE, "The last job failed", "Nothing is lost: a backup was taken first. The terminal shows what went wrong.");
                }
                ui.add_space(16.0);
                for (c, cert) in &comps {
                    let sel = v.selected.iter_mut().find(|(id, _)| *id == c.id);
                    card(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            if let Some((_, on)) = sel {
                                ui.checkbox(on, "");
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(c.name).size(17.0).family(bold()));
                                    match cert {
                                        Certainty::Certain => pill(ui, "Required", p.wine_text),
                                        Certainty::Likely => {
                                            ui.label(RichText::new(t("Optional")).size(13.0).color(p.muted));
                                        }
                                    }
                                });
                                for f in v.report.findings.iter().filter(|f| f.component.is_some_and(|x| x.id == c.id)) {
                                    ui.add(egui::Label::new(RichText::new(glyphs(&f.reason)).size(13.5).color(p.muted)).wrap());
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
                for (reason, cert) in &problems {
                    card(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t("Problem")).size(17.0).family(bold()));
                                match cert {
                                    Certainty::Certain => pill(ui, "Can't fix", p.wine_text),
                                    Certainty::Likely => pill(ui, "Maybe", p.warn),
                                }
                            });
                            ui.add(egui::Label::new(RichText::new(glyphs(reason)).size(13.5).color(p.muted)).wrap());
                        });
                    });
                    ui.add_space(6.0);
                }
                ui.add_space(20.0);
            });
        });

        if let Some(text) = copy {
            self.copy_text(text);
        }
        if again {
            self.health = None;
            self.health_error = None;
            self.reload_known_prefixes();
            return;
        }
        if recheck {
            self.start_health_check();
            return;
        }
        let busy = busy_in_prefix(&self.procs, &prefix);
        if full_backup {
            if busy.is_empty() {
                let args = vec![
                    "backup".to_string(),
                    "--prefix".into(),
                    prefix.display().to_string(),
                    "--full".into(),
                    "--note".into(),
                    "whole prefix (manual)".into(),
                ];
                self.run_cli("Backing up", args);
            } else {
                self.health_error = None;
                self.job_log.push(format!("close the programs running in this prefix first: {}", busy.join(", ")));
                self.job_result = Some(false);
            }
        }
        // görsel test: DEPFINDER_GUI_AUTO=plan|install (install'u onay penceresi tüketir)
        if matches!(self.auto_click.as_deref(), Some("plan" | "install")) && self.confirm.is_none() && !job_running && n_sel > 0 {
            if self.auto_click.as_deref() == Some("plan") {
                self.auto_click = None;
            }
            repair = true;
        }
        if repair && let Some(v) = &self.health {
            let ids: Vec<&'static str> = v.selected.iter().filter(|(_, on)| *on).map(|(id, _)| *id).collect();
            let mut args = vec!["fix".to_string()];
            for id in &ids {
                args.push("--component".into());
                args.push((*id).into());
            }
            args.push("--prefix".into());
            args.push(prefix.display().to_string());
            if let Some(w) = &v.wine {
                args.push("--wine".into());
                args.push(w.display().to_string());
            }
            args.push("--yes".into());
            self.install_names = comps.iter().filter(|(c, _)| ids.contains(&c.id)).map(|(c, _)| c.name.to_string()).collect();
            let wine = v.wine.clone();
            self.confirm = Some(Confirm::Install { args, plan: None, busy, full: false });
            self.compute_plan(ids, prefix, wine, None);
        }
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        title(ui, "Settings", "Saved to ~/.config/depfinder/config — the command-line tool uses the same file.");
        let default_backups = backup::default_backups_dir().map(|p| short_path(&p, 200)).unwrap_or_default();
        let default_cache = install::default_cache_dir().map(|p| short_path(&p, 200)).unwrap_or_default();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, |ui| {
                ui.label(RichText::new(t("Backups")).size(16.0).family(bold()));
                muted(ui, "A copy of the prefix registry is taken before every install.");
                ui.add_space(6.0);
                dir_setting(ui, "Backup folder", &mut self.settings.backup_dir, &default_backups, "Choose the backup folder");
                ui.horizontal(|ui| {
                    field_label(ui, "Keep per prefix");
                    ui.add(egui::DragValue::new(&mut self.settings.backups_per_prefix).range(1..=100).suffix(t(" backups")).speed(0.2));
                });
                muted(ui, "Older backups of the same prefix are deleted. Backups in the previous folder stay listed.");
            });
            ui.add_space(6.0);
            card(ui, |ui| {
                ui.label(RichText::new(t("Downloads")).size(16.0).family(bold()));
                muted(ui, "Installers (WebView2, Wine Mono …) are cached so they are not downloaded twice.");
                ui.add_space(6.0);
                dir_setting(ui, "Download cache", &mut self.settings.download_dir, &default_cache, "Choose the download cache folder");
            });
            ui.add_space(6.0);
            card(ui, |ui| {
                ui.label(RichText::new(t("Running apps")).size(16.0).family(bold()));
                ui.add_space(4.0);
                ui.checkbox(&mut self.settings.auto_scan, t("Scan newly started Windows programs automatically"));
            });
            ui.add_space(6.0);
            card(ui, |ui| {
                ui.label(RichText::new(t("Updates")).size(16.0).family(bold()));
                muted(ui, tf("DRIP {}. New versions are only announced, never installed by themselves.", &[&env!("CARGO_PKG_VERSION")]));
                ui.add_space(4.0);
                ui.checkbox(&mut self.settings.check_updates, t("Ask GitHub once a day whether a new version is out"));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if secondary(ui, !self.update_checking, "Check now").clicked() {
                        self.check_update(true);
                    }
                    if self.update_checking {
                        ui.add(egui::Spinner::new().color(pal().wine));
                    } else if let Some(v) = &self.update {
                        update_line(ui, v);
                    }
                    match &self.update_msg {
                        Some(Ok(m)) => {
                            ui.label(RichText::new(m).color(pal().ok));
                        }
                        Some(Err(e)) => {
                            ui.add(egui::Label::new(RichText::new(e).color(pal().wine_text)).wrap());
                        }
                        None => {}
                    }
                });
            });
            ui.add_space(6.0);
            card(ui, |ui| {
                ui.label(RichText::new(t("Appearance")).size(16.0).family(bold()));
                ui.add_space(4.0);
                let mut dark = self.settings_saved.dark_theme;
                if ui.checkbox(&mut dark, t("Dark theme (also the moon/sun button in the top bar)")).changed() {
                    self.set_theme(dark);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    field_label(ui, "Language");
                    let name = |code: &str| match code {
                        "en" => "English",
                        "tr" => "Türkçe",
                        "ru" => "Русский",
                        _ => t("Automatic"),
                    };
                    // açılır kutu yerine üst çubuktaki sekmeler gibi: seçili olan kalın + şarap kırmızısı alt çizgi
                    let current = self.settings_saved.language.clone();
                    ui.spacing_mut().item_spacing.x = 20.0;
                    for code in drip::config::LANGUAGES {
                        let on = current == *code;
                        let p = pal();
                        let j = job(name(code), 15.0, if on { p.ink } else { p.muted }, if on { bold() } else { FontFamily::Proportional });
                        let r = ui.add(egui::Label::new(j).sense(egui::Sense::click()));
                        if on {
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom() + 4.0, Stroke::new(2.0, p.wine));
                        }
                        if r.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if r.clicked() && !on {
                            self.set_language(code);
                        }
                    }
                });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let dirty = self.settings != self.settings_saved;
                if primary(ui, dirty, format!("{}  Save", icon::CHECK)).clicked() {
                    self.settings_msg = Some(match self.settings.save() {
                        Ok(p) => {
                            self.settings_saved = self.settings.clone();
                            self.reload_backups();
                            Ok(tf("Saved to {}", &[&p.display()]))
                        }
                        Err(e) => Err(format!("{e:#}")),
                    });
                }
                if secondary(ui, dirty, "Discard changes").clicked() {
                    self.settings = self.settings_saved.clone();
                    self.settings_msg = None;
                }
                if secondary(ui, self.settings != Config::default(), "Reset to defaults").clicked() {
                    self.settings = Config::default();
                }
                match &self.settings_msg {
                    Some(Ok(m)) => {
                        ui.label(RichText::new(m).color(pal().ok));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(pal().wine_text));
                    }
                    None => {}
                }
            });
        });
    }

    /// Terminal: yalnızca istenince açılır; düz siyah üstüne beyaz yazı, çıktı olduğu gibi.
    fn ui_terminal(&mut self, ui: &mut egui::Ui) {
        let white = Color32::WHITE;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Terminal")).monospace().color(white));
            if self.job_running {
                ui.add(egui::Spinner::new().size(12.0).color(white));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(glyph(icon::X, 15.0, white)).frame(false)).on_hover_text(t("Hide terminal")).clicked() {
                    self.terminal_open = false;
                }
                ui.checkbox(&mut self.show_wine_debug, RichText::new(t("Wine debug output")).monospace().color(white));
            });
        });
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if self.job_log.is_empty() {
                ui.label(RichText::new(t("Nothing has run yet.")).monospace().color(Color32::GRAY));
            }
            for l in &self.job_log {
                if !self.show_wine_debug && is_wine_debug(l) {
                    continue;
                }
                ui.label(RichText::new(l).monospace().color(white));
            }
        });
    }

    fn ui_confirm(&mut self, ctx: &egui::Context) {
        let Some(c) = self.confirm.clone() else { return };
        let mut close = false;
        let mut run: Option<(String, Vec<String>)> = None;
        let mut launch: Option<target::Target> = None;
        let resp = egui::Modal::new(egui::Id::unique("depfinder-confirm"))
            .frame(egui::Frame::new().fill(pal().bg).stroke(Stroke::new(2.0, pal().ink)).corner_radius(0).inner_margin(Margin::same(26)))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                match &c {
                    Confirm::Install { args, plan, busy, full } => {
                        ui.label(RichText::new(t("Install plan")).heading());
                        muted(ui, "Review what will be changed in this prefix.");
                        ui.add_space(8.0);
                        match plan {
                            None => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    muted(ui, "Preparing the plan…");
                                });
                            }
                            Some(Err(e)) => banner(ui, pal().wine_text, icon::X_CIRCLE, "Could not prepare a plan", &glyphs(e)),
                            Some(Ok(p)) if p.steps.is_empty() => {
                                banner(ui, pal().ok, icon::CHECK_CIRCLE, "Nothing left to install", "Everything selected is already present.");
                            }
                            Some(Ok(p)) => {
                                for (i, s) in p.steps.iter().enumerate() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new((i + 1).to_string()).size(15.0).color(pal().wine_text).family(bold()));
                                        ui.label(RichText::new(s).color(if is_blocked(s) { pal().wine_text } else { pal().ink }));
                                    });
                                }
                                if let Some(w) = &p.warning {
                                    ui.add_space(6.0);
                                    banner(ui, pal().warn, icon::WARNING, "This Wine will update the prefix", w);
                                }
                            }
                        }
                        if !busy.is_empty() {
                            ui.add_space(6.0);
                            banner(
                                ui,
                                pal().warn,
                                icon::WARNING,
                                "Programs are running in this prefix",
                                &tf("Close them before installing:\n{}", &[&busy.join("\n")]),
                            );
                        }
                        ui.add_space(6.0);
                        let shield = if *full {
                            "The whole prefix is backed up first (every file); restore it any time from Backups."
                        } else {
                            "The registry is backed up first; restore it any time from Backups."
                        };
                        muted(ui, format!("{}  {}", icon::SHIELD_CHECK, t(shield)));
                        let mut f = *full;
                        if ui.checkbox(&mut f, t("Back up the whole prefix instead (slower, needs as much free space as the prefix)")).changed()
                            && let Some(Confirm::Install { full, .. }) = &mut self.confirm
                        {
                            *full = f;
                        }
                        ui.add_space(12.0);
                        let mut args = args.clone();
                        if *full {
                            args.push("--full-backup".into());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let ready = matches!(plan, Some(Ok(p)) if p.steps.iter().any(|x| !is_blocked(x)));
                            if ready && self.auto_click.as_deref() == Some("install") {
                                self.auto_click = None;
                                run = Some(("Installing".into(), args.clone()));
                            }
                            if primary(ui, ready, format!("{}  Install", icon::DOWNLOAD_SIMPLE)).clicked() {
                                run = Some(("Installing".into(), args.clone()));
                            }
                            if secondary(ui, true, "Cancel").clicked() {
                                close = true;
                            }
                        });
                    }
                    Confirm::Restore { name, prefix, full } => {
                        ui.label(RichText::new(t("Restore backup")).heading());
                        ui.add_space(6.0);
                        muted(ui, tf("Backup  {}", &[&name]));
                        muted(ui, tf("Prefix  {}", &[&prefix.display()]));
                        ui.add_space(6.0);
                        if *full {
                            ui.add(egui::Label::new(t("The whole prefix goes back to the saved state. Everything written into it since then is undone, including game saves stored inside the prefix.")).wrap());
                            muted(ui, "The current prefix is not deleted: it is moved next to it (.<name>.drip-old-<time>).");
                        } else {
                            ui.label(t("system.reg, user.reg and userdef.reg go back to the saved state."));
                            muted(ui, "Installed files are kept. Refused while a program runs in the prefix.");
                        }
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, true, format!("{}  Restore", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                                run = Some(("Restoring".into(), vec!["restore".into(), name.clone(), "--yes".into()]));
                            }
                            if secondary(ui, true, "Cancel").clicked() {
                                close = true;
                            }
                        });
                    }
                    Confirm::Launch { target, warning } => {
                        ui.label(RichText::new(t("Start the program?")).heading());
                        ui.add_space(6.0);
                        banner(ui, pal().warn, icon::WARNING, "This Wine will update the prefix", warning);
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, true, "Start").clicked() {
                                launch = Some(target.clone());
                            }
                            if secondary(ui, true, "Cancel").clicked() {
                                close = true;
                            }
                        });
                    }
                    Confirm::SteamOption => {
                        ui.label(RichText::new(t("Start this game from Steam")).heading());
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(t("Steam has to start its own games. In the game's Properties, write this under Launch options, then start the game. The report appears on the Last run page.")).wrap());
                        ui.add_space(6.0);
                        ui.label(RichText::new(drip::launch::STEAM_OPTION).monospace().size(15.0));
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, true, "Copy").clicked() {
                                ui.ctx().copy_text(drip::launch::STEAM_OPTION.into());
                                close = true;
                            }
                            if secondary(ui, true, "Close").clicked() {
                                close = true;
                            }
                        });
                    }
                    Confirm::FixLast => {
                        ui.label(RichText::new(t("Install from last run")).heading());
                        ui.add_space(6.0);
                        ui.label(t("Everything the last `drip run` found missing is installed into that run's prefix."));
                        muted(ui, format!("{}  {}", icon::SHIELD_CHECK, t("The registry is backed up first.")));
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, true, format!("{}  Install", icon::DOWNLOAD_SIMPLE)).clicked() {
                                run = Some(("Installing".into(), vec!["fix".into(), "--last".into(), "--yes".into()]));
                            }
                            if secondary(ui, true, "Cancel").clicked() {
                                close = true;
                            }
                        });
                    }
                }
            });
        if resp.should_close() {
            close = true;
        }
        if let Some(target) = launch {
            self.confirm = None;
            self.start_run(target);
        } else if let Some((title, args)) = run {
            if !matches!(c, Confirm::Install { .. }) {
                self.rescan_after_job = None;
            }
            if matches!(c, Confirm::Install { .. }) {
                if self.page == Page::Health {
                    self.health_after_job = true;
                } else {
                    self.stage = Stage::Installing;
                }
            }
            self.confirm = None;
            self.run_cli(&title, args);
        } else if close {
            self.confirm = None;
            self.rescan_after_job = None;
        }
    }

    fn maybe_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frames += 1;
        let plan_pending = matches!(&self.confirm, Some(Confirm::Install { plan: None, .. }));
        let pending = self.scanning
            || self.health_checking
            || self.run_loading
            || (self.job_running && !(self.live_shot && self.job_log.len() > 2))
            || plan_pending
            || self.auto_click.is_some()
            || self.auto.values().any(|a| matches!(a, AutoScan::Running));
        if self.frames >= 40 && self.frames.is_multiple_of(20) && (!pending || self.frames > 60_000) {
            self.screenshot = None;
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                if let Err(e) = write_png(&path, img.width(), img.height(), img.pixels()) {
                    eprintln!("could not write screenshot: {e}");
                }
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
        ctx.request_repaint();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_messages();
        self.refresh_procs();
        ctx.request_repaint_after(Duration::from_secs(2));

        egui::Panel::top("header")
            .exact_size(80.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin {
                left: HEADER_MARGIN as i8,
                right: HEADER_MARGIN as i8,
                top: HEADER_TOP as i8,
                bottom: 0,
            }))
            .show(ui, |ui| self.ui_header(ui));
        if self.terminal_open {
            egui::Panel::bottom("terminal")
                .default_size(260.0)
                .min_size(120.0)
                .resizable(true)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(Margin::symmetric(16, 8)))
                .show(ui, |ui| self.ui_terminal(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin { left: 36, right: 36, top: 26, bottom: 10 })).show(ui, |ui| {
            match self.page {
                Page::Running => self.ui_running(ui),
                Page::Scan => self.ui_scan(ui),
                Page::LastRun => self.ui_last_run(ui),
                Page::Backups => self.ui_backups(ui),
                Page::Settings => self.ui_settings(ui),
                Page::Health => self.ui_health(ui),
            }
        });
        self.ui_confirm(&ctx);
        window_frame(&ctx);
        self.maybe_screenshot(&ctx);
    }
}

/// Ortalanmış, en fazla `max` genişlikte sütun.
fn column<R>(ui: &mut egui::Ui, max: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let w = ui.available_width().min(max);
    let pad = ((ui.available_width() - w) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(w);
            add(ui)
        })
        .inner
    })
    .inner
}

/// Üst çubuğun yatay iç boşluğu ve pencere düğmesi boyutu.
const HEADER_MARGIN: f32 = 36.0;
const WIN_BUTTON: Vec2 = Vec2::new(44.0, 30.0);
/// Pencere düğmeleri bu şeridin içinde (en üstte); logo, sekmeler ve tema/terminal altında kalır.
const HEADER_TOP: f32 = 18.0;

/// Üst çubuktaki ikon düğmesi (tema, terminal).
fn win_button(ui: &mut egui::Ui, g: &str, close: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 32.0), egui::Sense::hover());
    win_button_at(ui, rect, g, close)
}

/// Verilen yerde ikon düğmesi; üstüne gelince zemin, kapat düğmesinde şarap kırmızısı.
fn win_button_at(ui: &mut egui::Ui, rect: egui::Rect, g: &str, close: bool) -> egui::Response {
    let p = pal();
    let r = ui.interact(rect, ui.scope_id().with(("winbtn", g)), egui::Sense::click());
    let hot = r.hovered();
    if hot {
        ui.painter().rect_filled(rect, 0.0, if close { p.wine } else { p.hover });
    }
    let col = if hot && close { LIGHT.bg } else { p.ink };
    // ortalanmış tek ikon: yazı hizası için yapılan kaydırmayı geri al
    let c = rect.center() + Vec2::new(0.0, -ICON_Y_OFFSET * 16.0);
    ui.painter().text(c, egui::Align2::CENTER_CENTER, g, FontId::new(16.0, icons()), col);
    r
}

/// Çerçevesiz pencere: kenarlardan boyutlandırma ve ince dış kenar.
fn window_frame(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    let rect = ctx.content_rect();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if !maximized {
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("window-edge")))
            .rect_stroke(rect, 0.0, Stroke::new(1.0, pal().faint), egui::StrokeKind::Inside);
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let m = 6.0;
        let (l, r, t, b) = (pos.x - rect.left() < m, rect.right() - pos.x < m, pos.y - rect.top() < m, rect.bottom() - pos.y < m);
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, ..) => Some(D::West),
            (_, true, ..) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (.., true) => Some(D::South),
            _ => None,
        };
        if let Some(d) = dir {
            ctx.set_cursor_icon(match d {
                D::North | D::South => egui::CursorIcon::ResizeVertical,
                D::East | D::West => egui::CursorIcon::ResizeHorizontal,
                D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
                D::NorthEast | D::SouthWest => egui::CursorIcon::ResizeNeSw,
            });
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
            }
        }
    }
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.allocate_ui_with_layout(Vec2::new(130.0, CONTROL_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(130.0);
        ui.label(RichText::new(t(text)).color(pal().muted));
    });
}

/// Dizin ayarı: boş = varsayılan (ipucu olarak gösterilir).
fn dir_setting(ui: &mut egui::Ui, label: &str, value: &mut Option<PathBuf>, default: &str, pick_title: &str) {
    let mut text = value.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    ui.horizontal(|ui| {
        field_label(ui, label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary(ui, value.is_some(), "Default").clicked() {
                *value = None;
            }
            if secondary(ui, true, "Browse…").clicked()
                && let Some(p) = pick_file(pick_title, false)
            {
                *value = Some(PathBuf::from(p));
            }
            if text_field(ui, &mut text, &tf("default: {}", &[&default]), ui.available_width()).changed() {
                *value = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
            }
        });
    });
}

/// Pencere boyutu; test için `DEPFINDER_GUI_SIZE=GxY` ile değiştirilebilir.
fn gui_size() -> [f32; 2] {
    std::env::var("DEPFINDER_GUI_SIZE")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?])))
        .unwrap_or([1120.0, 760.0])
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DRIP")
            .with_decorations(false)
            .with_app_id("drip")
            .with_icon(std::sync::Arc::new(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/drip-icon-256.png")).unwrap_or_default(),
            ))
            .with_inner_size(gui_size())
            .with_min_inner_size([820.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("DRIP", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))))
}

// ---------------------------------------------------------------------- yardımcılar

/// Gömülü PNG → doku (logo).
fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

fn scan_target(t: &str, prefix: Option<PathBuf>) -> Result<ScanView, String> {
    let target = target::resolve(t, prefix).map_err(|e| format!("{e:#}"))?;
    let report = drip::scan::scan_with(&target.exe, &Prefix::new(&target.prefix), target.wine.as_deref())
        .map_err(|e| format!("{e:#}"))?;
    let source = if target.wine.is_some() { "wine of the running process" } else { "" };
    let runner = match install::choose_runner(&target.prefix, target.wine.clone(), source) {
        Ok(r) => r.describe(),
        Err(e) => format!("cannot install: {e:#}"),
    };
    let selected = report.components().iter().map(|(c, cert)| (c.id, *cert == Certainty::Certain)).collect();
    let pfx = Prefix::new(&target.prefix);
    let gfx = drip::gfx::Layer::ALL
        .into_iter()
        .filter_map(|layer| {
            let current = drip::gfx::effective(layer, &pfx, &target.exe, report.is_64).map(|(v, _)| v);
            let flagged = report.findings.iter().any(|f| f.component.is_some_and(|c| c.id == layer.id()));
            let uses = match layer {
                drip::gfx::Layer::Dxvk => report.uses_d3d,
                drip::gfx::Layer::Vkd3d => report.uses_d3d12,
            };
            if !(uses || flagged || current.is_some()) {
                return None;
            }
            let pick = match drip::gfx::assess(layer, &pfx, &target.exe, report.is_64, None) {
                Some(drip::gfx::Assessment::Incompatible { suggest, .. }) => suggest,
                _ => layer.legacy_version().to_string(),
            };
            Some(GfxRow { layer, current, flagged, pick })
        })
        .collect();
    let report_md = drip::bugreport::markdown(&drip::bugreport::Subject::Scan(&report), &target.prefix, target.wine.as_deref());
    Ok(ScanView { target, report, runner, selected, gfx, report_md })
}

/// "DRIP 0.6.0 is out" satırı; tıklanınca sürüm sayfasını açar.
fn update_line(ui: &mut egui::Ui, version: &str) {
    let r = ui
        .add(egui::Label::new(job(&tf("DRIP {} is out — see what's new", &[&version]), 15.0, pal().wine_text, bold())).sense(egui::Sense::click()))
        .on_hover_text(drip::update::PAGE);
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        let _ = Command::new("xdg-open").arg(drip::update::PAGE).spawn();
    }
}

fn file_label(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Kurulamayan plan adımı (Action::Unavailable metni)
fn is_blocked(step: &str) -> bool {
    step.contains("CANNOT INSTALL") || step.contains("KURULAMIYOR")
}

/// Wine'ın kendi hizmet süreçleri (services.exe, explorer.exe …)
fn is_system(p: &WineProcess) -> bool {
    p.windows_exe.as_deref().is_none_or(|e| {
        let e = e.to_ascii_lowercase();
        let name = e.rsplit(['\\', '/']).next().unwrap_or(&e);
        // yardımcı süreçler: WebView2 alt süreçleri, Proton'un erişilebilirlik köprüsü, Steam/umu kabukları
        e.starts_with("c:\\windows\\")
            || matches!(name, "umu.exe" | "xalia.exe" | "msedgewebview2.exe" | "steam.exe" | "crashpad_handler.exe")
    })
}

fn busy_in_prefix(procs: &[WineProcess], prefix: &Path) -> Vec<String> {
    let want = backup::canonical_prefix(prefix);
    procs
        .iter()
        .filter(|p| !is_system(p) && p.prefix.as_deref().map(backup::canonical_prefix).as_ref() == Some(&want))
        .map(|p| format!("PID {}  {}", p.pid, p.windows_exe.as_deref().unwrap_or("?")))
        .collect()
}

/// GUI ile aynı dizindeki `drip`, yoksa PATH'teki.
fn cli_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("drip")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("drip"))
}

fn pick_file(title: &str, file: bool) -> Option<String> {
    let mut c = Command::new("zenity");
    c.args(["--file-selection", "--title", t(title)]);
    if file {
        c.args(["--file-filter", "Windows programs | *.exe *.EXE", "--file-filter", "All files | *"]);
    } else {
        c.arg("--directory");
    }
    let out = c.output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// "0210:err:ole:…", "wine: …" gibi gürültü
fn is_wine_debug(l: &str) -> bool {
    let t = l.trim_start();
    let hex = t.split(':').next().is_some_and(|h| (4..=8).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit() || c == '.'));
    (hex && (t.contains(":err:") || t.contains(":fixme:") || t.contains(":warn:") || t.contains(":trace:")))
        || t.starts_with("err:")
        || t.starts_with("fixme:")
        || t.starts_with("wine: ")
        || t.starts_with("wineserver: ")
        || t.starts_with("the winbind package")
}

/// Inter/DejaVu yoksa varsayılan fontta bu oklar kutu olur.
fn glyphs(s: &str) -> String {
    s.replace('→', "»").replace('←', "«")
}

fn short_path(p: &Path, max: usize) -> String {
    let mut s = p.display().to_string();
    if let Some(home) = std::env::var_os("HOME") {
        let h = home.to_string_lossy().to_string();
        if let Some(rest) = s.strip_prefix(&h) {
            s = format!("~{rest}");
        }
    }
    let n = s.chars().count();
    if n > max {
        let tail: String = s.chars().skip(n - max + 1).collect();
        format!("…{tail}")
    } else {
        s
    }
}

/// .../GE-Proton11-16-x86_64/files/lib/wine/x86_64-unix → GE-Proton11-16-x86_64; /usr/bin → System Wine
fn wine_name(dir: &Path) -> String {
    for a in dir.ancestors() {
        if a.file_name().is_some_and(|n| n == "files")
            && let Some(n) = a.parent().and_then(|p| p.file_name()) {
                return n.to_string_lossy().into_owned();
            }
    }
    if dir.starts_with("/usr") {
        return t("System Wine").into();
    }
    short_path(dir, 30)
}

/// Sıkıştırmasız (deflate "stored") PNG — yalnızca test ekran görüntüleri için.
fn write_png(path: &Path, w: usize, h: usize, px: &[Color32]) -> std::io::Result<()> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity(h * (w * 4 + 1));
    for y in 0..h {
        raw.push(0);
        for c in &px[y * w..(y + 1) * w] {
            raw.extend([c.r(), c.g(), c.b(), c.a()]);
        }
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out)
}
