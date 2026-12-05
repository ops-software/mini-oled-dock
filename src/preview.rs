//! OFFSCREEN preview (`dock.exe --preview <folder>`): renders the bar and the popups with
//! FAKE data on the REAL drawing paths (`render::layout/paint`, `Content::size/paint` on `Surface`)
//! and writes PNGs (WIC, `icons::save_png`) composited over a wallpaper-like background, at DPI 120 and 96.
//!
//! Creates NO windows, does NOT touch taskbar/hook/single instance, does NOT call the system for data
//! (no shell/notif/tray threads). Meant for non-elevated designers iterating on the design:
//! build with `DOCK_NO_MANIFEST=1` (manifest without `requireAdministrator`).
//!
//! Files produced for each preview: `<name>.png` (DPI 120) and `<name>_96.png` (DPI 96).
//! The Settings window pages are `settings_<page>.png` (DPI 144), `settings_<page>_96.png` (DPI 96) and
//! `settings_<page>_it.png` (144, Italian).
//! Errors go to stderr (the async logger is not started in this mode).
//!
//! HOOKs used in other people's files (marked `PREVIEW-HOOK`): `render::snapshot_pixels`,
//! `Surface::snapshot_pixels`, `notif::preview_set_state`, `popup_tray::preview_new`,
//! `picker::preview_pixels`.
//!
//! The default bar has no battery (existing bar PNGs stay unchanged); `bar_battery*` and `popup_battery`
//! show the mock battery (`mock_battery`).

use std::path::Path;
use std::sync::Arc;

use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

use crate::audio::{DeviceKind, OutputDevice, VolumeState};
use crate::battery::{BatteryStatus, PowerMode};
use crate::config::{Background, Config, DisplayMode};
use crate::icons::{self, IconBitmap};
use crate::metrics::Usage;
use crate::net::{NetInfo, NetKind, NetStatus};
use crate::notif::{self, NotifAccess, NotifItem, NotifState};
use crate::popup::{Content, DataEvent};
use crate::render::{self, AppView, BarSizes, Indicator, ItemId, Lift, Metrics, Plate, Scene, SystemView, TrayIcon};
use crate::surface::Surface;
use crate::ui::Screen;

thread_local! {
    /// Bar style of the next `render_bar` (sizes, background, opacity): applied to the config of the
    /// bar; a no-op except for the style variants.
    static STYLE: std::cell::Cell<Style> = const { std::cell::Cell::new(no_style) };
    /// Battery of the next `render_bar`: none by default, so every existing bar PNG is unchanged.
    static BATTERY: std::cell::Cell<BatteryStatus> = const { std::cell::Cell::new(BatteryStatus::NONE) };
    /// Item of the next `render_bar` that carries the keyboard focus ring (`Scene::focus`); none by default.
    static FOCUS: std::cell::Cell<Option<ItemId>> = const { std::cell::Cell::new(None) };
    /// Peek chips on the next `render_bar` (`Scene::chips`); off by default.
    static CHIPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Keyboard ring on the nav row of the next Settings window (`Frame::ring`); off by default.
    static RING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A bar style variant: edits the config the bar is drawn with.
type Style = fn(&mut Config);

fn no_style(_: &mut Config) {}

/// Rendered DPIs and file suffix (120 is the "main" file).
const DPIS: [(u32, &str); 2] = [(120, ""), (96, "_96")];

/// What `run` renders, read once from the environment (see `Plan::try_from_vars`). Without any variable it is
/// the legacy run that writes the README images; with `DOCK_PREVIEW_DPI` it is one cell of the golden matrix.
struct Plan {
    /// Matrix mode: one DPI, no legacy extras, versions pinned to 0.0.0.
    matrix: bool,
    dpi: u32,
    /// Matrix mode: every image in Italian.
    italian: bool,
    /// Matrix mode: GDI text is not drawn (layout unchanged).
    no_text: bool,
}

impl Plan {
    /// The legacy run: nothing set.
    const LEGACY: Plan = Plan { matrix: false, dpi: 0, italian: false, no_text: false };

    /// Parses `DOCK_PREVIEW_DPI` (72..=384), `DOCK_PREVIEW_LANG` (`en` or `it`) and `DOCK_PREVIEW_NOTEXT`
    /// (`1`). A value that does not parse is an error, so a typo never silently gives the legacy run; LANG and
    /// NOTEXT without DPI are errors too.
    fn try_from_vars(dpi: Option<&str>, lang: Option<&str>, notext: Option<&str>) -> Result<Plan, String> {
        let Some(dpi) = dpi else {
            if lang.is_some() || notext.is_some() {
                return Err("DOCK_PREVIEW_LANG and DOCK_PREVIEW_NOTEXT need DOCK_PREVIEW_DPI".to_string());
            }
            return Ok(Plan::LEGACY);
        };
        let dpi = match dpi.trim().parse::<u32>() {
            Ok(n) if (72..=384).contains(&n) => n,
            _ => return Err(format!("DOCK_PREVIEW_DPI={dpi:?} is not a number from 72 to 384")),
        };
        let italian = match lang {
            None | Some("en") => false,
            Some("it") => true,
            Some(other) => return Err(format!("DOCK_PREVIEW_LANG={other:?} is not en or it")),
        };
        let no_text = match notext {
            None => false,
            Some("1") => true,
            Some(other) => return Err(format!("DOCK_PREVIEW_NOTEXT={other:?} is not 1")),
        };
        Ok(Plan { matrix: true, dpi, italian, no_text })
    }

    /// Rendered DPIs of the bar and the popups, with the file suffix.
    fn dpis(&self) -> Vec<(u32, &'static str)> {
        if self.matrix {
            vec![(self.dpi, "")]
        } else {
            DPIS.to_vec()
        }
    }

    /// Rendered DPIs of the Settings pages, with the file suffix.
    fn settings_dpis(&self) -> Vec<(u32, &'static str)> {
        if self.matrix {
            vec![(self.dpi, "")]
        } else {
            SETTINGS_DPIS.to_vec()
        }
    }

    /// The config every image starts from: defaults, in Italian for an Italian cell.
    fn base_config(&self) -> Config {
        let language = if self.italian { crate::config::Language::It } else { crate::config::Language::Auto };
        Config { language, ..Config::default() }
    }
}

/// The plan of this process, or the error message when the variables are wrong.
fn plan_result() -> &'static Result<Plan, String> {
    static PLAN: std::sync::OnceLock<Result<Plan, String>> = std::sync::OnceLock::new();
    PLAN.get_or_init(|| {
        let var = |name: &str| std::env::var(name).ok();
        Plan::try_from_vars(
            var("DOCK_PREVIEW_DPI").as_deref(),
            var("DOCK_PREVIEW_LANG").as_deref(),
            var("DOCK_PREVIEW_NOTEXT").as_deref(),
        )
    })
}

/// The plan of this process; the legacy one when the variables are wrong (`run` has already refused to start).
fn plan() -> &'static Plan {
    match plan_result() {
        Ok(p) => p,
        Err(_) => &Plan::LEGACY,
    }
}

/// True while `run` renders a matrix cell (false in every other mode and in unit tests).
static MATRIX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The installed version of the mock Updates status (0.0.0 in matrix mode, like `version_text`).
fn installed_version() -> crate::update_release::Version {
    use crate::update_release::Version;
    if MATRIX.load(std::sync::atomic::Ordering::Relaxed) {
        Version::default()
    } else {
        Version::current()
    }
}

/// True while `run` renders a matrix cell (dates are then shown in UTC so a golden does not depend on the machine).
pub(crate) fn matrix() -> bool {
    MATRIX.load(std::sync::atomic::Ordering::Relaxed)
}

/// The version the About row and the mock Updates status show: pinned to 0.0.0 in matrix mode so a release
/// bump does not change a golden image.
pub(crate) fn version_text() -> &'static str {
    if MATRIX.load(std::sync::atomic::Ordering::Relaxed) {
        "0.0.0"
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

// ------------------------------------------------------------------ mock icons

/// 5x7 glyph (rows of 5 bits, MSB on the left) for the letters used by the mock icons.
fn glyph5x7(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        _ => [0b11111; 7],
    }
}

/// Coverage (0..1) of a rounded square `size` x `size` at pixel `(x, y)` (SDF).
fn rounded_cov(x: i32, y: i32, size: i32, radius: f32) -> f32 {
    let half = size as f32 / 2.0;
    let (px, py) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
    let (qx, qy) = (px.abs() - (half - radius), py.abs() - (half - radius));
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    let d = outside + inside - radius;
    (0.5 - d).clamp(0.0, 1.0)
}

/// Mock icon `size` x `size`: rounded square `rgb` with a white letter. Premultiplied.
pub(crate) fn mock_icon(letter: char, rgb: u32, size: i32) -> IconBitmap {
    let size = size.max(8);
    let mut bmp = IconBitmap::new(size as u32, size as u32);
    let (r, g, b) = (((rgb >> 16) & 255) as f32, ((rgb >> 8) & 255) as f32, (rgb & 255) as f32);
    let rows = glyph5x7(letter);
    let lh = size as f32 * 0.56;
    let lw = lh * 5.0 / 7.0;
    let (gx0, gy0) = ((size as f32 - lw) / 2.0, (size as f32 - lh) / 2.0);
    for y in 0..size {
        for x in 0..size {
            let cov = rounded_cov(x, y, size, size as f32 * 0.26);
            if cov <= 0.0 {
                continue;
            }
            // Coverage of the letter: 4x4 subsamples mapped onto the 5x7 glyph.
            let mut lit = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let fx = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let fy = y as f32 + (sy as f32 + 0.5) / 4.0;
                    let (u, v) = ((fx - gx0) / lw * 5.0, (fy - gy0) / lh * 7.0);
                    if (0.0..5.0).contains(&u)
                        && (0.0..7.0).contains(&v)
                        && rows[v as usize] >> (4 - u as usize) & 1 == 1
                    {
                        lit += 1;
                    }
                }
            }
            let l = lit as f32 / 16.0;
            let mix = |c: f32| (c * (1.0 - l) + 255.0 * l) * cov;
            let a = (cov * 255.0 + 0.5) as u32;
            bmp.pixels[(y * size + x) as usize] =
                (a << 24) | ((mix(r) + 0.5) as u32) << 16 | ((mix(g) + 0.5) as u32) << 8 | (mix(b) + 0.5) as u32;
        }
    }
    bmp
}

// ------------------------------------------------------------------ composition

/// Opaque wallpaper-like background: gradient #2a2f3a -> #10131a plus a light "window" in the
/// right half, to make transparency and border visible on both dark and light.
/// `window_top` = ordinate where the light window starts.
fn wallpaper(w: i32, h: i32, window_top: i32) -> Vec<u32> {
    let mut out = vec![0u32; (w * h) as usize];
    let (c0, c1) = ((0x2au32, 0x2fu32, 0x3au32), (0x10u32, 0x13u32, 0x1au32));
    for y in 0..h {
        let t = y as f32 / (h - 1).max(1) as f32;
        let lerp = |a: u32, b: u32| (a as f32 + (b as f32 - a as f32) * t + 0.5) as u32;
        let (mut r, mut g, mut b) = (lerp(c0.0, c1.0), lerp(c0.1, c1.1), lerp(c0.2, c1.2));
        for x in 0..w {
            if x >= w * 55 / 100 && y >= window_top {
                // Light window with a slightly darker title bar.
                let (wr, wg, wb) = if y < window_top + 28 { (0xb8, 0xbe, 0xca) } else { (0xe3, 0xe6, 0xec) };
                (r, g, b) = (wr, wg, wb);
            }
            out[(y * w + x) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
    }
    out
}

/// Composites `src` (premultiplied) onto `bg` (opaque) at `(ox, oy)`.
#[allow(clippy::too_many_arguments)] // preview helper: explicit coordinates
fn composite(bg: &mut [u32], bw: i32, bh: i32, src: &[u32], sw: i32, sh: i32, ox: i32, oy: i32) {
    for y in 0..sh {
        let dy = oy + y;
        if dy < 0 || dy >= bh {
            continue;
        }
        for x in 0..sw {
            let dx = ox + x;
            if dx < 0 || dx >= bw {
                continue;
            }
            let s = src[(y * sw + x) as usize];
            let a = s >> 24;
            if a == 0 {
                continue;
            }
            let d = &mut bg[(dy * bw + dx) as usize];
            let inv = 255 - a;
            let ch = |sh_: u32| {
                let sc = (s >> sh_) & 255;
                let dc = (*d >> sh_) & 255;
                (sc + (dc * inv + 127) / 255).min(255)
            };
            *d = 0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0);
        }
    }
}

/// Writes `pixels` (opaque) as a PNG in `dir/file`.
fn write_png(dir: &Path, file: &str, w: i32, h: i32, pixels: Vec<u32>) -> bool {
    let bmp = IconBitmap { width: w as u32, height: h as u32, pixels };
    let path = dir.join(file);
    if icons::save_png(&path, &bmp) {
        println!("written {}", path.display());
        true
    } else {
        eprintln!("preview: writing {} failed", path.display());
        false
    }
}

// ------------------------------------------------------------------ mock data

struct MockIcons {
    apps: Vec<IconBitmap>,
    tray: Vec<IconBitmap>,
}

/// (name, letter, color, indicator, dimmed)
const APPS: [(&str, char, u32, Indicator, bool); 4] = [
    ("Discord", 'D', 0x5865F2, Indicator::Active, false),
    ("Steam", 'S', 0x2A6A93, Indicator::Open, false),
    ("Firefox", 'F', 0xE8590C, Indicator::Open, false),
    ("VS Code", 'V', 0x0E7AC4, Indicator::None, true),
];

/// Mock tray icons: the first `TRAY_BAR` are shown in the bar, the rest are hidden by the user (overflow).
const TRAY: [(char, u32); 9] = [
    ('T', 0x6264A7),
    ('S', 0x8E3A9B),
    ('O', 0x0F6CBD),
    ('B', 0x0082FC),
    ('N', 0x5E9400),
    ('W', 0x2E8B57),
    ('C', 0x3AA0D8),
    ('M', 0xD44638),
    ('P', 0x7A7F8A),
];
const TRAY_BAR: usize = 6;
/// Names of the mock tray apps (same order as `TRAY`).
const TRAY_NAMES: [&str; 9] =
    ["Teams", "Slack", "OneDrive", "Bluetooth", "NVIDIA", "Wi-Fi", "Cloud Sync", "Mail", "Printer"];

/// Mock icons at the sizes `s` (app and tray icons at their exact pixel size, like the shell
/// thread and the tray host deliver them).
fn mock_icons(m: Metrics, s: BarSizes) -> MockIcons {
    MockIcons {
        apps: APPS.iter().map(|a| mock_icon(a.1, a.2, s.icon_px(m))).collect(),
        tray: TRAY.iter().map(|t| mock_icon(t.0, t.1, s.tray_px(m))).collect(),
    }
}

fn mock_notifications() -> NotifState {
    let item = |id: u32, app: &str, title: &str, body: &str, time: &str| NotifItem {
        id,
        app: app.to_string(),
        title: title.to_string(),
        body: body.to_string(),
        time_ft: 0,
        time_text: time.to_string(),
        icon_key: format!("name:{app}"),
        aumid: String::new(),
    };
    NotifState {
        access: NotifAccess::Allowed,
        items: vec![
            item(
                1,
                "Discord",
                "Marco",
                "See you tonight at 9 on the server? I will bring the new game, already downloaded everything.",
                "14:28",
            ),
            item(2, "Mail", "Weekly summary", "You have 12 new unread messages in your Inbox.", "13:05"),
            item(3, "Windows Update", "Updates available", "", "Yesterday 22:41"),
        ],
        dnd: Some(false),
    }
}

fn mock_outputs() -> Vec<OutputDevice> {
    let dev = |id: &str, name: &str, d: bool, kind: DeviceKind| OutputDevice {
        id: id.to_string(),
        name: name.to_string(),
        is_default: d,
        kind,
    };
    vec![
        dev("a", "Speakers (Realtek Audio)", true, DeviceKind::Speaker),
        dev("b", "Headphones (Bluetooth WH-1000XM5)", false, DeviceKind::Headphones),
        dev("c", "Headset (USB Gaming Headset)", false, DeviceKind::Headset),
        dev("d", "Monitor (NVIDIA High Definition Audio)", false, DeviceKind::Display),
        dev("e", "Line Out (Realtek Audio)", false, DeviceKind::LineOut),
        dev("f", "Digital Output (S/PDIF)", false, DeviceKind::Digital),
    ]
}

/// Mock spatial sound: Off, Windows Sonic (current), Dolby Atmos for Headphones.
fn mock_spatial() -> crate::audio::SpatialState {
    use crate::audio::{SpatialKind, SpatialOption};
    let opt = |kind, subtype: &str| SpatialOption { kind, subtype: subtype.to_string() };
    crate::audio::SpatialState {
        options: vec![
            opt(SpatialKind::Off, ""),
            opt(SpatialKind::WindowsSonic, "sonic"),
            opt(SpatialKind::DolbyAtmosHeadphones, "atmos"),
        ],
        current: Some(1),
    }
}

/// Mock mixer rows.
fn mock_sessions() -> Vec<crate::audio::AppSession> {
    let row = |pid, system, name: &str, level, muted| crate::audio::AppSession {
        pid,
        system,
        name: name.to_string(),
        level,
        muted,
    };
    vec![
        row(10, false, "Google Chrome", 80, false),
        row(20, false, "Spotify", 45, false),
        row(30, false, "Discord", 100, true),
        row(0, true, "System sounds", 60, false),
    ]
}

/// Mock network: Wi-Fi with a good signal and internet.
fn mock_net() -> NetInfo {
    NetInfo {
        kind: NetKind::Wifi,
        name: "Casa-5G".to_string(),
        signal: 72,
        ipv4: "192.168.1.42".to_string(),
        internet: true,
    }
}

/// Mock battery: on battery, 64 %, 3 h 12 min left.
fn mock_battery() -> BatteryStatus {
    BatteryStatus::from_raw(0, 1, 64, 11520)
}

// ------------------------------------------------------------------ bar

/// Moves the app items of `layout` as in the middle of a drag: Steam (app 1) is lifted and hovers
/// over the gap that opened between Firefox and VS Code, Firefox already slid into Steam's old place.
fn mock_drag(layout: &mut render::Layout) {
    // The Start button, when on, comes first: the apps begin at the first App item.
    let b = layout.items.iter().position(|i| matches!(i.id, ItemId::App(_))).unwrap_or(0);
    let order = [0usize, 2, 1, 3]; // base indices in their new visual order (slot 2 = the gap)
    let w: Vec<i32> = (0..4).map(|k| layout.items[b + k].rect.right - layout.items[b + k].rect.left).collect();
    let x0 = layout.items[b].rect.left;
    let mut x = x0;
    let mut lefts = [0i32; 4];
    for k in order {
        lefts[k] = x;
        x += w[k];
    }
    // The dragged item floats a little to the right of the open gap, following the cursor.
    lefts[1] += w[1] / 10;
    for k in 0..4 {
        layout.items[b + k].rect.left = lefts[k];
        layout.items[b + k].rect.right = lefts[k] + w[k];
    }
}

/// Renders the bar with the hover plate on `hover` (if any) in the given display mode.
/// `attention` = index of the app whose indicator is the orange "needs attention" bar.
/// `drag` = mid-drag frame (app 1 lifted over an open gap). `top` = bar at the top of the screen.
/// Returns the pixels and the rectangle of `hover` in the bar.
fn render_bar(
    m: Metrics,
    hover: Option<ItemId>,
    mode: DisplayMode,
    attention: Option<usize>,
    drag: bool,
    net: NetStatus,
    top: bool,
) -> Option<(i32, i32, Vec<u32>, Option<RECT>)> {
    // The renderer reads the display mode from the global config snapshot (in memory only, never saved).
    // The metrics module (off by default) is switched on so the preview shows every module.
    let mut cfg = Config { display_mode: mode, show_metrics: true, ..plan().base_config() };
    STYLE.with(|s| s.get())(&mut cfg);
    let sizes = BarSizes::from_config(&cfg);
    let battery = BATTERY.with(|b| b.get());
    let modules = render::visible_modules(&cfg, battery.present);
    let battery_view =
        render::BatteryView { status: battery, percent: cfg.battery_percent, inside: cfg.battery_percent_inside };
    let cfg_start = cfg.show_start_button;
    crate::config::set(cfg);
    if let Err(e) = render::init(m, sizes) {
        eprintln!("preview: render::init failed: {e}");
        return None;
    }
    let ic = mock_icons(m, sizes);
    let views: Vec<AppView<'_>> = APPS
        .iter()
        .zip(&ic.apps)
        .enumerate()
        .map(|(i, (a, bmp))| AppView {
            name: a.0,
            icon: Some(bmp),
            indicator: if attention == Some(i) { Indicator::Attention } else { a.3 },
            dimmed: a.4,
            active_t: if a.3 == Indicator::Active { 1.0 } else { 0.0 },
        })
        .collect();
    let tray: Vec<TrayIcon<'_>> =
        ic.tray.iter().enumerate().take(TRAY_BAR).map(|(i, bmp)| TrayIcon { id: i as u64 + 1, icon: bmp }).collect();
    let mut scene = Scene {
        metrics: m,
        sizes,
        apps: &views,
        tray: &tray,
        overflow_enabled: true,
        force_chevron: true,
        bar_top: top,
        system: SystemView {
            volume: VolumeState { level: 60, muted: false, available: true },
            show_volume_percent: true,
            time: "14:32",
            date: Some("Fri 23 Oct"),
            bell_badge: true,
            bell_dnd: false,
            net,
            usage: Usage { cpu: 12, ram: 48 },
            battery: battery_view,
            kbd_label: "EN",
        },
        plate: None,
        modules: &modules,
        start_button: cfg_start,
        lift: None,
        hover,
        max_width: m.px(1920 - 2 * render::EDGE_MARGIN),
        focus: FOCUS.with(|f| f.get()),
        chips: CHIPS.with(|c| c.get()),
    };
    let mut layout = render::layout(&scene);
    let hover_rect = hover.and_then(|id| layout.rect_of(id));
    if drag {
        mock_drag(&mut layout);
        scene.lift = Some(Lift { id: ItemId::App(1), alpha: crate::surface::PRESS_ALPHA as u8 });
        scene.hover = Some(ItemId::App(1));
    } else if let Some(r) = hover.and_then(|id| layout.rect_of(id)) {
        scene.plate = Some(Plate { rect: render::plate_rect(r, m), alpha: crate::surface::HOVER_ALPHA as u8 });
    }
    let out = match render::resize(layout.width, layout.height) {
        Ok(()) => {
            render::paint(&scene, &layout);
            render::snapshot_pixels().map(|(w, h, px)| (w, h, px, hover_rect))
        }
        Err(e) => {
            eprintln!("preview: render::resize failed: {e}");
            None
        }
    };
    render::destroy();
    out
}

/// Bar on a wallpaper, written to `file`.
#[allow(clippy::too_many_arguments)] // preview helper: one flag per variant
fn bar_png(
    dir: &Path,
    file: &str,
    m: Metrics,
    hover: Option<ItemId>,
    mode: DisplayMode,
    attention: Option<usize>,
    drag: bool,
    net: NetStatus,
) -> bool {
    let Some((bw, bh, px, _)) = render_bar(m, hover, mode, attention, drag, net, true) else { return false };
    let pad = m.px(48);
    let (cw, ch) = (bw + 2 * pad, bh + m.px(150));
    let by = m.px(render::EDGE_MARGIN);
    let mut bg = wallpaper(cw, ch, by + bh / 2);
    composite(&mut bg, cw, ch, &px, bw, bh, pad, by);
    write_png(dir, file, cw, ch, bg)
}

/// Bar at the bottom with Firefox hovered and the window picker open above it: three cards with
/// placeholder boxes where the DWM would compose the live thumbnails.
fn picker_png(dir: &Path, file: &str, m: Metrics, kb: Option<usize>) -> bool {
    let firefox = ItemId::App(2);
    let Some((bw, bh, px, Some(item))) =
        render_bar(m, Some(firefox), DisplayMode::IconText, None, false, mock_net().status(), false)
    else {
        return false;
    };
    let titles = [
        "The Rust Programming Language - Mozilla Firefox",
        "Pull requests - GitHub - Mozilla Firefox",
        "Weather forecast for the week ahead in Turin, Italy - Mozilla Firefox",
    ];
    let sources = [Some((1920, 1080)), Some((1280, 1024)), Some((2560, 1080))];
    let Some((pw, ph, pp)) = crate::picker::preview_pixels(m, &titles, &sources, bw, kb.is_none().then_some(1), kb)
    else {
        eprintln!("preview: picker surface failed");
        return false;
    };
    let pad = m.px(48);
    let gap = m.px(crate::popup::POPUP_GAP);
    let margin = m.px(render::EDGE_MARGIN);
    let (cw, ch) = (bw + 2 * pad, ph + gap + bh + margin + m.px(40));
    let by = ch - margin - bh;
    let cx = pad + (item.left + item.right) / 2;
    let px_ = (cx - pw / 2).clamp(m.px(8), (cw - m.px(8) - pw).max(m.px(8)));
    let mut bg = wallpaper(cw, ch, m.px(20));
    composite(&mut bg, cw, ch, &px, bw, bh, pad, by);
    composite(&mut bg, cw, ch, &pp, pw, ph, px_, by - gap - ph);
    write_png(dir, file, cw, ch, bg)
}

// ------------------------------------------------------------------ popup

/// Id of the `nth` control (in scan order from the top left) of the content.
fn pick_hot(c: &dyn Content, w: i32, h: i32, step: i32, nth: usize) -> Option<u32> {
    let mut seen: Vec<u32> = Vec::new();
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            if let Some(id) = c.hit(x, y) {
                if !seen.contains(&id) {
                    seen.push(id);
                }
            }
            x += step;
        }
        y += step;
    }
    seen.get(nth).copied().or_else(|| seen.last().copied())
}

/// Rendered DPIs of the Settings window pages (the spec asks for 96 and 144; `DPIS` stays as it is).
const SETTINGS_DPIS: [(u32, &str); 2] = [(144, ""), (96, "_96")];

/// Mock live state of the Settings window: two displays, three tray apps, an update known.
struct SettingsMock {
    screens: Vec<Screen>,
    tray: Vec<crate::popup_tray::TrayRow>,
    update: crate::update::UpdateStatus,
}

fn settings_mock(m: Metrics) -> SettingsMock {
    use crate::update::{Available, Outcome, Phase, UpdateStatus};
    use crate::update_release::Version;
    let d = |device: &str, label, primary| Screen { device: device.into(), label, primary };
    let px = m.px(16);
    let tray = TRAY_NAMES
        .iter()
        .zip(TRAY)
        .take(3)
        .enumerate()
        .map(|(i, (name, (letter, rgb)))| crate::popup_tray::TrayRow {
            key: format!("mock-{i}"),
            name: name.to_string(),
            bitmap: Some(Arc::new(mock_icon(letter, rgb, px))),
            visible: i != 1,
            in_bar: i == 0,
        })
        .collect();
    let next = Version { major: 1, minor: 4, patch: 1 };
    SettingsMock {
        screens: vec![d("\\\\.\\DISPLAY1", "1", true), d("\\\\.\\DISPLAY2", "2", false)],
        tray,
        update: UpdateStatus {
            installed: installed_version(),
            phase: Phase::Idle,
            available: Some(Available {
                tag: "v1.4.1".into(),
                version: next,
                date: "2026-11-20".into(),
                notes: String::new(),
            }),
            last_check: "2026-11-21T09:12:00Z".into(),
            outcome: Outcome::Available,
            staged: false,
        },
    }
}

/// Settings page `page` in a window of `size` logical px over the wallpaper (40 px margin).
#[allow(clippy::too_many_arguments)] // preview helper: one flag per variant
fn settings_png_with(
    dir: &Path,
    file: &str,
    m: Metrics,
    page: crate::settings_pages::Page,
    c: &Config,
    open: (bool, bool),
    hot: Option<crate::settings_view::Hit>,
    size: (i32, i32),
) -> bool {
    settings_png_view(dir, file, m, page, c, open, hot, size, &crate::settings_pages::safety::preview_view())
}

/// `settings_png_with` over a given Safety view (the Suite page always shows its preview view).
#[allow(clippy::too_many_arguments)] // preview helper: one flag per variant
fn settings_png_view(
    dir: &Path,
    file: &str,
    m: Metrics,
    page: crate::settings_pages::Page,
    c: &Config,
    open: (bool, bool),
    hot: Option<crate::settings_view::Hit>,
    size: (i32, i32),
    safety: &crate::settings_pages::safety::SafetyView,
) -> bool {
    settings_png_accent(dir, file, m, page, c, open, hot, size, safety, Default::default())
}

/// `settings_png_view` with the accent row's state (picker, refusal, high contrast).
#[allow(clippy::too_many_arguments)] // preview helper: one flag per variant
fn settings_png_accent(
    dir: &Path,
    file: &str,
    m: Metrics,
    page: crate::settings_pages::Page,
    c: &Config,
    open: (bool, bool),
    hot: Option<crate::settings_view::Hit>,
    size: (i32, i32),
    safety: &crate::settings_pages::safety::SafetyView,
    accent: crate::settings_pages::AccentView,
) -> bool {
    use crate::settings_pages::{Ctx, Memory};
    let suite = crate::settings_pages::suite::preview_view();
    use crate::settings_view::{hit_id, window_pixels, Focus};
    let mock = settings_mock(m);
    let ctx = Ctx {
        screens: &mock.screens,
        picker_open: open.0,
        accent,
        chooser_open: open.1,
        tray: &mock.tray,
        import: crate::start_import::Status::Idle,
        update: &mock.update,
        memory: Memory { now: Some(10_276_044), trimmed: Some(6_396_314) },
        data_dir: Some("C:\\ProgramData\\mini-oled-dock"),
        log_path: Some("C:\\ProgramData\\mini-oled-dock\\dock.log"),
        trust_elevated: false,
        powertoys: false,
        chord_held: None,
        battery_note: false,
        keys_note: false,
        suite: &suite,
        safety,
    };
    // The mini bar is drawn by the bar renderer, which reads the global config.
    crate::config::set(c.clone());
    let focus = if hot.is_some() { Focus::Page } else { Focus::Nav };
    let Some((w, h, px)) = window_pixels(m, page, c, &ctx, hot.map(hit_id), focus, RING.with(|r| r.get()), size) else {
        eprintln!("preview: settings {file} not rendered");
        return false;
    };
    let pad = m.px(40);
    let (cw, ch) = (w + 2 * pad, h + 2 * pad);
    let mut bg = wallpaper(cw, ch, ch);
    composite(&mut bg, cw, ch, &px, w, h, pad, pad);
    write_png(dir, file, cw, ch, bg)
}

/// Settings page `page` as the README shows it: default config, nothing open, nothing hovered.
fn settings_png(dir: &Path, file: &str, m: Metrics, page: crate::settings_pages::Page) -> bool {
    settings_png_with(dir, file, m, page, &plan().base_config(), (false, false), None, (860, 600))
}

/// Popup on a background, written to `file`. `nth` = hovered control (scan index).
fn popup_png(dir: &Path, file: &str, m: Metrics, mut content: Box<dyn Content>, nth: usize) -> bool {
    let mut surf = match Surface::new(m) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("preview: Surface::new failed: {e}");
            return false;
        }
    };
    let (w, h) = content.size(&surf);
    if let Err(e) = surf.resize(w.max(1), h.max(1)) {
        eprintln!("preview: Surface::resize failed: {e}");
        return false;
    }
    let hot = pick_hot(content.as_ref(), w, h, m.px(4).max(2), nth);
    content.paint(&mut surf, hot, None);
    snapshot_png(dir, file, m, &surf)
}

/// `popup_png` with the keyboard ring on the `k`-th keyboard target of the content (`Content::focus_targets`) and that
/// control as the hot one. A content without that target is drawn exactly as `popup_png` draws it with `nth = k`.
fn popup_png_keys(dir: &Path, file: &str, m: Metrics, mut content: Box<dyn Content>, k: usize) -> bool {
    let mut surf = match Surface::new(m) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("preview: Surface::new failed: {e}");
            return false;
        }
    };
    let (w, h) = content.size(&surf);
    let Some(&(id, rc)) = content.focus_targets().get(k) else {
        return popup_png(dir, file, m, content, k);
    };
    if let Err(e) = surf.resize(w.max(1), h.max(1)) {
        eprintln!("preview: Surface::resize failed: {e}");
        return false;
    }
    content.paint(&mut surf, Some(id), None);
    crate::popup::paint_focus_ring(&mut surf, rc, m.px(crate::surface::ROW_RADIUS));
    snapshot_png(dir, file, m, &surf)
}

/// Writes the popup `surf` (already painted) over the preview wallpaper.
fn snapshot_png(dir: &Path, file: &str, m: Metrics, surf: &Surface) -> bool {
    let Some((sw, sh, px)) = surf.snapshot_pixels() else {
        eprintln!("preview: no pixels from the popup surface");
        return false;
    };
    let pad = m.px(40);
    let (cw, ch) = (sw + 2 * pad, sh + 2 * pad);
    let mut bg = wallpaper(cw, ch, ch * 40 / 100);
    composite(&mut bg, cw, ch, &px, sw, sh, pad, pad);
    write_png(dir, file, cw, ch, bg)
}

/// Mock mixer with every row the popup can show.
fn mock_sessions_many(n: usize) -> Vec<crate::audio::AppSession> {
    (0..n)
        .map(|i| crate::audio::AppSession {
            pid: 10 + i as u32,
            system: false,
            name: format!("Player {}", i + 1),
            level: (20 + 10 * i as u8).min(100),
            muted: i % 4 == 3,
        })
        .collect()
}

/// Screens of the short-screen popups: width, height, DPI.
const SHORT_SCREENS: [(i32, i32, u32); 3] = [(1280, 720, 96), (1366, 768, 144), (1366, 768, 192)];

/// The audio popup with every section open and 8 mixer rows, on a short screen (wsD D8): sized the way
/// `popup::render` sizes it (`limit_for` under a top bar), at the top and, with `end`, scrolled to the end.
fn short_png(dir: &Path, file: &str, (sw, sh, dpi): (i32, i32, u32), end: bool) -> bool {
    use crate::popup::limit_for;
    let m = Metrics { dpi };
    let mut surf = match Surface::new(m) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("preview: Surface::new failed: {e}");
            return false;
        }
    };
    let Some(mut c) = make_popup("popup_audio", m) else { return false };
    c.data(&DataEvent::AudioSessions(mock_sessions_many(crate::audio::MAX_SESSIONS)));
    let work = RECT { left: 0, top: 0, right: sw, bottom: sh };
    let bar = RECT { left: 0, top: 0, right: sw, bottom: m.px(48) };
    c.limit(limit_for(c.scroll_cap(), &work, &bar, true, dpi));
    let mut size = c.size(&surf);
    if end {
        // A point in the left margin: not over a slider, so the wheel scrolls.
        c.wheel(-1000, 1, size.1 / 2);
        size = c.size(&surf);
    }
    if let Err(e) = surf.resize(size.0.max(1), size.1.max(1)) {
        eprintln!("preview: Surface::resize failed: {e}");
        return false;
    }
    c.paint(&mut surf, None, None);
    snapshot_png(dir, file, m, &surf)
}

/// Builds the content of popup `name` (mock data).
fn make_popup(name: &str, m: Metrics) -> Option<Box<dyn Content>> {
    Some(match name {
        "popup_notif" => {
            let icons = [("Discord", 'D', 0x5865F2), ("Mail", 'M', 0x0F6CBD), ("Windows Update", 'W', 0x2E8B57)]
                .into_iter()
                .map(|(n, l, c)| (format!("name:{n}"), Arc::new(mock_icon(l, c, m.px(32)))))
                .collect();
            notif::preview_set_state(mock_notifications(), icons);
            crate::popup_notif::new()
        }
        "popup_audio" | "popup_audio_customize" => {
            let mut c = crate::popup_audio::new(VolumeState { level: 60, muted: false, available: true });
            c.data(&DataEvent::AudioOutputs(mock_outputs()));
            c.data(&DataEvent::Spatial(Some(mock_spatial())));
            c.data(&DataEvent::AudioSessions(mock_sessions()));
            if name == "popup_audio_customize" {
                // The pencil only flips the Customize mode: nothing is saved.
                c.click(crate::popup_audio::ID_EDIT);
            }
            c
        }
        "popup_dock_menu" => crate::popup::popup_dock::preview_new(true),
        "popup_dock_menu_suite" => crate::popup::popup_dock::preview_suite(true, true),
        "popup_start_suite" => crate::popup::popup_start::preview_suite(true, true),
        "popup_app_tasks" => crate::popup::popup_app::new(crate::popup::AppMenuInfo {
            key: "discord".to_string(),
            name: "Discord".to_string(),
            pinned: false,
            windows: 2,
            can_launch: true,
            jump: Vec::new(),
            show_in_tasks: true,
        }),
        "popup_metrics_menu" => crate::popup::popup_metrics::preview_new(true),
        "popup_calendar" => crate::popup_calendar::new(),
        "popup_network" => crate::popup_network::new(mock_net()),
        "popup_battery" => crate::popup_battery::new(mock_battery(), Some(PowerMode::Balanced)),
        "popup_network_offline" => crate::popup_network::new(NetInfo {
            kind: NetKind::Ethernet,
            name: "Ethernet".to_string(),
            ipv4: "10.0.0.7".to_string(),
            internet: false,
            ..Default::default()
        }),
        "popup_power" => crate::popup_power::new(),
        "popup_power_update" => crate::popup_power::preview_with_badge(1),
        "popup_app" => crate::popup::popup_app::new(crate::popup::AppMenuInfo {
            key: "discord".to_string(),
            name: "Discord".to_string(),
            pinned: false,
            windows: 2,
            can_launch: true,
            jump: Vec::new(),
            show_in_tasks: false,
        }),
        "popup_app_jump" => {
            use crate::jumplist::{Entry, Group};
            let link = |t: &str| Entry::Link { title: t.to_string(), target: String::new(), args: String::new() };
            crate::popup::popup_app::new(crate::popup::AppMenuInfo {
                key: "steam".to_string(),
                name: "Steam".to_string(),
                pinned: true,
                windows: 1,
                can_launch: true,
                show_in_tasks: false,
                jump: vec![
                    Group { name: "Recent".to_string(), entries: vec![link("Deadlock"), link("The Witcher 3: Wild Hunt")] },
                    Group {
                        name: String::new(),
                        entries: vec![link("Store"), link("Library"), link("Friends"), Entry::Separator, link("Exit Steam")],
                    },
                ],
            })
        }
        "popup_start" => crate::popup::popup_start::preview_suite(false, false),
        "popup_startmenu"
        | "popup_startmenu_search"
        | "popup_startmenu_offer"
        | "popup_startmenu_win11"
        | "popup_startmenu_win11_grid"
        | "popup_startmenu_menu"
        | "popup_startmenu_letters"
        | "popup_startmenu_win11_folder" => {
            const APPS: [(&str, char, u32); 20] = [
                ("Adobe Acrobat", 'A', 0xB30B00),
                ("Calculator", 'C', 0x3A3A3C),
                ("Camera", 'C', 0x2B5797),
                ("Discord", 'D', 0x5865F2),
                ("File Explorer", 'E', 0xE8A317),
                ("Firefox", 'F', 0xE66000),
                ("GIMP", 'G', 0x5C5543),
                ("Mail", 'M', 0x0F6CBD),
                ("Microsoft Edge", 'E', 0x0C7CD5),
                ("Notepad", 'N', 0x2D7D9A),
                ("Paint", 'P', 0xC239B3),
                ("Photos", 'P', 0x0063B1),
                ("Settings", 'S', 0x4C4A48),
                ("Spotify", 'S', 0x1DB954),
                ("Steam", 'S', 0x1B2838),
                ("Terminal", 'T', 0x2F2F2F),
                ("Visual Studio Code", 'V', 0x007ACC),
                ("VLC media player", 'V', 0xFF8800),
                ("Windows Security", 'W', 0x107C10),
                ("Xbox", 'X', 0x107C10),
            ];
            let pins = [
                "firefox",
                "visual studio code",
                "terminal",
                "spotify",
                "steam",
                "discord",
                "file explorer",
                "settings",
            ];
            use crate::popup::popup_startmenu::PreviewOver;
            let (over, folders) = match name {
                "popup_startmenu_menu" => (Some(PreviewOver::Menu), Vec::new()),
                "popup_startmenu_letters" => (Some(PreviewOver::Letters), Vec::new()),
                "popup_startmenu_offer" => (Some(PreviewOver::Offer), Vec::new()),
                "popup_startmenu_win11_folder" => {
                    let apps = ["spotify", "steam", "discord"].map(str::to_string).to_vec();
                    (Some(PreviewOver::Folder), vec![crate::config::StartFolder { name: "Games".to_string(), apps }])
                }
                _ => (None, Vec::new()),
            };
            crate::config::set(Config {
                start_pins: pins.iter().map(|p| p.to_string()).collect(),
                start_folders: folders,
                start_grid: name == "popup_startmenu_win11_grid",
                ..plan().base_config()
            });
            let apps =
                APPS.iter().map(|&(n, l, c)| (n.to_lowercase(), n.to_string(), mock_icon(l, c, m.px(32)))).collect();
            let query = if matches!(name, "popup_startmenu_search" | "popup_startmenu_offer") { "te" } else { "" };
            let style = if name.starts_with("popup_startmenu_win11") {
                crate::config::StartStyle::Windows11
            } else {
                crate::config::StartStyle::Compact
            };
            crate::popup::popup_startmenu::preview_new(apps, query, style, over)
        }
        n if crate::popup::popup_launcher::PreviewScene::from_name(n).is_some() => {
            let scene = crate::popup::popup_launcher::PreviewScene::from_name(n)?;
            crate::popup::popup_launcher::preview_new(scene)
        }
        "popup_tray" | "popup_tray_customize" => {
            let ic = mock_icons(m, BarSizes::default());
            let bmps: Vec<Arc<IconBitmap>> = ic.tray.into_iter().map(Arc::new).collect();
            let cells = bmps.iter().enumerate().skip(TRAY_BAR).map(|(i, b)| (i as u64 + 1, Some(b.clone()))).collect();
            // Chooser list: all apps sorted by name; the last 3 are hidden from the bar.
            let mut rows: Vec<(String, String, Option<Arc<IconBitmap>>, bool)> = TRAY_NAMES
                .iter()
                .zip(&bmps)
                .enumerate()
                .map(|(i, (n, b))| (n.to_lowercase(), n.to_string(), Some(b.clone()), i < TRAY_BAR))
                .collect();
            crate::tinysort::sort_by_key(&mut rows, |r| r.1.to_lowercase());
            crate::popup_tray::preview_new(cells, rows, name == "popup_tray_customize")
        }
        _ => return None,
    })
}

// ------------------------------------------------------------------ entry point

/// Entry point of `--preview <dir>`. Returns the exit code (0 = everything written).
pub fn run(dir: &str) -> i32 {
    let dir = Path::new(dir);
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("preview: cannot create {}: {e}", dir.display());
        return 1;
    }
    // SAFETY: initializes COM (STA) on the current thread for WIC; no preconditions.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() {
        eprintln!("preview: CoInitializeEx failed: {hr:?}");
        return 1;
    }
    crate::calendar::set_preview(true);
    if let Err(e) = plan_result() {
        eprintln!("preview: {e}");
        return 2;
    }
    MATRIX.store(plan().matrix, std::sync::atomic::Ordering::Relaxed);
    if plan().italian {
        crate::i18n::set_preview(false);
    }
    if plan().no_text {
        crate::surface::NO_TEXT.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let wifi = mock_net().status();
    let mut failures = 0;
    for (dpi, suffix) in plan().dpis() {
        let m = Metrics { dpi };
        // Entry App(1) = "Steam"; tray icon no. 2 (id 2) for the tray hover.
        for (name, mode) in [
            ("bar_top_icon_text", DisplayMode::IconText),
            ("bar_top_icon", DisplayMode::Icon),
            ("bar_top_text", DisplayMode::Text),
        ] {
            failures += i32::from(!bar_png(
                dir,
                &format!("{name}{suffix}.png"),
                m,
                Some(ItemId::App(1)),
                mode,
                None,
                false,
                wifi,
            ));
        }
        // Firefox (app 2) asks for attention: orange blinking bar (visible phase).
        failures += i32::from(!bar_png(
            dir,
            &format!("bar_attention{suffix}.png"),
            m,
            None,
            DisplayMode::IconText,
            Some(2),
            false,
            wifi,
        ));
        // Mid-drag frame: Steam lifted over the gap that opened between Firefox and VS Code.
        failures += i32::from(!bar_png(
            dir,
            &format!("bar_drag{suffix}.png"),
            m,
            None,
            DisplayMode::IconText,
            None,
            true,
            wifi,
        ));
        // Network variants: ethernet without internet (hovered), offline Wi-Fi, weak Wi-Fi.
        for (name, net, hover) in [
            ("bar_net_ethernet", NetStatus { kind: NetKind::Ethernet, bars: 0, internet: false }, Some(ItemId::Network)),
            ("bar_net_offline", NetStatus::default(), None),
            ("bar_net_weak", NetStatus { kind: NetKind::Wifi, bars: 1, internet: true }, None),
        ] {
            failures += i32::from(!bar_png(
                dir,
                &format!("{name}{suffix}.png"),
                m,
                hover,
                DisplayMode::Icon,
                None,
                false,
                net,
            ));
        }
        // Battery variants: on battery with the percentage beside, charging with it inside.
        let styles: [(&str, BatteryStatus, Style); 2] = [
            ("bar_battery", mock_battery(), no_style),
            ("bar_battery_inside", BatteryStatus::from_raw(1, 9, 100, u32::MAX), |c| {
                c.battery_percent_inside = true
            }),
        ];
        for (name, status, style) in styles {
            BATTERY.with(|b| b.set(status));
            STYLE.with(|s| s.set(style));
            failures += i32::from(!bar_png(
                dir,
                &format!("{name}{suffix}.png"),
                m,
                None,
                DisplayMode::IconText,
                None,
                false,
                wifi,
            ));
            BATTERY.with(|b| b.set(BatteryStatus::NONE));
            STYLE.with(|s| s.set(no_style));
        }
        // Style variants: transparent background, coloured background, independent sizes.
        let styles: [(&str, Style); 5] = [
            ("bar_opacity_0", |c| c.bar_opacity = 0),
            ("bar_colour", |c| {
                c.background = Background(0x261630);
                c.bar_opacity = 90;
            }),
            ("bar_big_icons", |c| {
                c.app_icon_size = 28;
                c.app_text_size = 11;
            }),
            ("bar_big_modules", |c| {
                c.module_size = 150;
                c.tray_icon_size = 22;
            }),
            ("bar_sizes_small", |c| {
                c.app_icon_size = 14;
                c.app_text_size = 10;
                c.tray_icon_size = 12;
                c.module_size = 75;
            }),
        ];
        for (name, style) in styles {
            STYLE.with(|s| s.set(style));
            failures += i32::from(!bar_png(
                dir,
                &format!("{name}{suffix}.png"),
                m,
                None,
                DisplayMode::IconText,
                None,
                false,
                wifi,
            ));
            STYLE.with(|s| s.set(no_style));
        }
        failures += i32::from(!bar_png(
            dir,
            &format!("bar_hover_tray{suffix}.png"),
            m,
            Some(ItemId::Tray(2)),
            DisplayMode::IconText,
            None,
            false,
            wifi,
        ));
        // Keyboard layer: the ring on the third app, and Peek's digit chips.
        for (name, ring, chips) in [("bar_focus", Some(ItemId::App(2)), false), ("bar_peek", None, true)] {
            FOCUS.with(|f| f.set(ring));
            CHIPS.with(|c| c.set(chips));
            failures += i32::from(!bar_png(
                dir,
                &format!("{name}{suffix}.png"),
                m,
                None,
                DisplayMode::IconText,
                None,
                false,
                wifi,
            ));
            FOCUS.with(|f| f.set(None));
            CHIPS.with(|c| c.set(false));
        }
        crate::config::set(plan().base_config());
        failures += i32::from(!picker_png(dir, &format!("popup_windows{suffix}.png"), m, None));
        // The keyboard selection on card 0, nothing hovered.
        failures += i32::from(!picker_png(dir, &format!("picker_keys{suffix}.png"), m, Some(0)));
        // (name, index of the hovered control)
        for (name, nth) in [
            ("popup_notif", 1),
            ("popup_audio", 3),
            ("popup_audio_customize", 2),
            ("popup_calendar", 8),
            ("popup_network", 0),
            ("popup_network_offline", 9),
            ("popup_battery", 0),
            ("popup_power", 4),
            ("popup_power_update", 4),
            ("popup_app", 1),
            ("popup_app_jump", 2),
            ("popup_start", 4),
            ("popup_dock_menu", 1),
            ("popup_dock_menu_suite", 0),
            ("popup_start_suite", 12),
            ("popup_app_tasks", 1),
            ("popup_metrics_menu", 0),
            ("popup_startmenu", 12),
            ("popup_startmenu_search", 1),
            ("popup_startmenu_offer", 1),
            ("popup_startmenu_win11", 5),
            ("popup_startmenu_win11_grid", 6),
            // Overlays open: control 0 is the backdrop, then their rows / cells.
            ("popup_startmenu_menu", 2),
            ("popup_startmenu_letters", 3),
            ("popup_startmenu_win11_folder", 1),
            ("popup_tray", 1),
            ("popup_tray_customize", 2),
            // Start's search control, the launcher's and the larger candidate, for the owner's Q7 choice.
            ("launcher_empty", 0),
            ("launcher_inactive", 0),
            ("launcher_apps", 0),
            ("launcher_running", 0),
            ("launcher_calc", 0),
            ("launcher_time", 0),
            ("launcher_units", 0),
            ("launcher_run", 0),
            ("launcher_run_review", 0),
            ("launcher_windows", 0),
            ("launcher_notice", 0),
            ("launcher_error", 0),
            ("launcher_field_pair", 0),
            ("launcher_actions", 0),
            ("launcher_notice_actions", 0),
            ("launcher_notice_took_over", 0),
            ("launcher_alias", 0),
            ("launcher_alias_prompt", 0),
            ("launcher_files", 0),
            ("launcher_files_busy", 0),
            ("launcher_files_mode", 0),
            ("launcher_search_off", 0),
        ] {
            // Popups read the background tone from the config: every one starts from the defaults.
            crate::config::set(plan().base_config());
            let italian = name.ends_with("_it");
            if italian {
                crate::i18n::set_preview(false);
            }
            let ok = match make_popup(name, m) {
                Some(c) => popup_png(dir, &format!("{name}{suffix}.png"), m, c, nth),
                None => false,
            };
            if italian {
                crate::i18n::set_preview(english_preview(plan()));
            }
            failures += i32::from(!ok);
        }
        // The keyboard ring on target k of a popup (the popups' own targets arrive with DK-POP: until then the
        // scene is its plain twin).
        for (name, content, k) in [("popup_app_keys", "popup_app", 0), ("popup_audio_keys", "popup_audio", 2)] {
            crate::config::set(plan().base_config());
            let ok = match make_popup(content, m) {
                Some(c) => popup_png_keys(dir, &format!("{name}{suffix}.png"), m, c, k),
                None => false,
            };
            failures += i32::from(!ok);
        }
    }
    // The short-screen audio popups (wsD D8): every screen in the legacy run, in a matrix cell the screens of
    // its DPI.
    crate::config::set(plan().base_config());
    for screen in SHORT_SCREENS.into_iter().filter(|s| !plan().matrix || s.2 == plan().dpi) {
        for end in [false, true] {
            let file = format!(
                "popup_audio_short_{}x{}_{}{}.png",
                screen.0,
                screen.1,
                screen.2,
                if end { "_end" } else { "" }
            );
            failures += i32::from(!short_png(dir, &file, screen, end));
        }
    }
    // Settings window pages, then the same pages in Italian at 144 DPI.
    for (dpi, suffix) in plan().settings_dpis() {
        for page in crate::settings_pages::Page::ALL {
            let file = format!("settings_{}{suffix}.png", page.slug());
            failures += i32::from(!settings_png(dir, &file, Metrics { dpi }, page));
        }
        // The accent row: a preset chosen, a custom pick refused with the picker open, a saved accent the background
        // made unreadable, and Windows high contrast.
        {
            use crate::settings_pages::{AccentView, Page};
            use oled_ui::theme::AccentRefusal;
            let (m, safety) = (Metrics { dpi }, crate::settings_pages::safety::preview_view());
            let base = plan().base_config();
            let ice = Config { accent: crate::config::Accent(0x6CB6FF), ..base.clone() };
            let faded = Config {
                accent: crate::config::Accent(0xB5E35B),
                background: crate::config::Background(0xC0C0C0),
                ..base.clone()
            };
            let cases = [
                ("settings_accent_preset", &ice, (false, false), AccentView::default(), (860, 600)),
                (
                    "settings_accent_refused",
                    &ice,
                    (false, false),
                    AccentView {
                        picker_open: true,
                        refusal: Some(AccentRefusal::TooDark),
                        pick: Some(crate::config::Accent(0x2A4FB0)),
                        ..AccentView::default()
                    },
                    (860, 900),
                ),
                ("settings_accent_unreadable", &faded, (false, false), AccentView::default(), (860, 600)),
                (
                    "settings_accent_high_contrast",
                    &ice,
                    (false, false),
                    AccentView { high_contrast: true, ..AccentView::default() },
                    (860, 600),
                ),
            ];
            for (name, c, open, accent, size) in cases {
                let file = format!("{name}{suffix}.png");
                failures += i32::from(!settings_png_accent(
                    dir,
                    &file,
                    m,
                    Page::Appearance,
                    c,
                    open,
                    None,
                    size,
                    &safety,
                    accent,
                ));
            }
        }
        // Safety with two config problems (the banner).
        let file = format!("settings_safety_problems{suffix}.png");
        let (m, page) = (Metrics { dpi }, crate::settings_pages::Page::Safety);
        let (c, problems) = (plan().base_config(), crate::settings_pages::safety::preview_problems());
        failures += i32::from(!settings_png_view(dir, &file, m, page, &c, (false, false), None, (860, 900), &problems));
        // The keyboard ring on the focused nav row (painted by DK-SET; until then the plain twin).
        RING.with(|r| r.set(true));
        let file = format!("settings_bar_keys{suffix}.png");
        failures += i32::from(!settings_png(dir, &file, Metrics { dpi }, crate::settings_pages::Page::Bar));
        RING.with(|r| r.set(false));
        // The tray chooser open, "Show all" off and on (the on page: every switch reads as on and is dimmed).
        for (name, on) in [("settings_tray_chooser", false), ("settings_tray_show_all", true)] {
            let c = Config { tray_show_all: on, ..plan().base_config() };
            let file = format!("{name}{suffix}.png");
            let (m, page) = (Metrics { dpi }, crate::settings_pages::Page::Modules);
            failures += i32::from(!settings_png_with(dir, &file, m, page, &c, (false, true), None, (860, 900)));
        }
    }
    if !plan().matrix {
        // The whole Modules page, down to the Tray section (elevated-apps switch).
        let (m, modules) = (Metrics { dpi: 144 }, crate::settings_pages::Page::Modules);
        let c = Config::default();
        let tall =
            settings_png_with(dir, "settings_modules_tray.png", m, modules, &c, (false, false), None, (860, 900));
        failures += i32::from(!tall);
        // The whole Launcher page, down to the config file row.
        let launcher = crate::settings_pages::Page::Launcher;
        // With the chord set and four invented aliases, one of them a kind the launcher ignores.
        let mut c = c;
        c.launcher.chord = "alt+space".into();
        for (w, t) in
            [("web", "https://example.com/"), ("notes", "app:Contoso.Notes_1234!App"), ("proj", "D:\\Projects")]
        {
            c.launcher.aliases.insert(w.into(), t.into());
        }
        c.launcher.aliases.insert("game".into(), "steam://run/1".into());
        let file = "settings_launcher_full.png";
        failures += i32::from(!settings_png_with(dir, file, m, launcher, &c, (false, false), None, (860, 1860)));
        crate::i18n::set_preview(false);
        for page in crate::settings_pages::Page::ALL {
            let c = Config { language: crate::config::Language::It, ..Config::default() };
            let file = format!("settings_{}_it.png", page.slug());
            let m = Metrics { dpi: 144 };
            failures += i32::from(!settings_png_with(dir, &file, m, page, &c, (false, false), None, (860, 600)));
        }
        crate::i18n::set_preview(true);
    }
    crate::config::set(plan().base_config());
    if failures > 0 {
        eprintln!("preview: {failures} previews not written");
        return 1;
    }
    0
}

/// The i18n preview bit a cell runs with: set (English) unless the cell renders Italian.
fn english_preview(p: &Plan) -> bool {
    !p.italian
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn italian_cell_keeps_italian_after_an_it_popup() {
        let it = Plan::try_from_vars(Some("96"), Some("it"), None).unwrap();
        let en = Plan::try_from_vars(Some("96"), Some("en"), None).unwrap();
        assert!(!english_preview(&it));
        assert!(english_preview(&en));
        assert!(english_preview(&Plan::LEGACY));
    }

    #[test]
    fn plan_defaults_are_the_legacy_run() {
        let p = Plan::try_from_vars(None, None, None).unwrap();
        assert!(!p.matrix);
        assert_eq!(p.dpis(), vec![(120, ""), (96, "_96")]);
        assert_eq!(p.settings_dpis(), vec![(144, ""), (96, "_96")]);
    }

    #[test]
    fn plan_matrix_cell() {
        let p = Plan::try_from_vars(Some("192"), Some("it"), Some("1")).unwrap();
        assert!(p.matrix && p.italian && p.no_text);
        assert_eq!(p.dpis(), vec![(192, "")]);
        assert_eq!(p.settings_dpis(), vec![(192, "")]);
        assert_eq!(p.base_config().language, crate::config::Language::It);
    }

    #[test]
    fn plan_rejects_nonsense() {
        // A typo must not silently produce the legacy run.
        for bad in ["0", "7", "9999", "abc", ""] {
            assert!(Plan::try_from_vars(Some(bad), None, None).is_err());
        }
        assert!(Plan::try_from_vars(Some("96"), Some("fr"), None).is_err());
        assert!(Plan::try_from_vars(Some("96"), None, Some("0")).is_err());
        // LANG or NOTEXT without DPI is an error.
        assert!(Plan::try_from_vars(None, Some("it"), None).is_err());
        assert!(Plan::try_from_vars(None, None, Some("1")).is_err());
    }

    #[test]
    fn battery_mock_shows_the_module_and_the_default_does_not() {
        let cfg = Config::default();
        assert!(!render::visible_modules(&cfg, BatteryStatus::NONE.present).contains(&ItemId::Battery));
        assert!(render::visible_modules(&cfg, mock_battery().present).contains(&ItemId::Battery));
        let b = mock_battery();
        assert_eq!((b.percent, b.ac, b.charging, b.seconds_left), (64, false, false, Some(11520)));
    }
}
