//! The window always shows the current state. A window repaints only what was damaged, over the pixels it showed
//! before; after real sequences of inputs and new data (the drives found after the first frame, a listing, Home from
//! the sidebar, Back, a search, a refresh with fewer items) the pixels it presents must equal a fresh paint of the same
//! state. Plain tests over the fakes through the kit's Harness: no window, no file system.

use std::rc::Rc;

use files_engine::drives::{DriveInfo, DriveKind};
use files_engine::fakes::{self, Fakes, FT_2026_11_21};
use files_engine::format::Fmt;
use files_engine::home;
use files_engine::listing::{NameFamily, WidePath};
use files_engine::msg::{Fwd, JobDone, Msg};
use files_engine::ops_client::UndoRecord;
use files_engine::sidebar;
use files_engine::tab::TABLE_ID;
use files_engine::toolmenus::filter_pick;
use files_engine::undo::{self, UndoEntry};
use files_engine::watch::{ChangeAction, RawChange, WatchEvent};
use files_engine::window::{FilesScreen, Shared, WinKind, WinRec};
use oled_trust::frame::files::{Location, OpId, OpKind, UndoEntry as Entry, UndoKind};
use oled_ui::harness::Harness;
use oled_ui::host::AppMsg;
use oled_ui::model::ListModel;
use oled_ui::{
    CaptionHit, CommandId, CommandTable, Event, EventCx, Lang, LayoutCx, PaintCx, PointL, PointP, RectP, Reply, Screen,
    SizeL, SizeP, Tokens, UiLang, WidgetId,
};

const GB: u64 = 1 << 30;
const ROOT: &str = r"C:\made-up\reports";

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).unwrap()
}

fn day(n: i64) -> i64 {
    FT_2026_11_21 - n * 864_000_000_000
}

fn drives() -> Vec<DriveInfo> {
    let d = |letter, label: &str, free, total| DriveInfo {
        letter,
        label: Some(label.to_string()),
        kind: DriveKind::Fixed,
        free: Some(free * GB),
        total: Some(total * GB),
        ready: true,
    };
    vec![d(b'C', "System", 412, 1000), d(b'D', "Data", 50, 1000)]
}

fn reports() -> Vec<(&'static str, bool, u64, i64)> {
    vec![
        ("invoices", true, 0, day(3)),
        ("projects", true, 0, day(9)),
        ("notes.txt", false, 1_200, day(1)),
        ("report-final-v2.pdf", false, 3_400_000, day(5)),
        ("photos-raw.zip", false, 90_000_000, day(40)),
    ]
}

/// A window at `at`, its queued jobs delivered, presented once as a window's first paint.
fn window(f: &Fakes, at: Location) -> Harness<FilesScreen> {
    window_at(f, at, 96)
}

/// window() at `dpi`.
fn window_at(f: &Fakes, at: Location, dpi: u32) -> Harness<FilesScreen> {
    window_sized(f, at, dpi, SizeL { w: 1000, h: 640 })
}

/// window() at `dpi` and `size` (logical px).
fn window_sized(f: &Fakes, at: Location, dpi: u32, size: SizeL) -> Harness<FilesScreen> {
    let shared = f.shared(UiLang::EN);
    *shared.fmt.borrow_mut() = Rc::new(Fmt::fixed_en());
    let tab = shared.new_tab();
    let s = FilesScreen::new(shared, 1, at, None, tab);
    let mut h = Harness::new(s, size, dpi, Tokens::oled());
    h.present();
    pump(f, &mut h);
    h
}

/// Delivers what the fakes hold for the window until nothing is left.
fn pump<S: Screen>(f: &Fakes, h: &mut Harness<S>) {
    for _ in 0..8 {
        if f.pump(h, 1) == 0 {
            break;
        }
    }
}

#[track_caller]
fn clean(h: &mut Harness<FilesScreen>, what: &str) {
    assert_eq!(h.stale(), None, "{what}: the window shows old pixels there");
}

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

fn here(h: &Harness<FilesScreen>) -> Location {
    h.screen().tabs().active().nav.location().clone()
}

#[test]
fn the_drives_found_after_the_first_frame_reach_home() {
    let f = Fakes::new();
    let mut h = window(&f, Location::Home);
    clean(&mut h, "Home before the drives");
    f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(drives()) });
    pump(&f, &mut h);
    clean(&mut h, "the drives arrived");
}

#[test]
fn a_listing_home_back_and_a_refresh_repaint_the_window() {
    let f = Fakes::new();
    f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
    let mut h = window(&f, Location::Fs(wp(ROOT)));
    f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(drives()) });
    pump(&f, &mut h);
    clean(&mut h, "the first listing");
    h.key("Down").key("Down");
    clean(&mut h, "rows selected by keys");
    let rows = sidebar::of(h.screen()).rows().to_vec();
    let home = sidebar::current_key(&rows, &Location::Home).expect("Home in the sidebar");
    let r = sidebar::of(h.screen()).entry_rect(home).expect("shown");
    h.click(centre(r));
    pump(&f, &mut h);
    assert_eq!(here(&h), Location::Home);
    clean(&mut h, "Home from the sidebar");
    f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
    h.key("Alt+Left");
    pump(&f, &mut h);
    assert_eq!(here(&h), Location::Fs(wp(ROOT)));
    clean(&mut h, "Back to the folder");
    // A delete as the folder's watch reports it: the row goes and the status line counts one item fewer.
    let (id, _, gen) = f.watch.watches().into_iter().last().expect("the folder is watched");
    let gone = RawChange { action: ChangeAction::Removed, name: b"notes.txt".to_vec().into_boxed_slice() };
    f.watch.emit(WatchEvent::Changes { id, gen, items: vec![gone] });
    pump(&f, &mut h);
    h.advance(300);
    pump(&f, &mut h);
    assert_eq!(ListModel::len(h.screen().tabs().active().table.model()), 4, "the deleted item left the list");
    clean(&mut h, "an item deleted");
    let fewer: Vec<_> = reports().into_iter().filter(|r| r.0 != "notes.txt" && r.0 != "photos-raw.zip").collect();
    f.enumr.queue(&wp(ROOT), fakes::listing(&fewer));
    h.key("F5");
    pump(&f, &mut h);
    clean(&mut h, "a refresh with one item fewer");
}

#[test]
fn a_search_and_its_end_repaint_the_window() {
    let f = Fakes::new();
    f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
    let mut h = window(&f, Location::Fs(wp(ROOT)));
    h.key("Ctrl+F");
    clean(&mut h, "Ctrl+F");
    h.type_text("no");
    h.advance(130);
    clean(&mut h, "a query narrows the list");
    h.type_text("zzqx");
    h.advance(130);
    clean(&mut h, "a query that finds nothing");
    h.key("Esc");
    h.advance(130);
    clean(&mut h, "Esc clears it");
}

/// The notes.txt of the folder removed, as its watch reports it.
fn remove_notes(f: &Fakes, h: &mut Harness<FilesScreen>) {
    let (id, _, gen) = f.watch.watches().into_iter().last().expect("the folder is watched");
    let gone = RawChange { action: ChangeAction::Removed, name: b"notes.txt".to_vec().into_boxed_slice() };
    f.watch.emit(WatchEvent::Changes { id, gen, items: vec![gone] });
    pump(f, h);
    h.advance(300);
    pump(f, h);
}

#[test]
fn the_selection_follows_the_window_in_and_out_of_focus() {
    for dpi in [96, 120] {
        let f = Fakes::new();
        f.enumr.queue(&wp(ROOT), fakes::listing(&reports()));
        let mut h = window_at(&f, Location::Fs(wp(ROOT)), dpi);
        f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(drives()) });
        pump(&f, &mut h);
        h.key("Down").key("Shift+Down").key("Shift+Down");
        clean(&mut h, &format!("{dpi} dpi: three rows selected"));
        h.set_active(false);
        clean(&mut h, &format!("{dpi} dpi: the window inactive (the selection and the sidebar's entry in grey)"));
        h.set_active(true);
        clean(&mut h, &format!("{dpi} dpi: active again"));
        // Away to another window, a file of the folder goes, then back.
        h.set_active(false);
        remove_notes(&f, &mut h);
        assert_eq!(ListModel::len(h.screen().tabs().active().table.model()), 4, "the removed item left the list");
        clean(&mut h, &format!("{dpi} dpi: an item removed while the window is inactive"));
        h.set_active(true);
        clean(&mut h, &format!("{dpi} dpi: back to the window"));
    }
}

/// Home at `dpi` and `size` with its drives.
fn home_with_drives(f: &Fakes, dpi: u32, size: SizeL) -> Harness<FilesScreen> {
    let mut h = window_sized(f, Location::Home, dpi, size);
    f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(drives()) });
    pump(f, &mut h);
    h
}

/// The focus is on an item of the Home page (its widget).
fn on_home(h: &Harness<FilesScreen>) -> bool {
    h.focused().is_some_and(|n| n.owner() == WidgetId(70))
}

/// From a Home item, the arrows walk its section and back: every item's ring is drawn whole.
fn walk_home(h: &mut Harness<FilesScreen>, what: &str) {
    let n = home::of(h.screen()).items().len();
    for key in ["Right", "Down", "End", "Left", "Up", "Home"] {
        for k in 1..=n {
            let before = h.focused();
            h.key(key);
            let at = h.focused();
            clean(h, &format!("{what}: {key} {k} on {at:?}"));
            if at == before {
                break;
            }
        }
    }
}

#[test]
fn every_focus_ring_is_drawn_whole_by_the_keyboard() {
    for dpi in [96, 120, 144] {
        let f = Fakes::new();
        let mut h = home_with_drives(&f, dpi, SizeL { w: 1000, h: 640 });
        clean(&mut h, &format!("{dpi} dpi: Home with its drives"));
        let mut walked = 0;
        for n in 1..=4 {
            h.key("Tab");
            let at = h.focused();
            clean(&mut h, &format!("{dpi} dpi: Tab {n} on {at:?}"));
            if on_home(&h) {
                walk_home(&mut h, &format!("{dpi} dpi: Tab {n}"));
                walked += 1;
            }
        }
        // The sidebar's entries one by one (the arrows move the focus; Enter would go there).
        let mut moved = 0;
        for n in 1..=12 {
            let before = h.focused();
            h.key("Down");
            moved += usize::from(h.focused() != before);
            let at = h.focused();
            clean(&mut h, &format!("{dpi} dpi: Down {n} on {at:?}"));
        }
        assert!(moved > 3, "{dpi} dpi: the arrows move the focus through the sidebar");
        for n in 5..=24 {
            h.key("Tab");
            let at = h.focused();
            clean(&mut h, &format!("{dpi} dpi: Tab {n} on {at:?}"));
            if on_home(&h) {
                walk_home(&mut h, &format!("{dpi} dpi: Tab {n}"));
                walked += 1;
            }
        }
        assert!(walked > 0, "{dpi} dpi: Tab reaches the Home page's items");
        for n in 1..=24 {
            h.key("Shift+Tab");
            let at = h.focused();
            clean(&mut h, &format!("{dpi} dpi: Shift+Tab {n} on {at:?}"));
        }
    }
}

/// Home's rings at 144 dpi where a band edge or the window's width falls next to them, also as the window goes out
/// of focus and back.
#[test]
fn the_rings_of_home_stay_whole_at_144_dpi() {
    let f = Fakes::new();
    let mut h = home_with_drives(&f, 144, SizeL { w: 1040, h: 640 });
    clean(&mut h, "1040x640: Home with its drives");
    for n in 1..=8 {
        h.key("Tab");
        let at = h.focused();
        clean(&mut h, &format!("1040x640: Tab {n} on {at:?}"));
    }
    let f = Fakes::new();
    let mut h = home_with_drives(&f, 144, SizeL { w: 1100, h: 640 });
    clean(&mut h, "1100x640: Home with its drives");
    for n in 1..=6 {
        h.key("Tab");
        let at = h.focused();
        clean(&mut h, &format!("1100x640: Tab {n} on {at:?}"));
        h.set_active(false);
        clean(&mut h, &format!("1100x640: Tab {n} on {at:?}, the window inactive"));
        h.set_active(true);
        clean(&mut h, &format!("1100x640: Tab {n} on {at:?}, active again"));
    }
}

/// A new tab at Home, the focus on the last stop, then the wheel over the page.
#[test]
fn a_new_tab_and_the_wheel_over_home_repaint_the_window() {
    let f = Fakes::new();
    let mut h = home_with_drives(&f, 120, SizeL { w: 1000, h: 640 });
    h.key("Ctrl+T");
    pump(&f, &mut h);
    clean(&mut h, "Ctrl+T");
    h.key("Shift+Tab");
    let at = h.focused();
    clean(&mut h, &format!("Shift+Tab on {at:?}"));
    let body = h.screen().rects().body;
    let at = PointL { x: centre(body).x * 96 / 120, y: centre(body).y * 96 / 120 };
    for notches in [-3.0, -3.0, 3.0, -1.0] {
        h.wheel(at, notches);
        clean(&mut h, &format!("{notches} notches over Home"));
        for n in 0..10 {
            h.advance(16);
            clean(&mut h, &format!("{notches} notches over Home, frame {n}"));
        }
    }
}

// The general property, by random sequences: after any sequence of keys, typing, clicks, hovers, wheel turns, time,
// files removed in the folder shown, drives coming and going, activation flips, families of the Filter menu, typed
// addresses, changes waiting to be undone or done again in another folder and a change of language, the window
// presented after each step equals a fresh paint of the same state. Fake data only (Fakes for every service), and only
// inputs that open, move, select, narrow or tell: no Space, Delete, rename, clipboard or right click, no click in the
// command bar (hovers only) or on a notice's button, no pointer step on the caption (Part::Tabs), Enter only in the address field after a shell: name (a known folder or one
// with no folder), a Filter family as its pick reaches the window (no menu is picked from), Ctrl+Z and Ctrl+Y only
// while what they name is in another folder (they answer with a notice), and an open menu is closed with Esc before
// anything else. The sequences come from fixed seeds; a failure prints the seed and the shortest failing sequence.

/// SplitMix64: a small generator whose output depends on the seed only.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: i32) -> i32 {
        (self.next() % n.max(1) as u64) as i32
    }

    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as i32) as usize]
    }
}

/// Where a pointer step lands: a part of the window's layout, at a fraction (per mille) of its width and height.
#[derive(Clone, Copy, Debug)]
enum Part {
    Side,
    Body,
    Status,
    Address,
    /// The tab strip's row; a point the window gives to its caption (the drag area and the caption buttons) is left
    /// out: the real window handles it in its frame, the screen never sees it.
    Tabs,
    /// The command bar, for hovers only: a click there runs a file command, the clipboard or a menu.
    CommandBar,
}

/// One step of a sequence.
#[derive(Clone, Copy, Debug)]
enum Step {
    Key(&'static str),
    Char(char),
    Click(Part, i32, i32),
    Hover(Part, i32, i32),
    Wheel(Part, i32, i32, i8),
    Wait(u32),
    /// The n-th name still listed in the watched folder shown goes, as its watch reports it.
    Remove(u32),
    /// A new list of drives (more free space, one drive more or fewer, by the number).
    Drives(u8),
    Active(bool),
    /// A family of the Filter menu turned on or off, or Show all (by the number), as its pick reaches the window.
    Filter(u8),
    /// Ctrl+L, an address typed (a known folder, or a known name with no folder, by the number), Enter.
    Go(u8),
    /// A change made in another folder waits on the undo stack (even) or the redo stack (odd), as an operation's
    /// record leaves it; the window is told as after any operation.
    Elsewhere(u8),
    /// The suite's language changes while the window is open: Italian (true) or English.
    Lang(bool),
}

/// The keys that move, select, search, open tabs and go back or up; none of them changes a file.
const KEYS: &str = "Tab Tab Shift+Tab Up Down Down Left Right Home End PgUp PgDn Esc Esc Backspace Ctrl+F Ctrl+T \
    Ctrl+Tab Ctrl+Shift+Tab Ctrl+A Alt+Left Alt+Right Alt+Up F5 F6 Ctrl+L Shift+Down Shift+Up Ctrl+Z Ctrl+Y";

/// What Step::Go types: two known folders of the session (the 200 files, the small folder) and a known name the
/// session has no folder for.
const ADDRESSES: [&str; 3] = ["shell:Documents", "shell:Downloads", "shell:Music"];

/// The folder of the changes Step::Elsewhere leaves: never listed, never shown.
const ELSEWHERE: &str = r"C:\made-up\elsewhere";

/// Characters typed: a type-ahead in a list, a query in the search field, a path in the address field.
const CHARS: &[char] = &['r', 'e', 'p', 'o', 'n', 'z', 'q', 'a', '1', '.', '-'];

fn part(r: &mut Rng) -> Part {
    r.pick(&[Part::Side, Part::Body, Part::Body, Part::Body, Part::Status, Part::Address, Part::Tabs])
}

/// part() and the command bar: where a hover lands.
fn hover_part(r: &mut Rng) -> Part {
    r.pick(&[Part::Side, Part::Body, Part::Body, Part::Body, Part::Status, Part::Address, Part::Tabs, Part::CommandBar])
}

/// `n` steps from `seed`. A wheel turn is often followed by frames of its animation.
fn sequence(seed: u64, n: usize) -> Vec<Step> {
    let mut r = Rng(seed);
    let keys: Vec<&'static str> = KEYS.split_whitespace().collect();
    let (mut active, mut italian) = (true, false);
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        let step = match r.below(100) {
            0..=29 => Step::Key(r.pick(&keys)),
            30..=37 => Step::Char(r.pick(CHARS)),
            38..=48 => Step::Click(part(&mut r), r.below(1000), r.below(1000)),
            49..=62 => Step::Hover(hover_part(&mut r), r.below(1000), r.below(1000)),
            63..=72 => {
                let p = part(&mut r);
                out.push(Step::Wheel(p, r.below(1000), r.below(1000), r.pick(&[-3, -1, 1, 3])));
                for _ in 0..r.below(6) {
                    out.push(Step::Wait(16));
                }
                continue;
            }
            73..=84 => Step::Wait(r.pick(&[16, 16, 16, 33, 50, 130, 300, 1100])),
            85..=89 => Step::Remove(r.below(1000) as u32),
            90..=92 => Step::Drives(r.below(250) as u8),
            93..=94 => Step::Filter(r.below(250) as u8),
            95 => Step::Go(r.below(250) as u8),
            96 => Step::Elsewhere(r.below(250) as u8),
            97 => {
                italian = !italian;
                Step::Lang(italian)
            }
            _ => {
                active = !active;
                Step::Active(active)
            }
        };
        out.push(step);
    }
    out.truncate(n);
    out
}

/// The folder of 200 made-up files a sequence can start in, beside the small one and Home.
const BIG: &str = r"C:\made-up\big";

/// The names of a batch, in order.
fn names_of(b: &files_engine::listing::types::Batch) -> Vec<Vec<u8>> {
    let name = |e: &files_engine::listing::types::RawEntry| {
        let at = e.name_off as usize;
        b.names[at..at + usize::from(e.name_len)].to_vec()
    };
    b.entries.iter().map(name).collect()
}

/// A menu's pick as it reaches the window (Event::Command), so a sequence never picks a menu's row by a key.
struct Pick(u32);

/// The window as the sequences drive it: a Pick reaches the screen as from its menu, with the screen's own reply.
struct Wrap(FilesScreen);

impl Screen for Wrap {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.0.layout(cx, avail)
    }
    fn paint(&self, cx: &mut PaintCx) {
        self.0.paint(cx)
    }
    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.0.event(cx, ev)
    }
    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        match msg.downcast::<Pick>() {
            Ok(p) => self.0.event(cx, &Event::Command(CommandId(p.0))),
            Err(msg) => self.0.data(cx, msg),
        }
    }
    fn commands(&self) -> &CommandTable {
        self.0.commands()
    }
    fn caption_hit(&self, p: PointP) -> CaptionHit {
        self.0.caption_hit(p)
    }
}

/// A window on the fakes, the names each folder holds as far as the window was told, and how many enumerations were
/// answered.
struct Run {
    f: Fakes,
    h: Harness<Wrap>,
    shared: Rc<Shared>,
    dpi: u32,
    listed: Vec<(WidePath, Vec<Vec<u8>>)>,
    answered: usize,
}

impl Run {
    /// A window in Home, the 200 files or the small folder (by `start`), in English or Italian (by `start` too),
    /// with its drives, presented.
    fn new(start: u64, size: SizeL, dpi: u32) -> Run {
        let f = Fakes::new();
        let at = match start % 3 {
            0 => Location::Home,
            1 => Location::Fs(wp(BIG)),
            _ => Location::Fs(wp(ROOT)),
        };
        let italian = start % 6 >= 3;
        let shared = f.shared(if italian { UiLang::IT } else { UiLang::EN });
        *shared.fmt.borrow_mut() = Rc::new(if italian { Fmt::fixed_it() } else { Fmt::fixed_en() });
        // As the app records every main window: news for all of them (the drives) reach this one as a Bump.
        let rec = WinRec { win: 1, kind: WinKind::Main, wref: None, hwnd: None, location: None };
        shared.windows.borrow_mut().push(rec);
        // The known folders a typed shell: name opens (Step::Go).
        let mut session = shared.session.borrow_mut();
        session.known.insert("documents".into(), BIG.into());
        session.known.insert("downloads".into(), ROOT.into());
        drop(session);
        let tab = shared.new_tab();
        let screen = Wrap(FilesScreen::new(Rc::clone(&shared), 1, at, None, tab));
        let mut h = Harness::new(screen, size, dpi, Tokens::oled()).lang(if italian { Lang::It } else { Lang::En });
        h.present();
        let mut run = Run { f, h, shared, dpi, listed: Vec::new(), answered: 0 };
        run.f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(drives()) });
        run.settle();
        run.h.present();
        run
    }

    /// Answers every enumeration the window started (the 200 files for BIG, the small folder's for any other) and
    /// delivers what the fakes hold.
    fn settle(&mut self) {
        for _ in 0..6 {
            pump(&self.f, &mut self.h);
            let jobs = self.f.enumr.jobs();
            if jobs.len() == self.answered {
                break;
            }
            for j in &jobs[self.answered..] {
                let b = if j.dir == wp(BIG) { fakes::listing_n(200, 7) } else { fakes::listing(&reports()) };
                self.listed.retain(|(d, _)| *d != j.dir);
                self.listed.push((j.dir.clone(), names_of(&b)));
                self.f.enumr.queue(&j.dir, b);
            }
            self.answered = jobs.len();
        }
    }

    fn at(&self) -> Location {
        self.h.screen().0.tabs().active().nav.location().clone()
    }

    /// The address row's field has the keyboard: the path bar's field (pathline's widget 23 with the bar's field bit).
    fn in_address(&self) -> bool {
        self.h.focused().is_some_and(|n| n.owner() == WidgetId(23 | 0x4000_0000))
    }

    /// The window gives the point `at` (logical px) to its caption: its drag area or a caption button.
    fn on_caption(&self, at: PointL) -> bool {
        let d = self.dpi as i32;
        self.h.screen().caption_hit(PointP { x: at.x * d / 96, y: at.y * d / 96 }) != CaptionHit::Client
    }

    /// The physical point `at` (logical px) falls on the notice of the status line while it has a button.
    fn on_notice_button(&self, at: PointL) -> bool {
        let st = self.h.screen().0.status();
        let d = self.dpi as i32;
        let p = PointP { x: at.x * d / 96, y: at.y * d / 96 };
        st.notice().is_some_and(|n| n.action.is_some()) && st.placed().notice.inset(-d / 12, -d / 12).contains(p)
    }

    /// Ctrl+Z or Ctrl+Y would change the folder on screen (what they name is here): the sequence leaves the key out.
    fn would_change_here(&self, key: &str) -> bool {
        let stack = self.shared.undo.borrow();
        let top = match key {
            "Ctrl+Z" => stack.top(),
            "Ctrl+Y" => stack.redo_top(),
            _ => return false,
        };
        top.is_some_and(|e| undo::elsewhere(&e.record, &self.at()).is_none())
    }

    /// A point of `part` at (fx, fy) per mille, in logical px.
    fn point(&self, part: Part, fx: i32, fy: i32) -> PointL {
        let l = self.h.screen().0.rects();
        let r = match part {
            Part::Side => l.side,
            Part::Body => l.body,
            Part::Status => l.status,
            Part::Address => l.toolbar,
            Part::Tabs => l.chrome,
            Part::CommandBar => l.cmdbar,
        };
        let r = if r.is_empty() { l.client } else { r };
        let (x, y) = (r.l + (r.w() - 1).max(0) * fx / 1000, r.t + (r.h() - 1).max(0) * fy / 1000);
        let d = self.dpi as i32;
        PointL { x: x * 96 / d, y: y * 96 / d }
    }

    fn apply(&mut self, s: Step) {
        // An open menu (or list) takes the next key: it is closed first, so no pick is ever made.
        if !self.h.menus().is_empty() {
            self.h.key("Esc");
            self.settle();
            return;
        }
        match s {
            Step::Key(k) => {
                if !self.would_change_here(k) {
                    self.h.key(k);
                }
            }
            Step::Char(c) => {
                self.h.type_text(&c.to_string());
            }
            Step::Click(p, x, y) => {
                let at = self.point(p, x, y);
                if !self.on_caption(at) {
                    if self.on_notice_button(at) || matches!(p, Part::CommandBar) {
                        self.h.hover(at);
                    } else {
                        self.h.click(at);
                    }
                }
            }
            Step::Hover(p, x, y) => {
                let at = self.point(p, x, y);
                if !self.on_caption(at) {
                    self.h.hover(at);
                }
            }
            Step::Wheel(p, x, y, n) => {
                let at = self.point(p, x, y);
                if !self.on_caption(at) {
                    self.h.wheel(at, f32::from(n));
                }
            }
            Step::Wait(ms) => {
                self.h.advance(ms);
            }
            Step::Remove(n) => self.remove(n),
            Step::Drives(n) => {
                let d = |letter, kind, free: u64| DriveInfo {
                    letter,
                    label: Some(format!("Disk {}", letter as char)),
                    kind,
                    free: Some(free * GB),
                    total: Some(1000 * GB),
                    ready: true,
                };
                let mut v = vec![d(b'C', DriveKind::Fixed, 100 + u64::from(n) * 3)];
                if n % 5 != 0 {
                    v.push(d(b'D', DriveKind::Fixed, 50 + u64::from(n)));
                }
                if n % 3 == 0 {
                    v.push(d(b'E', DriveKind::Removable, 7));
                }
                self.f.hub.post(Msg::Job { win: 1, done: JobDone::Drives(v) });
            }
            Step::Active(on) => {
                self.h.set_active(on);
            }
            Step::Filter(n) => {
                // The Filter button works in a folder only.
                if matches!(self.at(), Location::Fs(_)) {
                    let all = NameFamily::ALL.len() as u32;
                    let n = u32::from(n) % (all + 1);
                    self.h.send(Box::new(Pick(if n == all { filter_pick::SHOW_ALL } else { filter_pick::BASE + n })));
                }
            }
            Step::Go(n) => self.go(ADDRESSES[usize::from(n) % ADDRESSES.len()]),
            Step::Elsewhere(n) => {
                let dir = wp(ELSEWHERE);
                let file = |name: &str| dir.join(&name.encode_utf16().collect::<Vec<u16>>()).unwrap();
                let (from, to) = (file("draft.txt"), file("plan.txt"));
                let op = OpId(900 + u32::from(n));
                let entries = vec![Entry { from, to, size: 1, mtime: 0, dir: false, bin: None }];
                let record = UndoRecord { of: op, kind: UndoKind::RenameBack, replaced: 0, entries };
                let e = UndoEntry { op, kind: OpKind::Rename, record };
                if n % 2 == 0 {
                    self.shared.undo.borrow_mut().push(e);
                } else {
                    self.shared.undo.borrow_mut().push_redo(e);
                }
                self.h.send(Box::new(Msg::Fwd(Fwd::Ops)));
            }
            Step::Lang(italian) => {
                // As the theme file's change reaches the app: nothing when the language is the same.
                let lang = if italian { UiLang::IT } else { UiLang::EN };
                if self.shared.lang.get() != lang {
                    self.h.set_lang(if italian { Lang::It } else { Lang::En });
                    self.shared.lang.set(lang);
                    *self.shared.fmt.borrow_mut() = Rc::new(if italian { Fmt::fixed_it() } else { Fmt::fixed_en() });
                    self.h.send(Box::new(Msg::Lang));
                }
            }
        }
        self.settle();
    }

    /// Ctrl+L, `text` typed, Enter: only while the address field has the keyboard and no list is open under it.
    fn go(&mut self, text: &str) {
        self.h.key("Ctrl+L");
        self.settle();
        if !self.in_address() {
            return;
        }
        self.h.type_text(text);
        self.settle();
        if !self.h.menus().is_empty() {
            self.h.key("Esc");
            self.settle();
        }
        if self.in_address() && self.h.menus().is_empty() {
            self.h.key("Enter");
        }
    }

    /// A name the folder shown still lists goes, as its watch reports it.
    fn remove(&mut self, n: u32) {
        let Location::Fs(dir) = self.at() else { return };
        let Some((id, _, gen)) = self.f.watch.watches().into_iter().rev().find(|w| w.1 == dir) else { return };
        let Some((_, names)) = self.listed.iter_mut().find(|(d, _)| *d == dir) else { return };
        if names.is_empty() {
            return;
        }
        let name = names.remove(n as usize % names.len());
        let gone = RawChange { action: ChangeAction::Removed, name: name.into_boxed_slice() };
        self.f.watch.emit(WatchEvent::Changes { id, gen, items: vec![gone] });
        self.settle();
        self.h.advance(300);
    }
}

/// Runs `steps`, presenting after each: the index of the first step that leaves stale pixels, and where.
fn first_stale(start: u64, size: SizeL, dpi: u32, steps: &[Step]) -> Option<(usize, RectP)> {
    let mut run = Run::new(start, size, dpi);
    for (i, s) in steps.iter().enumerate() {
        run.apply(*s);
        run.h.present();
        if let Some(r) = run.h.stale() {
            return Some((i, r));
        }
    }
    None
}

/// The failing prefix made shorter: steps left out one chunk at a time while the window still goes stale.
fn shrink(start: u64, size: SizeL, dpi: u32, mut steps: Vec<Step>) -> (Vec<Step>, RectP) {
    let mut bad = first_stale(start, size, dpi, &steps).expect("the sequence fails");
    steps.truncate(bad.0 + 1);
    let mut chunk = steps.len() / 2;
    let mut runs = 0;
    while chunk > 0 && runs < 400 {
        let mut i = 0;
        while i + chunk <= steps.len() && runs < 400 {
            let mut fewer = steps.clone();
            fewer.drain(i..i + chunk);
            runs += 1;
            match first_stale(start, size, dpi, &fewer) {
                Some(b) => {
                    fewer.truncate(b.0 + 1);
                    steps = fewer;
                    bad = b;
                }
                None => i += chunk,
            }
        }
        chunk /= 2;
    }
    (steps, bad.1)
}

/// Every seed at every DPI in a window of `size`; each seed starts in Home, the 200 files or the small folder.
fn random_sequences(size: SizeL, seeds: &[u64], n: usize) {
    for dpi in [96, 120, 144] {
        for &seed in seeds {
            let steps = sequence(seed, n);
            if first_stale(seed, size, dpi, &steps).is_some() {
                let (short, at) = shrink(seed, size, dpi, steps);
                panic!(
                    "{}x{} at {dpi} dpi, seed {seed:#x}: the window shows old pixels at {at:?} after {} steps: {short:?}",
                    size.w,
                    size.h,
                    short.len()
                );
            }
        }
    }
}

const SEEDS: [u64; 6] = [0x5EED_0001, 0x5EED_0002, 0x5EED_0003, 0x5EED_0004, 0x5EED_0005, 0x5EED_0006];

#[test]
fn random_sequences_keep_the_window_true_at_1000x640() {
    random_sequences(SizeL { w: 1000, h: 640 }, &SEEDS, 150);
}

#[test]
fn random_sequences_keep_the_window_true_at_760x560() {
    random_sequences(SizeL { w: 760, h: 560 }, &SEEDS, 150);
}

#[test]
fn random_sequences_keep_the_window_true_when_narrow() {
    random_sequences(SizeL { w: 560, h: 480 }, &SEEDS, 150);
}

/// Sequences the random sequences found, kept as they are: the address bar lit by a hover over a crumb, Home's
/// scrollbar hiding in a new tab, the drives' figures in the status line, the narrow toolbar's hidden search button,
/// the narrow search field closed by Tab under a Filter family (the reply to its focus event was lost), a tab's close
/// button reached without crossing the tab, which lights the whole tab.
#[test]
fn the_sequences_found_keep_the_window_true() {
    let (wide, narrow) = (SizeL { w: 1000, h: 640 }, SizeL { w: 560, h: 480 });
    let cases: [(u64, SizeL, u32, Vec<Step>); 7] = [
        (1, wide, 96, vec![Step::Hover(Part::Address, 125, 528)]),
        (1, SizeL { w: 760, h: 560 }, 96, vec![Step::Hover(Part::Address, 696, 424)]),
        (
            0,
            narrow,
            96,
            vec![Step::Drives(147), Step::Key("Ctrl+T"), Step::Wheel(Part::Body, 575, 734, -1), Step::Wait(1100)],
        ),
        (
            1,
            narrow,
            96,
            vec![Step::Remove(32), Step::Key("Shift+Tab"), Step::Drives(202), Step::Click(Part::Body, 959, 534)],
        ),
        (1, narrow, 120, vec![Step::Key("Ctrl+F"), Step::Key("Tab")]),
        (
            0x5EED_0001,
            narrow,
            96,
            vec![Step::Key("F6"), Step::Filter(110), Step::Key("Shift+Tab"), Step::Key("Tab"), Step::Remove(769)],
        ),
        (
            1,
            wide,
            96,
            vec![
                Step::Key("Ctrl+T"),
                Step::Key("Ctrl+T"),
                Step::Key("Ctrl+1"),
                Step::Wait(1100),
                Step::Hover(Part::Body, 500, 500),
                Step::Wait(400),
                Step::Hover(Part::Tabs, 394, 514),
                Step::Wait(300),
            ],
        ),
    ];
    for (start, size, dpi, steps) in cases {
        if let Some((i, at)) = first_stale(start, size, dpi, &steps) {
            panic!("{}x{} at {dpi} dpi: old pixels at {at:?} after step {i} of {steps:?}", size.w, size.h);
        }
    }
}

/// One step of Run, then the window presented and compared with a fresh paint.
#[track_caller]
fn step(run: &mut Run, s: Step, what: &str) {
    run.apply(s);
    run.h.present();
    assert_eq!(run.h.stale(), None, "{what} ({s:?}): the window shows old pixels there");
}

/// The states the random sequences reach by chance, each once: a typed known folder and Enter (the list takes the
/// keyboard), a selection under a Filter family and a search, the notices that name a change in another folder, a
/// known name with no folder, and a change of language.
#[test]
fn typed_addresses_filters_notices_and_the_language_keep_the_window_true() {
    for dpi in [96, 120, 144] {
        let mut run = Run::new(2, SizeL { w: 1000, h: 640 }, dpi);
        step(&mut run, Step::Go(0), "shell:Documents and Enter");
        assert_eq!(run.at(), Location::Fs(wp(BIG)), "{dpi} dpi: the known folder opens");
        assert!(run.h.focused().is_some_and(|n| n.owner() == TABLE_ID), "{dpi} dpi: the list has the keyboard");
        for k in ["Down", "Shift+Down", "Shift+Down"] {
            step(&mut run, Step::Key(k), "a selection");
        }
        let all = NameFamily::ALL.len() as u8;
        for n in [0, 1, all, 2, all] {
            step(&mut run, Step::Filter(n), "a Filter family with a selection");
        }
        step(&mut run, Step::Key("Ctrl+F"), "the search");
        step(&mut run, Step::Char('1'), "a query with a selection");
        step(&mut run, Step::Wait(130), "the query narrows the list");
        step(&mut run, Step::Filter(1), "a Filter family under the query");
        step(&mut run, Step::Key("Esc"), "the query cleared");
        step(&mut run, Step::Key("Esc"), "the list takes the keyboard back");
        step(&mut run, Step::Elsewhere(0), "a change waits in another folder");
        step(&mut run, Step::Key("Ctrl+Z"), "Ctrl+Z names it");
        assert!(run.h.screen().0.status().notice().is_some(), "{dpi} dpi: the notice of a change elsewhere");
        step(&mut run, Step::Wait(6_000), "the notice's hold ends");
        step(&mut run, Step::Elsewhere(1), "an undone change waits in another folder");
        step(&mut run, Step::Key("Ctrl+Y"), "Ctrl+Y names it");
        step(&mut run, Step::Go(1), "shell:Downloads and Enter");
        assert_eq!(run.at(), Location::Fs(wp(ROOT)), "{dpi} dpi: the other known folder opens");
        step(&mut run, Step::Go(2), "a known name with no folder");
        assert_eq!(run.at(), Location::Fs(wp(ROOT)), "{dpi} dpi: the window stays where it is");
        step(&mut run, Step::Key("Esc"), "Esc");
        step(&mut run, Step::Lang(true), "the language changes to Italian");
        step(&mut run, Step::Key("Ctrl+Z"), "Ctrl+Z in Italian");
        step(&mut run, Step::Lang(false), "the language changes back");
    }
}

fn first_row(run: &Run) -> usize {
    run.h.screen().0.tabs().active().table.visible_rows().start
}

/// A wheel turn of five notches over the list and a new tab, with the turn still under way (`early`) or once it has
/// ended; then back to the list's tab.
fn wheel_then_switch(run: &mut Run, early: bool) -> usize {
    step(run, Step::Wheel(Part::Body, 500, 500, -5), "a wheel turn over the list");
    step(run, Step::Wait(if early { 16 } else { 1000 }), "time");
    step(run, Step::Key("Ctrl+T"), "a new tab");
    step(run, Step::Wait(1000), "time");
    step(run, Step::Key("Ctrl+Shift+Tab"), "back to the list's tab");
    step(run, Step::Wait(1000), "time");
    first_row(run)
}

/// Every tab's table has the same id: a tab switch while the list's wheel scroll is under way must neither lose the
/// rest of the scroll nor keep it pending for the next turn. The list ends as after a switch once the scroll has
/// ended, and the next turn goes on from there by its own notches.
#[test]
fn a_tab_switch_during_a_wheel_scroll_neither_loses_nor_carries_it() {
    for dpi in [96, 144] {
        let mut ended = Run::new(1, SizeL { w: 1000, h: 640 }, dpi);
        let mut early = Run::new(1, SizeL { w: 1000, h: 640 }, dpi);
        let (a, b) = (wheel_then_switch(&mut ended, false), wheel_then_switch(&mut early, true));
        assert_eq!(b, a, "{dpi} dpi: the switch ends the scroll where it was going");
        for run in [&mut ended, &mut early] {
            step(run, Step::Wheel(Part::Body, 500, 500, -1), "one more notch");
            step(run, Step::Wait(1000), "time");
        }
        assert!(first_row(&ended) > a, "{dpi} dpi: the notch scrolls");
        assert_eq!(first_row(&early), first_row(&ended), "{dpi} dpi: the next turn goes on from there");
    }
}
