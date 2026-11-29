//! Icons in the window (spec 4.5): every row, tab, sidebar entry and Home item draws an icon from its first frame;
//! folders never ask the shell; known folders are matched by path; shortcuts are asked of the host only from a local
//! folder. Plain tests over the fakes through the kit's Harness: no window, no host, no file system.

use std::rc::Rc;

use files_engine::fakes::{self, Fakes, FT_2026_11_21};
use files_engine::home;
use files_engine::icons::location_art;
use files_engine::knownfolders::{KnownFolders, KnownName};
use files_engine::listing::WidePath;
use files_engine::nav::Page;
use files_engine::preview::{self, Cells};
use files_engine::sidebar;
use files_engine::tab;
use files_engine::window::FilesScreen;
use oled_trust::frame::files::{CallKind, ItemRef, Location, ShellReq};
use oled_ui::art::Art;
use oled_ui::harness::Harness;
use oled_ui::model::{CellOut, ColId, ListModel, TableModel};
use oled_ui::{SizeL, Tokens, UiLang};

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).expect("a made-up path parses")
}

fn day(n: i64) -> i64 {
    FT_2026_11_21 - n * 864_000_000_000
}

/// A window of the fakes at `dir` (its listing queued), with `known`, shown for a second (the host warmed up).
fn window(f: &Fakes, dir: &str, rows: &[(&str, bool, u64, i64)], known: KnownFolders) -> Harness<FilesScreen> {
    f.enumr.queue(&wp(dir), fakes::listing(rows));
    let shared = f.shared(UiLang::EN);
    *shared.known.borrow_mut() = Rc::new(known);
    let t = shared.new_tab();
    let s = FilesScreen::new(shared, 1, Location::Fs(wp(dir)), None, t);
    let mut h = Harness::new(s, SizeL { w: 900, h: 600 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    h.advance(1_000);
    f.pump(&mut h, 1);
    h.render();
    h
}

fn no_known() -> KnownFolders {
    KnownFolders::new(Vec::new(), Some(b'C'))
}

fn icon_reqs(f: &Fakes) -> Vec<Vec<ItemRef>> {
    f.shell
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            ShellReq::Icons { items, .. } => Some(items),
            _ => None,
        })
        .collect()
}

fn art_of(h: &Harness<FilesScreen>, name: &str) -> Option<Art> {
    let m = h.screen().tabs().active().table.model();
    let row = (0..ListModel::len(m)).find(|r| m.label(*r) == name).expect("the row is listed");
    m.art_of(row)
}

/// What every scene and cell must hold: each visible row draws an icon (art or a Windows icon), each tab its art and
/// each sidebar entry art or a glyph. Returns how many of each it checked.
fn scan(h: &Harness<FilesScreen>, what: &str) -> (usize, usize, usize) {
    let s = h.screen();
    let mut rows = 0;
    if *s.tabs().active().nav.page() != Page::Home {
        let table = &s.tabs().active().table;
        let m = table.model();
        let px = i32::try_from(s.art().key().small).unwrap_or(16);
        let mut out = CellOut::default();
        for row in table.visible_rows().filter(|r| *r < ListModel::len(m)) {
            m.cell(row, ColId(0), &mut out);
            let icon = out.icon.unwrap_or_else(|| panic!("{what}: row {row} has no icon"));
            let bmp = m.icon(icon, px).unwrap_or_else(|| panic!("{what}: row {row}'s icon draws nothing"));
            assert!(bmp.width > 0 && bmp.pixels.iter().any(|p| p >> 24 != 0), "{what}: row {row} is blank");
            rows += 1;
        }
    }
    let specs = tab::specs_of(s, UiLang::EN);
    for t in &specs {
        let icon = t.icon.as_ref().unwrap_or_else(|| panic!("{what}: tab {} has no icon", t.label));
        assert!(icon.pixels.iter().any(|p| p >> 24 != 0), "{what}: tab {} is blank", t.label);
    }
    let entries = sidebar::of(s).shown_items();
    for e in entries.iter().filter(|e| !e.section) {
        assert!(e.art || e.glyph, "{what}: sidebar entry {} has no icon", e.key);
    }
    (rows, specs.len(), entries.len())
}

#[test]
fn no_row_tab_or_sidebar_entry_without_an_icon_in_any_scene() {
    let (mut rows, mut tabs, mut entries) = (0, 0, 0);
    for s in preview::scenes() {
        for c in preview::cells(s.cells) {
            let fakes = Fakes::new();
            let mut h = preview::harness(&s, &c, &fakes);
            h.render();
            let (r, t, e) = scan(&h, &format!("{} {}", s.name, c.tag));
            (rows, tabs, entries) = (rows + r, tabs + t, entries + e);
        }
    }
    assert!(rows > 1_000 && tabs > 100 && entries > 100, "the sweep saw {rows} rows, {tabs} tabs, {entries} entries");
}

#[test]
fn the_first_frame_already_draws_the_art() {
    let f = Fakes::new();
    f.enumr.queue(&wp(r"C:\made-up\docs"), fakes::listing(&[("sub", true, 0, day(1)), ("a.pdf", false, 9, day(1))]));
    let shared = f.shared(UiLang::EN);
    let t = shared.new_tab();
    let s = FilesScreen::new(shared, 1, Location::Fs(wp(r"C:\made-up\docs")), None, t);
    let mut h = Harness::new(s, SizeL { w: 900, h: 600 }, 144, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    // No host has answered and the class icons are pending: the art is there.
    assert!(icon_reqs(&f).is_empty(), "{:?}", f.shell.requests());
    let (rows, tabs, _) = scan(&h, "first frame");
    assert_eq!((rows, tabs), (2, 1));
    assert_eq!(art_of(&h, "sub"), Some(Art::Folder));
    assert_eq!(art_of(&h, "a.pdf"), Some(Art::File(oled_ui::art::Family::Pdf)));
    assert_eq!(h.screen().art().key().small, 24, "the book follows the window's DPI");
}

#[test]
fn folders_never_ask_the_shell() {
    let f = Fakes::new();
    let rows = [("Downloads", true, 0, day(1)), ("photos.2024", true, 0, day(2)), ("tools.exe", true, 0, day(3))];
    let h = window(&f, r"C:\made-up\folders", &rows, no_known());
    assert!(icon_reqs(&f).is_empty(), "a folder's icon is never asked: {:?}", f.shell.requests());
    assert!(f.icons.noted().is_empty(), "nor its class icon: {:?}", f.icons.noted());
    for (name, ..) in rows {
        assert_eq!(art_of(&h, name), Some(Art::Folder), "{name}");
    }
}

#[test]
fn known_folders_by_path_in_the_list_the_tabs_and_home() {
    let f = Fakes::new();
    let known = KnownFolders::new(
        vec![
            (KnownName::Downloads, wp(r"C:\Users\made-up\Downloads")),
            (KnownName::Music, wp(r"C:\Users\made-up\Music")),
        ],
        Some(b'C'),
    );
    let rows = [("Downloads", true, 0, day(1)), ("Music", true, 0, day(1)), ("Videos", true, 0, day(1))];
    let mut h = window(&f, r"C:\Users\made-up", &rows, known.clone());
    assert_eq!(art_of(&h, "Downloads"), Some(Art::Downloads));
    assert_eq!(art_of(&h, "Music"), Some(Art::Music));
    assert_eq!(art_of(&h, "Videos"), Some(Art::Folder), "not a known folder of this user");
    // A folder named Downloads elsewhere is a plain folder, in the list and in its tab.
    let f2 = Fakes::new();
    let h2 = window(&f2, r"D:\made-up", &[("Downloads", true, 0, day(1))], known.clone());
    assert_eq!(art_of(&h2, "Downloads"), Some(Art::Folder));
    let drives = h.screen().shared().drives.borrow().all().to_vec();
    let elsewhere = Location::Fs(wp(r"D:\made-up\Downloads"));
    assert_eq!(location_art(&elsewhere, &known, &drives), Art::Folder);
    // A new tab at the known folder takes its art from creation.
    let shared = Rc::clone(h.screen().shared());
    let at = Location::Fs(wp(r"C:\Users\made-up\Downloads"));
    h.screen_mut().tabs_mut().open(tab::new_tab(&shared, 1, at.clone()), false);
    let specs = tab::specs_of(h.screen(), UiLang::EN);
    assert_eq!(specs.len(), 2);
    assert!(specs.iter().all(|s| s.icon.is_some()), "every tab has its art, the new one too");
    assert_eq!(location_art(&at, &known, &drives), Art::Downloads);
    // Home's pinned known folder draws its art.
    let f3 = Fakes::new();
    f3.options.set(files_engine::options::FilesOptions {
        pins: vec![r"C:\Users\made-up\Downloads".into()],
        ..files_engine::options::FilesOptions::default()
    });
    let h3 = window(&f3, r"C:\made-up", &[("a.txt", false, 1, day(1))], known);
    let items = home::content(h3.screen());
    assert!(items.iter().any(|i| i.art == Art::Downloads), "{:?}", items.iter().map(|i| i.art).collect::<Vec<_>>());
    assert!(items.iter().any(|i| i.art == Art::RecycleBin) && items.iter().any(|i| i.art == Art::DriveSystem));
}

#[test]
fn a_fresh_read_of_the_known_folders_reaches_the_rows() {
    let f = Fakes::new();
    let mut h = window(&f, r"C:\Users\made-up", &[("Pictures", true, 0, day(1))], no_known());
    assert_eq!(art_of(&h, "Pictures"), Some(Art::Folder));
    let list = vec![(KnownName::Pictures, wp(r"C:\Users\made-up\Pictures"))];
    h.send(Box::new(files_engine::msg::Msg::Job { win: 1, done: files_engine::msg::JobDone::KnownFolders(list) }));
    f.pump(&mut h, 1);
    h.render();
    assert_eq!(art_of(&h, "Pictures"), Some(Art::Pictures));
    let session = h.screen().shared().session.borrow().known.get("pictures").cloned();
    assert_eq!(session.as_deref(), Some(r"C:\Users\made-up\Pictures"), "kept for the next start's first frame");
}

/// Shortcuts: a local one is asked of the host (which reads it without resolving it); one on a share, a URL file and
/// a shortcut that is a link are not.
#[test]
fn shortcuts_are_asked_only_from_a_local_folder() {
    let f = Fakes::new();
    let rows = [("a.lnk", false, 10, day(1)), ("b.url", false, 10, day(1)), ("c.txt", false, 10, day(1))];
    f.enumr.queue(&wp(r"C:\made-up\links"), fakes::listing(&rows));
    let h = window_queued(&f, r"C:\made-up\links");
    let asked: Vec<ItemRef> = icon_reqs(&f).into_iter().flatten().collect();
    assert_eq!(asked, [ItemRef::Path(wp(r"C:\made-up\links\a.lnk"))], "{asked:?}");
    assert_eq!(art_of(&h, "a.lnk"), Some(Art::FileGeneric), "the generic page until its icon comes");
    assert_eq!(art_of(&h, "b.url"), Some(Art::FileGeneric), "the generic page until its class icon comes");
    let f2 = Fakes::new();
    let _ = window(&f2, r"\\made-up-server\share", &rows, no_known());
    assert!(icon_reqs(&f2).is_empty(), "a shortcut on a share is never asked: {:?}", f2.shell.requests());
}

/// A pair the breakers turned off leaves only its own rows out of a request: the other rows of the same listing are
/// still asked, whichever comes first, and the row left out keeps the class icon's wait.
#[test]
fn a_disabled_pair_leaves_only_its_rows_out_of_a_request() {
    let rows = [("a.exe", false, 10, day(1)), ("b.lnk", false, 10, day(1))];
    let f = Fakes::new();
    f.shell.disable(CallKind::Icon, "lnk");
    let h = window(&f, r"C:\made-up\mixed", &rows, no_known());
    let asked: Vec<ItemRef> = icon_reqs(&f).into_iter().flatten().collect();
    assert_eq!(asked, [ItemRef::Path(wp(r"C:\made-up\mixed\a.exe"))], "{asked:?}");
    assert_eq!(art_of(&h, "b.lnk"), Some(Art::FileGeneric), "the generic page until its class icon comes");
    let f2 = Fakes::new();
    f2.shell.disable(CallKind::Icon, "exe");
    let _ = window(&f2, r"C:\made-up\mixed", &rows, no_known());
    let asked: Vec<ItemRef> = icon_reqs(&f2).into_iter().flatten().collect();
    assert_eq!(asked, [ItemRef::Path(wp(r"C:\made-up\mixed\b.lnk"))], "{asked:?}");
}

/// A file without an extension draws the generic page from the first frame to the last: the class of the empty
/// extension is never asked, and an icon Windows gives for it (a folder's, on some systems) is never drawn.
#[test]
fn a_file_without_an_extension_draws_the_generic_page() {
    let f = Fakes::new();
    f.icons.set_icon(b"");
    let rows = [("readme", false, 58, day(1)), ("notes.txt", false, 10, day(1))];
    let h = window(&f, r"C:\made-up\plain", &rows, no_known());
    assert_eq!(art_of(&h, "readme"), Some(Art::FileGeneric), "never the class icon of the empty extension");
    assert!(f.icons.noted().iter().all(|e| !e.is_empty()), "the empty extension is never asked: {:?}", f.icons.noted());
}

/// A window over a listing already queued on the fakes.
fn window_queued(f: &Fakes, dir: &str) -> Harness<FilesScreen> {
    let shared = f.shared(UiLang::EN);
    let t = shared.new_tab();
    let s = FilesScreen::new(shared, 1, Location::Fs(wp(dir)), None, t);
    let mut h = Harness::new(s, SizeL { w: 900, h: 600 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    h.advance(1_000);
    f.pump(&mut h, 1);
    h.render();
    h
}

#[test]
fn high_contrast_brings_a_new_book_to_every_table() {
    let f = Fakes::new();
    let mut h = window(&f, r"C:\made-up\docs", &[("a.pdf", false, 9, day(1))], no_known());
    assert!(h.screen().art().key().hc.is_none());
    let hc = preview::cells(Cells::Four).into_iter().find(|c| c.tag == "hc-144").expect("the HC cell");
    h.set_tokens((hc.tokens)());
    h.render();
    let s = h.screen();
    assert!(s.art().key().hc.is_some(), "the art follows high contrast");
    assert!(s.tabs().iter().all(|t| Rc::ptr_eq(t.table.model().art(), s.art())), "every table holds the window's book");
}
