//! Preview scenes of the icons: the art of the known folders, of every file family and of the folders, drive roots and
//! places in the tabs and the sidebar; and Windows' icons of programs, shortcuts and other kinds before and after they
//! arrive, with hidden and cut items at half alpha. Every name and path is made up.

use std::rc::Rc;
use std::sync::Arc;

use oled_trust::frame::files::Location;
use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::{PointL, SizeL};

use super::fixtures::{self, settle, NOW};
use super::{Cells, Scene};
use crate::drives::{DriveInfo, DriveKind};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::knownfolders::{KnownFolders, KnownName};
use crate::listing::{Batch, Gen, RawEntry, WidePath};
use crate::model::IconKey;
use crate::msg::{Fwd, Msg};
use crate::options::FilesOptions;
use crate::sidebar::days_from_civil;
use crate::tab;
use crate::window::{FilesScreen, Shared};

const ART_SIZE: SizeL = SizeL { w: 860, h: 700 };
const WINDOWS_SIZE: SizeL = SizeL { w: 800, h: 500 };

/// The made-up user's profile, which holds the known folders.
const PROFILE: &str = r"C:\Users\made-up";
/// The folder of programs, shortcuts and other kinds.
const TOOLS: &str = r"C:\made-up\tools";

const ATTR_DIR: u32 = 0x10;
const ATTR_ARCHIVE: u32 = 0x20;
const ATTR_HIDDEN: u32 = 0x2;
const DAY: i64 = 864_000_000_000;
const GB: u64 = 1_000_000_000;

/// A listing of (name, attributes, size), dated a day apart before NOW.
fn batch(rows: &[(&str, u32, u64)]) -> Batch {
    let mut b = Batch { gen: Gen(0), names: Vec::new(), entries: Vec::new(), done: true, error: None, elapsed_us: 0 };
    for (i, (name, attrs, size)) in rows.iter().enumerate() {
        let name_off = b.names.len() as u32;
        b.names.extend_from_slice(name.as_bytes());
        let mtime = NOW - (i as i64 + 1) * DAY;
        b.entries.push(RawEntry {
            name_off,
            name_len: name.len() as u16,
            attrs: *attrs,
            reparse_tag: 0,
            size: *size,
            mtime,
            ctime: mtime,
        });
    }
    b
}

/// The six known folders with art inside PROFILE, and the profile itself.
fn known() -> KnownFolders {
    let names = [
        (KnownName::Desktop, "Desktop"),
        (KnownName::Downloads, "Downloads"),
        (KnownName::Documents, "Documents"),
        (KnownName::Pictures, "Pictures"),
        (KnownName::Music, "Music"),
        (KnownName::Videos, "Videos"),
    ];
    let mut list: Vec<(KnownName, WidePath)> =
        names.iter().map(|(n, dir)| (*n, fixtures::wp(&format!(r"{PROFILE}\{dir}")))).collect();
    list.push((KnownName::Profile, fixtures::wp(PROFILE)));
    KnownFolders::new(list, Some(b'C'))
}

/// The profile: the known folders, a plain folder, and one file of every family and a program.
fn profile_rows() -> Batch {
    batch(&[
        ("Desktop", ATTR_DIR, 0),
        ("Documents", ATTR_DIR, 0),
        ("Downloads", ATTR_DIR, 0),
        ("Music", ATTR_DIR, 0),
        ("Pictures", ATTR_DIR, 0),
        ("Videos", ATTR_DIR, 0),
        ("projects", ATTR_DIR, 0),
        ("backup-2026.zip", ATTR_ARCHIVE, 912_000_000),
        ("budget-2026.xlsx", ATTR_ARCHIVE, 86_400),
        ("concert.mp3", ATTR_ARCHIVE, 7_100_000),
        ("contract-draft.docx", ATTR_ARCHIVE, 48_500),
        ("holiday.jpg", ATTR_ARCHIVE, 3_820_000),
        ("invoice-114.pdf", ATTR_ARCHIVE, 2_960_000),
        ("notes.txt", ATTR_ARCHIVE, 2_100),
        ("pitch.pptx", ATTR_ARCHIVE, 8_400_000),
        ("setup-tool-1.4.2.exe", ATTR_ARCHIVE, 74_200_000),
        ("walkthrough.mp4", ATTR_ARCHIVE, 412_000_000),
    ])
}

/// A window of `fakes` at `dir` knowing the made-up known folders, with pins and a recent network place.
fn window(fakes: &Fakes, fmt: Fmt, dir: &str, opts: FilesOptions) -> FilesScreen {
    fakes.options.set(opts);
    let shared = fakes.shared(fmt.lang());
    *shared.fmt.borrow_mut() = Rc::new(fmt);
    *shared.known.borrow_mut() = Rc::new(known());
    crate::drives::scan(&shared);
    plug_usb(&shared);
    shared
        .session
        .borrow_mut()
        .network_recent
        .push((r"\\made-up-server\projects".into(), days_from_civil(2026, 11, 21)));
    let tab = shared.new_tab();
    FilesScreen::new(shared, 1, Location::Fs(fixtures::wp(dir)), None, tab)
}

/// A made-up removable drive E: beside the made-up drives (the first frame's scan replaces the list: the scene puts it
/// back after).
fn plug_usb(shared: &Shared) {
    shared.drives.borrow_mut().set(DriveInfo {
        letter: b'E',
        label: Some("USB".into()),
        kind: DriveKind::Removable,
        free: Some(11 * GB),
        total: Some(32 * GB),
        ready: true,
    });
}

/// The first frame and the listing, then the removable drive again.
fn with_usb(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    plug_usb(&Rc::clone(h.screen().shared()));
    h.send(Box::new(Msg::Fwd(Fwd::Bump)));
    h.render();
}

/// The profile listed, a tab for each kind of place, and pinned folders (a known one and a plain one).
fn art_window(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(PROFILE), profile_rows());
    let pins = [format!(r"{PROFILE}\Downloads"), r"C:\made-up\projects".to_string()];
    let opts = FilesOptions { pins: pins.to_vec(), ..FilesOptions::default() };
    let mut s = window(fakes, fmt, PROFILE, opts);
    for p in &pins {
        s.side.seed_exists(&fixtures::wp(p), true);
    }
    let shared = Rc::clone(s.shared());
    let places = [
        Location::Fs(fixtures::wp(&format!(r"{PROFILE}\Downloads"))),
        Location::Fs(fixtures::wp(r"C:\")),
        Location::Fs(fixtures::wp(r"E:\")),
        Location::Fs(fixtures::wp(r"Z:\")),
        Location::Fs(fixtures::wp(r"\\made-up-server\projects")),
        Location::Home,
    ];
    for at in places {
        s.tabs_mut().open(tab::new_tab(&shared, 1, at), false);
    }
    s
}

/// Programs, shortcuts and other kinds, a hidden file and folder, and a file cut to the clipboard.
fn windows_window(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(
        &fixtures::wp(TOOLS),
        batch(&[
            ("hidden-folder", ATTR_DIR | ATTR_HIDDEN, 0),
            ("app-ready.exe", ATTR_ARCHIVE, 12_400_000),
            ("app-waiting.exe", ATTR_ARCHIVE, 9_800_000),
            ("cursor.cur", ATTR_ARCHIVE, 4_200),
            ("hidden-notes.txt", ATTR_ARCHIVE | ATTR_HIDDEN, 310),
            ("installer.msi", ATTR_ARCHIVE, 31_000_000),
            ("moved-report.pdf", ATTR_ARCHIVE, 3_400_000),
            ("readme", ATTR_ARCHIVE, 900),
            ("shortcut-ready.lnk", ATTR_ARCHIVE, 1_400),
            ("shortcut-waiting.lnk", ATTR_ARCHIVE, 1_400),
            ("site.url", ATTR_ARCHIVE, 120),
        ]),
    );
    // The class icon of .url has arrived; the others have not.
    fakes.icons.set_icon(b"url");
    window(fakes, fmt, TOOLS, FilesOptions { hidden_items: true, ..FilesOptions::default() })
}

/// A made-up Windows icon, `px` square, premultiplied BGRA: a disc of `rgb` with a white square inside, so a row
/// that shows it is told apart from our art at a glance.
fn made_up_icon(px: u16, rgb: (u8, u8, u8)) -> Arc<[u8]> {
    let n = i32::from(px.max(1));
    let mut v = Vec::with_capacity((n * n * 4) as usize);
    let (c, r2) = (n - 1, (n - 1) * (n - 1));
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (2 * x - c, 2 * y - c);
            let inside = dx * dx + dy * dy <= r2;
            let mark = (n / 3..n - n / 3).contains(&x) && (n / 3..n - n / 3).contains(&y);
            let px = match (inside, mark) {
                (true, true) => [255, 255, 255, 255],
                (true, false) => [rgb.2, rgb.1, rgb.0, 255],
                _ => [0, 0, 0, 0],
            };
            v.extend_from_slice(&px);
        }
    }
    v.into()
}

/// The listing, the item icons of app-ready.exe and shortcut-ready.lnk, moved-report.pdf cut, and app-ready.exe
/// selected with the pointer.
fn arrived(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.advance(600);
    fakes.pump(h, 1);
    h.render();
    let s = h.screen_mut();
    let px = u16::try_from(s.art.key().small).unwrap_or(16);
    let table = s.tabs.active_mut().table.model_mut();
    let id = |t: &crate::model::FilesTable, name: &str| t.listing().find(name.as_bytes());
    if let Some(app) = id(table, "app-ready.exe") {
        table.set_icon(IconKey::Item(app), px, made_up_icon(px, (46, 120, 210)));
    }
    if let Some(link) = id(table, "shortcut-ready.lnk") {
        table.set_icon(IconKey::Item(link), px, made_up_icon(px, (214, 140, 40)));
    }
    let cut = id(table, "moved-report.pdf");
    table.set_cut(cut);
    h.render();
    h.click(PointL { x: 420, y: 160 });
    h.render();
}

fn scene(
    name: &'static str,
    size: SizeL,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size, cells, caption: Caption::System, build, script }
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("icons_art", ART_SIZE, Cells::Full12, art_window, with_usb),
        scene("icons_windows", WINDOWS_SIZE, Cells::Four, windows_window, arrived),
    ]
}
