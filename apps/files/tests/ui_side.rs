//! The sidebar, the drives, the pins and Home (F4.8-F4.10): plain tests over the fakes through the kit's Harness, plus the
//! shell host's own answer for the pins. No window, no desktop.
#![allow(dead_code)]

mod common;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use files_engine::drives::{self, Budget, DriveApi, DriveInfo, DriveKind};
use files_engine::fakes::Fakes;
use files_engine::format::Fmt;
use files_engine::home;
use files_engine::icons::ArtBook;
use files_engine::knownfolders::{KnownFolders, KnownName};
use files_engine::listing::WidePath;
use files_engine::msg::{Fwd, JobDone, Msg};
use files_engine::options::FilesOptions;
use files_engine::services::ReqOwner;
use files_engine::shell_client::ShellReply;
use files_engine::sidebar::{self, Inputs, RowKind};
use files_engine::window::{FilesScreen, Shared};
use files_engine::{open, pins, status};
use oled_trust::frame::files::{Location, ReqId, ShellEvt, ShellReq};
use oled_ui::harness::Harness;
use oled_ui::widgets::sidebar::{NavAction, NavEntry};
use oled_ui::{PointL, SizeL, Tokens, UiLang, WidgetId};

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).expect("a made-up path parses")
}

fn drive(
    letter: u8,
    label: Option<&str>,
    kind: DriveKind,
    free: Option<u64>,
    total: Option<u64>,
    ready: bool,
) -> DriveInfo {
    DriveInfo { letter, label: label.map(String::from), kind, free, total, ready }
}

const GB: u64 = 1_000_000_000;

fn pc_drives() -> Vec<DriveInfo> {
    vec![
        drive(b'C', Some("System"), DriveKind::Fixed, Some(412 * GB), Some(1000 * GB), true),
        drive(b'D', Some("Data"), DriveKind::Fixed, Some(50 * GB), Some(1000 * GB), true),
    ]
}

/// build() over made-up state.
fn built(pins: &[&str], drives: &[DriveInfo], net: &[&str]) -> sidebar::Built {
    let (pins, net): (Vec<WidePath>, Vec<WidePath>) =
        (pins.iter().map(|p| wp(p)).collect(), net.iter().map(|p| wp(p)).collect());
    build_over(&pins, drives, &net, &KnownFolders::default(), &HashSet::new())
}

/// build() with known folders and the pins known not to exist.
fn build_with(
    pins: &[WidePath],
    drives: &[DriveInfo],
    known: &KnownFolders,
    missing: &HashSet<String>,
) -> sidebar::Built {
    build_over(pins, drives, &[], known, missing)
}

fn build_over(
    pins: &[WidePath],
    drives: &[DriveInfo],
    net: &[WidePath],
    known: &KnownFolders,
    missing: &HashSet<String>,
) -> sidebar::Built {
    let fmt = Fmt::fixed_en();
    let (expanded, children) = (HashSet::new(), HashMap::new());
    sidebar::build(&Inputs {
        lang: UiLang::EN,
        fmt: &fmt,
        like_explorer: false,
        pins,
        missing,
        drives,
        network: net,
        expanded: &expanded,
        children: &children,
        busy: None,
        art: &ArtBook::empty(),
        known,
    })
}

fn labels(b: &sidebar::Built) -> Vec<String> {
    b.items.iter().map(|i| i.label.to_string()).collect()
}

fn window_with(f: &Fakes, opts: FilesOptions, size: SizeL, at: Location) -> Harness<FilesScreen> {
    f.options.set(opts);
    let shared = f.shared(UiLang::EN);
    *shared.fmt.borrow_mut() = Rc::new(Fmt::fixed_en());
    let tab = shared.new_tab();
    let s = FilesScreen::new(shared, 1, at, None, tab);
    let mut h = Harness::new(s, size, 96, Tokens::oled());
    h.render();
    h
}

const WIDE: SizeL = SizeL { w: 900, h: 600 };

fn opts_with_pins(pins: &[&str]) -> FilesOptions {
    FilesOptions { pins: pins.iter().map(|p| p.to_string()).collect(), ..FilesOptions::default() }
}

fn shared_of(h: &Harness<FilesScreen>) -> Rc<Shared> {
    Rc::clone(h.screen().shared())
}

fn set_drives(h: &mut Harness<FilesScreen>, list: &[DriveInfo]) {
    let shared = shared_of(h);
    for d in list {
        shared.drives.borrow_mut().set(d.clone());
    }
    h.send(Box::new(Msg::Fwd(Fwd::Bump)));
    h.render();
}

fn row_at(h: &Harness<FilesScreen>, pred: impl Fn(&sidebar::Row) -> bool) -> usize {
    sidebar::of(h.screen()).rows().iter().position(pred).expect("the row is there")
}

/// A point in a row: dx from its plate's left edge (6 is the expander, 60 the label), at 96 dpi where logical px are
/// physical px; the vertical middle of the first line.
fn row_pt(h: &Harness<FilesScreen>, idx: usize, dx: i32, depth: i32) -> PointL {
    let sb = sidebar::of(h.screen());
    let rect = sb.entry_rect(sb.rows()[idx].key).expect("the row is shown");
    let dy = if matches!(sb.rows()[idx].kind, RowKind::Drive(_)) && rect.h() > 40 { 18 } else { rect.h() / 2 };
    PointL { x: rect.l + dx + 16 * depth, y: rect.t + dy }
}

fn location(h: &Harness<FilesScreen>) -> Location {
    h.screen().tabs().active().nav.location().clone()
}

// ---- F4.9 -----------------------------------------------------------------------------------------------------

#[test]
fn sections_and_rows() {
    let mut d = pc_drives();
    d.push(drive(b'Z', None, DriveKind::Network, None, None, true));
    let b = built(&[r"C:\made-up\work", r"D:\made-up\media"], &d, &[r"\\made-up-server\share"]);
    assert_eq!(
        labels(&b),
        [
            "Home",
            "Quick access",
            "work",
            "media",
            "This PC",
            "System (C:)",
            "Data (D:)",
            "Network",
            "Z:",
            r"\\made-up-server\share",
            "Network",
            "Recycle Bin"
        ]
    );
    let kinds: Vec<RowKind> = b.rows.iter().map(|r| r.kind).collect();
    assert_eq!(kinds[0], RowKind::Home);
    assert_eq!(kinds[1], RowKind::Section);
    assert_eq!(kinds[2], RowKind::Pin);
    assert_eq!(kinds[5], RowKind::Drive(b'C'));
    assert_eq!(kinds[9], RowKind::Net);
    assert_eq!(kinds[10], RowKind::NetHand);
    assert_eq!(kinds[11], RowKind::Recycle);
    let keys: HashSet<u64> = b.rows.iter().map(|r| r.key).collect();
    assert_eq!(keys.len(), b.rows.len(), "every row has its own key");
    assert!(b.items[1].section && !b.items[2].section);
    let heights: Vec<i32> = b.rows.iter().map(|r| r.h).collect();
    assert_eq!(heights, [32, 30, 32, 32, 30, 46, 46, 30, 32, 32, 32, 32], "sections 30, drives 46, entries 32");
    let sys = entry_of(&b, "System (C:)").drive.as_ref().expect("a drive entry");
    assert_eq!(sys.free.to_string(), "384 GB free");
    assert!((sys.used - 0.588).abs() < 0.001);
    for hand in ["Network", "Recycle Bin"] {
        let it = b.items.iter().rev().find(|i| i.label == hand).expect("the hand-off");
        let action = b.entries.iter().find(|(k, _)| *k == it.key).and_then(|(_, e)| e.action.as_ref());
        assert!(matches!(action, Some((NavAction::External, _))), "{hand} ends in the external arrow");
    }
    let pin = b.items.iter().find(|i| i.label == "work").expect("the pin");
    let action = b.entries.iter().find(|(k, _)| *k == pin.key).and_then(|(_, e)| e.action.as_ref());
    assert!(matches!(action, Some((NavAction::Pin, tip)) if *tip == "Remove from Quick access"));
}

#[test]
fn quick_access_is_hidden_without_pins_or_known_folders() {
    let b = built(&[], &pc_drives(), &[]);
    assert_eq!(&labels(&b)[..2], ["Home", "This PC"]);
}

fn kf(list: &[(KnownName, &str)]) -> KnownFolders {
    KnownFolders::new(list.iter().map(|(n, p)| (*n, wp(p))).collect(), Some(b'C'))
}

#[test]
fn known_folders_are_fixed_found_by_path_and_only_when_they_exist() {
    // The folders' own names mean nothing: the entries are found by path and named by the table.
    let known = kf(&[
        (KnownName::Videos, r"D:\made-up\clips"),
        (KnownName::Profile, r"C:\made-up\user"),
        (KnownName::Desktop, r"C:\made-up\user\Bureau"),
        (KnownName::Documents, r"C:\made-up\user\Documents"),
    ]);
    let (pins, none): (Vec<WidePath>, HashSet<String>) = (vec![wp(r"C:\made-up\Desktop")], HashSet::new());
    let b = build_with(&pins, &pc_drives(), &known, &none);
    assert_eq!(
        &labels(&b)[..6],
        ["Home", "Quick access", "Desktop", "Documents", "Videos", "Desktop"],
        "fixed order, then the pin of another folder that is only called Desktop"
    );
    let kinds: Vec<RowKind> = b.rows.iter().map(|r| r.kind).collect();
    assert_eq!(&kinds[2..6], [RowKind::Known, RowKind::Known, RowKind::Known, RowKind::Pin]);
    assert_eq!(b.rows[2].path, Some(wp(r"C:\made-up\user\Bureau")));
    // One whose check found it missing is left out, whatever its name.
    let missing: HashSet<String> = [pins::same_key(r"C:\made-up\user\Documents")].into_iter().collect();
    let b = build_with(&[], &pc_drives(), &known, &missing);
    assert_eq!(&labels(&b)[..5], ["Home", "Quick access", "Desktop", "Videos", "This PC"]);
    // A pin that is one of the folders is not listed twice; the profile is not one of the six.
    let twice = [wp(r"c:\MADE-UP\user\documents"), wp(r"C:\made-up\user")];
    let b = build_with(&twice, &pc_drives(), &known, &HashSet::new());
    assert_eq!(&labels(&b)[..6], ["Home", "Quick access", "Desktop", "Documents", "Videos", "user"]);
}

#[test]
fn capacity_thresholds() {
    let d = |free: u64| drive(b'E', None, DriveKind::Fixed, Some(free), Some(1000), true);
    let used = |free: u64| sidebar::used_fraction(&d(free)).expect("a size");
    assert!((used(412) - 0.588).abs() < 0.001);
    assert!(!status::attention(used(100)), "exactly 90 % used is not over");
    assert!(status::attention(used(99)), "90.1 % used is");
    assert!(sidebar::low_space(&d(99)) && !sidebar::low_space(&d(100)));
    assert_eq!(sidebar::used_fraction(&drive(b'E', None, DriveKind::Fixed, None, None, true)), None);
    assert_eq!(sidebar::used_fraction(&drive(b'E', None, DriveKind::Fixed, Some(0), Some(0), true)), None);
    // The sidebar's entry carries the same share, and the status line the same words and verdict.
    let b = built(&[], &[drive(b'E', Some("Tiny"), DriveKind::Fixed, Some(5 * GB), Some(100 * GB), true)], &[]);
    let line = entry_of(&b, "Tiny (E:)").drive.as_ref().expect("a drive entry");
    assert!((line.used - 0.95).abs() < 0.001);
}

#[test]
fn network_and_not_ready_drives() {
    let net = [drive(b'Z', Some("Share"), DriveKind::Network, Some(5 * GB), Some(100 * GB), true)];
    let b = built(&[], &net, &[]);
    let z = b.items.iter().find(|i| i.label == "Share (Z:)").expect("the mapped drive");
    assert!(z.trailing.is_none() && maybe_entry(&b, "Share (Z:)").is_none(), "no capacity line for a network drive");
    let off = [drive(b'E', Some("Empty"), DriveKind::Optical, None, None, false)];
    let b = built(&[], &off, &[]);
    let i = b.items.iter().position(|i| i.label == "Empty (E:)").expect("the drive");
    assert!(b.items[i].disabled, "not ready: disabled");
    let e = entry_of(&b, "Empty (E:)");
    assert_eq!(e.not_ready.as_ref().map(|t| t.to_string()), Some("Not ready".to_string()));
    assert_eq!(b.rows[i].h, 46, "it keeps its drive entry's height");
}

#[test]
fn status_texts_in_both_languages() {
    let c = drive(b'C', Some("System"), DriveKind::Fixed, Some(412 * GB), Some(1990 * GB), true);
    for (fmt, lang, name, free_of) in [
        (Fmt::fixed_en(), UiLang::EN, "System (C:)", "free of"),
        (Fmt::fixed_it(), UiLang::IT, "System (C:)", "liberi di"),
    ] {
        let shown = status::drive_shown(&c, None, &fmt, lang).expect("a size");
        assert_eq!(shown.name, name);
        let want = format!("{} {free_of} {}", fmt.size(412 * GB, false), fmt.size(1990 * GB, false));
        assert_eq!(shown.free_text, want);
        assert!(!shown.attention);
    }
    // The volume's own answer wins over the cache's, and near-full asks for attention.
    let shown = status::drive_shown(&c, Some(50 * GB), &Fmt::fixed_en(), UiLang::EN).expect("a size");
    assert!(shown.attention && (shown.used - 0.975).abs() < 0.001);
    assert!(status::drive_shown(
        &drive(b'C', None, DriveKind::Fixed, Some(1), None, true),
        None,
        &Fmt::fixed_en(),
        UiLang::EN
    )
    .is_none());
}

#[test]
fn selection_text_has_one_comma_and_its_own_separator() {
    for (fmt, lang, want) in
        [(Fmt::fixed_en(), UiLang::EN, "1 selected, "), (Fmt::fixed_it(), UiLang::IT, "1 selezionato, ")]
    {
        let f = Fakes::new();
        f.options.set(FilesOptions::default());
        let shared = f.shared(lang);
        *shared.fmt.borrow_mut() = Rc::new(fmt);
        f.enumr.queue(&wp(r"C:\made-up\work"), files_engine::preview::fixtures::documents());
        let tab = shared.new_tab();
        let s = FilesScreen::new(shared, 1, Location::Fs(wp(r"C:\made-up\work")), None, tab);
        let mut h = Harness::new(s, WIDE, 96, Tokens::oled()).lang(if lang == UiLang::IT {
            oled_ui::Lang::It
        } else {
            oled_ui::Lang::En
        });
        h.render();
        f.pump(&mut h, 1);
        h.render();
        h.key("Home").key("Down").key("Down").key("Down").key("Down");
        h.render();
        let dump = h.a11y_dump();
        assert!(dump.contains(want), "{want:?} is in the line: {dump}");
    }
}

#[test]
fn status_line_parts_never_collide() {
    use files_engine::ops_ui::{self, OpRow, OpState};
    use oled_trust::frame::files::{OpId, OpKind};
    use oled_ui::RectP;
    let sizes = |w: i32| SizeL { w, h: 400 };
    let mut seen_full = false;
    let mut seen_drop = false;
    for op in [false, true] {
        for w in (200..=900).step_by(20) {
            let f = Fakes::new();
            f.options.set(FilesOptions::default());
            let shared = f.shared(UiLang::EN);
            *shared.fmt.borrow_mut() = Rc::new(Fmt::fixed_en());
            for d in pc_drives() {
                shared.drives.borrow_mut().set(d);
            }
            f.enumr.queue(&wp(r"C:\made-up\work"), files_engine::preview::fixtures::documents());
            let tab = shared.new_tab();
            let s = FilesScreen::new(Rc::clone(&shared), 1, Location::Fs(wp(r"C:\made-up\work")), None, tab);
            let mut h = Harness::new(s, sizes(w), 96, Tokens::oled());
            h.render();
            f.pump(&mut h, 1);
            h.render();
            h.key("Home").key("Down").key("Down").key("Down").key("Down");
            if op {
                let mut r = OpRow::new(OpId(1), OpKind::DeletePermanent, 1);
                r.count = 2;
                r.state = OpState::Running;
                shared.ops.borrow_mut().insert(r);
                h.send(Box::new(Msg::Fwd(Fwd::Ops)));
            }
            h.render();
            let fs = h.screen();
            let p = fs.status().placed();
            let chip = ops_ui::flyout_of(fs).chip().map(|(r, _)| r);
            assert_eq!(chip.is_some(), op, "{w}");
            let shown: Vec<(&str, RectP)> =
                [("items", p.items), ("selection", p.selection), ("drive", p.drive), ("free", p.free)]
                    .into_iter()
                    .filter(|(_, r)| !r.is_empty())
                    .collect();
            let (x0, x1) = (16, w - 16);
            for (n, r) in &shown {
                assert!(r.l >= x0 && r.r <= x1 && r.l <= r.r, "{n} inside the line at {w}: {r:?}");
                if let Some(c) = chip {
                    assert!(r.r <= c.l || r.l >= c.r, "{n} clear of the chip at {w} (op {op}): {r:?} vs {c:?}");
                }
            }
            for pair in shown.windows(2) {
                assert!(pair[0].1.r <= pair[1].1.l, "{} before {} at {w} (op {op}): {pair:?}", pair[0].0, pair[1].0);
            }
            if !op && w == 900 {
                assert_eq!(shown.len(), 4, "all four parts fit: {shown:?}");
                seen_full = true;
            }
            if p.drive.is_empty() && !p.free.is_empty() {
                seen_drop = true;
            }
        }
    }
    assert!(seen_full && seen_drop, "the drive block goes before the free text");
}

fn entry_of<'a>(b: &'a sidebar::Built, label: &str) -> &'a NavEntry {
    maybe_entry(b, label).expect("it has extras")
}

fn maybe_entry<'a>(b: &'a sidebar::Built, label: &str) -> Option<&'a NavEntry> {
    let key = b.items.iter().find(|i| i.label == label).map(|i| i.key).expect("the entry");
    b.entries.iter().find(|(k, _)| *k == key).map(|(_, e)| e)
}

struct Api {
    slow_space: u8,
}

impl DriveApi for Api {
    fn present(&self) -> u32 {
        (1 << (b'C' - b'A')) | (1 << (b'Z' - b'A'))
    }
    fn kind(&self, l: u8) -> DriveKind {
        if l == b'Z' {
            DriveKind::Network
        } else {
            DriveKind::Fixed
        }
    }
    fn label(&self, l: u8) -> Option<String> {
        if l == b'Z' {
            std::thread::sleep(Duration::from_millis(600));
        }
        Some("Disk".into())
    }
    fn space(&self, l: u8) -> Option<(u64, u64)> {
        if l == self.slow_space {
            std::thread::sleep(Duration::from_millis(600));
        }
        Some((10, 100))
    }
}

#[test]
fn drive_timeout_shows_letter() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    let budget = Budget { local_ms: 150, net_label_ms: 100 };
    drives::scan_with(&shared, Arc::new(Api { slow_space: b'C' }), budget);
    let at_once: Vec<(u8, bool)> = shared.drives.borrow().all().iter().map(|d| (d.letter, d.free.is_some())).collect();
    assert_eq!(at_once, [(b'C', false), (b'Z', false)], "the letters are there at once, without a size");
    f.deliver();
    let got: Vec<DriveInfo> = f
        .posted
        .take()
        .into_iter()
        .filter_map(|m| match m {
            Msg::Job { done: JobDone::DriveFacts(d), .. } => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), 2);
    let c = got.iter().find(|d| d.letter == b'C').expect("C");
    assert_eq!((c.label.clone(), c.free, c.ready), (None, None, true), "no answer in 150 ms: the letter alone");
    let z = got.iter().find(|d| d.letter == b'Z').expect("Z");
    assert_eq!((z.label.clone(), z.free), (None, None), "a network label gives up after its budget");
    let lanes = f.bg.runs();
    assert_eq!(lanes.iter().filter(|(_, l)| *l == files_engine::bg::Lane::Network).count(), 1);
}

#[test]
fn fold_below_760() {
    let f = Fakes::new();
    let h = window_with(&f, FilesOptions::default(), SizeL { w: 700, h: 500 }, Location::Fs(wp(r"C:\made-up\work")));
    assert!(!sidebar::of(h.screen()).is_shown(), "folded below 760 px");
    assert_eq!(h.screen().rects().side.w(), 0);
    let f = Fakes::new();
    let h = window_with(&f, FilesOptions::default(), WIDE, Location::Fs(wp(r"C:\made-up\work")));
    assert!(sidebar::of(h.screen()).is_shown());
    assert_eq!(h.screen().rects().side.w(), 225, "the default width and the line");
    assert!(h.screen().rects().body.l > 224, "the body sits beside it");
}

#[test]
fn ctrl_b_toggles() {
    let f = Fakes::new();
    let mut h = window_with(&f, FilesOptions::default(), WIDE, Location::Fs(wp(r"C:\made-up\work")));
    h.key("Ctrl+B");
    h.render();
    assert!(!sidebar::of(h.screen()).is_shown());
    assert!(!f.options.modifications().last().expect("saved through the service").sidebar_visible);
    h.key("Ctrl+B");
    h.render();
    assert!(sidebar::of(h.screen()).is_shown());
    assert_eq!(f.options.modifications().len(), 2);
}

#[test]
fn width_is_saved_after_the_drag() {
    let f = Fakes::new();
    let mut h = window_with(&f, FilesOptions::default(), WIDE, Location::Fs(wp(r"C:\made-up\work")));
    h.drag(PointL { x: 224, y: 300 }, PointL { x: 300, y: 300 });
    h.render();
    let saved: Vec<u16> = f.options.modifications().iter().map(|o| o.sidebar_width).collect();
    assert_eq!(saved.len(), 1, "one write for the whole drag: {saved:?}");
    assert_eq!(saved[0], 300);
    h.double_click(PointL { x: 300, y: 300 });
    h.render();
    assert_eq!(f.options.modifications().last().map(|o| o.sidebar_width), Some(224), "a double click resets");
}

#[test]
fn current_row_follows_navigation() {
    let f = Fakes::new();
    let mut h = window_with(&f, opts_with_pins(&[r"C:\made-up\work"]), WIDE, Location::Fs(wp(r"C:\made-up\work\sub")));
    set_drives(&mut h, &pc_drives());
    let rows = sidebar::of(h.screen()).rows().to_vec();
    let pin = rows.iter().find(|r| r.kind == RowKind::Pin).expect("pin").key;
    let c = rows.iter().find(|r| r.kind == RowKind::Drive(b'C')).expect("C").key;
    let home = rows.iter().find(|r| r.kind == RowKind::Home).expect("Home").key;
    assert_eq!(sidebar::current_key(&rows, &location(&h)), None, "a folder inside the pin has no entry of its own");
    assert_eq!(
        sidebar::current_key(&rows, &Location::Fs(wp(r"c:\MADE-UP\work"))),
        Some(pin),
        "the same path, any case"
    );
    assert_eq!(sidebar::current_key(&rows, &Location::Fs(wp(r"C:\"))), Some(c), "a drive's root is the drive's entry");
    assert_eq!(sidebar::current_key(&rows, &Location::Fs(wp(r"C:\elsewhere"))), None);
    assert_eq!(sidebar::current_key(&rows, &Location::Home), Some(home));
    // A click on a row goes there.
    let i = row_at(&h, |r| r.kind == RowKind::Drive(b'D'));
    h.click(row_pt(&h, i, 60, 0));
    assert_eq!(location(&h), Location::Fs(wp(r"D:\")));
}

#[test]
fn every_row_named() {
    let f = Fakes::new();
    let mut h = window_with(&f, opts_with_pins(&[r"C:\made-up\work"]), WIDE, Location::Fs(wp(r"C:\made-up\work")));
    set_drives(&mut h, &pc_drives());
    h.assert_named();
    let dump = h.a11y_dump();
    for want in ["System (C:)", "Data (D:)", "work", "Recycle Bin"] {
        assert!(dump.contains(want), "{want} is in the tree of names");
    }
}

#[test]
fn tree_expand_lists_dirs_and_collapse_cancels() {
    let root = common::temp::TempRoot::new("side-tree");
    for d in ["b-dir", "a2", "a10", "a-dir"] {
        root.dir(d);
    }
    root.file("note.txt", b"x");
    let path = root.path().to_string_lossy().into_owned();
    let f = Fakes::new();
    let mut h = window_with(&f, opts_with_pins(&[&path]), WIDE, Location::Fs(wp(&path)));
    f.pump(&mut h, 1);
    h.render();
    let i = row_at(&h, |r| r.kind == RowKind::Pin);
    // Expand: one job, then the folders as rows one level deeper, in natural order, files left out.
    h.click(row_pt(&h, i, 6, 0));
    assert_eq!(f.bg.queued(), 1, "one enumeration");
    f.pump(&mut h, 1);
    h.render();
    let names: Vec<String> = sidebar::of(h.screen()).rows()[i + 1..i + 5]
        .iter()
        .map(|r| {
            r.path.as_ref().map(|p| p.file_name().map(String::from_utf16_lossy).unwrap_or_default()).unwrap_or_default()
        })
        .collect();
    assert!(names.iter().position(|n| n == "a2") < names.iter().position(|n| n == "a10"), "{names:?}");
    assert_eq!(names.len(), 4);
    assert!(sidebar::of(h.screen()).rows()[i + 1..i + 5].iter().all(|r| r.kind == RowKind::Dir && r.depth == 1));
    assert!(!sidebar::of(h.screen())
        .rows()
        .iter()
        .any(|r| r.path.as_ref().is_some_and(|p| p.to_string_lossy().ends_with("note.txt"))));
    // Collapse drops them.
    h.click(row_pt(&h, i, 6, 0));
    h.render();
    assert!(sidebar::of(h.screen()).rows().iter().all(|r| r.kind != RowKind::Dir));
    // Expand and collapse before the job runs: its answer never comes.
    h.click(row_pt(&h, i, 6, 0));
    assert_eq!(f.bg.queued(), 1);
    h.click(row_pt(&h, i, 6, 0));
    f.pump(&mut h, 1);
    h.render();
    assert!(sidebar::of(h.screen()).rows().iter().all(|r| r.kind != RowKind::Dir), "a cancelled job brings nothing");
}

#[test]
fn ctrl_shift_e_expands_to_current() {
    let root = common::temp::TempRoot::new("side-walk");
    root.dir(r"one\two\three");
    root.dir("zzz");
    let target = root.path().join("one").join("two");
    let path = target.to_string_lossy().into_owned();
    let letter = path.as_bytes()[0].to_ascii_uppercase();
    let f = Fakes::new();
    let opts = FilesOptions { hidden_items: true, ..FilesOptions::default() };
    let mut h = window_with(&f, opts, WIDE, Location::Fs(wp(&path)));
    set_drives(&mut h, &[drive(letter, None, DriveKind::Fixed, Some(GB), Some(10 * GB), true)]);
    h.key("Ctrl+Shift+E");
    for _ in 0..40 {
        f.pump(&mut h, 1);
        h.render();
    }
    let rows = sidebar::of(h.screen()).rows().to_vec();
    let wanted = path.to_lowercase();
    let current = sidebar::current_key(&rows, &location(&h)).expect("a current row");
    let cur = rows.iter().find(|r| r.key == current).expect("row");
    assert_eq!(
        cur.path.as_ref().map(|p| p.to_string_lossy().to_lowercase()),
        Some(wanted),
        "the row of the folder itself is in the tree"
    );
    assert_eq!(cur.kind, RowKind::Dir);
}

// ---- F4.8 -----------------------------------------------------------------------------------------------------

fn pins_reply(shared: &Shared, f: &Fakes, req: ReqId, lists: &[&[&str]]) {
    for l in lists {
        f.shell.reply(ShellReply::Evt(ShellEvt::Pins { req, pins: l.iter().map(|p| wp(p)).collect() }));
    }
    f.shell.reply(ShellReply::Evt(ShellEvt::ReqDone { req }));
    f.deliver();
    let _ = open::drain_shell(shared);
}

fn last_pins_req(f: &Fakes) -> ReqId {
    f.shell
        .requests()
        .iter()
        .rev()
        .find_map(|r| match r {
            ShellReq::QuickAccessPins { req } => Some(*req),
            _ => None,
        })
        .expect("a QuickAccessPins request went out")
}

#[test]
fn first_run_imports_once() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    assert!(pins::import_if_due_with(&shared, true), "the first run asks");
    assert!(!pins::import_if_due_with(&shared, true), "one request at a time");
    let req = last_pins_req(&f);
    assert_eq!(shared.req_owner.borrow().get(&req), Some(&ReqOwner::Pins));
    pins_reply(&shared, &f, req, &[&[r"C:\made-up\a", r"C:\made-up\b"], &[r"C:\made-up\A", r"C:\made-up\c"]]);
    let saved = f.options.modifications().last().cloned().expect("saved through the service");
    assert_eq!(saved.pins, [r"C:\made-up\a", r"C:\made-up\b", r"C:\made-up\c"], "order kept, duplicates dropped");
    assert!(saved.pins_imported);
    assert_eq!(pins::paths(&shared).len(), 3);
    assert!(!pins::import_if_due_with(&shared, true), "never again once imported");
    assert_eq!(f.shell.requests().iter().filter(|r| matches!(r, ShellReq::QuickAccessPins { .. })).count(), 1);
}

#[test]
fn import_is_cut_at_64() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    assert!(pins::import_if_due_with(&shared, true));
    let req = last_pins_req(&f);
    let many: Vec<String> = (0..80).map(|i| format!(r"C:\made-up\p{i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    pins_reply(&shared, &f, req, &[&refs]);
    assert_eq!(pins::paths(&shared).len(), pins::MAX_PINS);
}

#[test]
fn no_import_while_not_ok() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    if pins::PINS_IMPORT_OK {
        // The FS-2 record passed: this test is about the constant as it is while false.
        return;
    }
    pins::import_if_due(&shared);
    assert!(f.shell.requests().is_empty(), "no request while the FS-2 record has not passed");
    assert!(!pins::reimport(&shared));
    assert!(!pins::reimport_enabled(), "Re-import is disabled with its note");
    assert!(f.shell.requests().is_empty());
    assert!(!shared.opts.borrow().pins_imported);
}

#[test]
fn failed_import_changes_nothing() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    assert!(pins::import_if_due_with(&shared, true));
    let req = last_pins_req(&f);
    f.shell.reply(ShellReply::Evt(ShellEvt::Failed { req, hr: -1 }));
    f.deliver();
    let _ = open::drain_shell(&shared);
    assert!(!shared.opts.borrow().pins_imported, "asked again next time");
    assert!(pins::import_if_due_with(&shared, true), "and nothing is stuck");
    let req = last_pins_req(&f);
    f.shell.reply(ShellReply::Evt(ShellEvt::Failed { req, hr: -1 }));
    f.deliver();
    let _ = open::drain_shell(&shared);
}

#[test]
fn pin_and_unpin_edit_our_list() {
    let f = Fakes::new();
    let shared = f.shared(UiLang::EN);
    let a = wp(r"C:\made-up\a");
    assert!(pins::add(&shared, &a));
    assert!(!pins::add(&shared, &wp(r"c:\MADE-UP\a")), "already there, whatever the case");
    assert!(pins::contains(&shared, &a));
    assert!(pins::add(&shared, &wp(r"C:\made-up\b")));
    assert_eq!(
        f.options.modifications().last().map(|o| o.pins.clone()),
        Some(vec![r"C:\made-up\a".to_string(), r"C:\made-up\b".to_string()])
    );
    assert!(pins::remove(&shared, &a));
    assert!(!pins::remove(&shared, &a), "not there any more");
    assert_eq!(pins::paths(&shared), [wp(r"C:\made-up\b")]);
    assert!(f.shell.requests().is_empty(), "nothing is asked of, or written to, Explorer");
    for i in 0..pins::MAX_PINS {
        pins::add(&shared, &wp(&format!(r"C:\made-up\q{i}")));
    }
    assert_eq!(pins::paths(&shared).len(), pins::MAX_PINS);
    assert!(!pins::add(&shared, &wp(r"C:\made-up\over")), "the list is full");
}

#[test]
fn reimport_replaces() {
    let f = Fakes::new();
    f.options.set(opts_with_pins(&[r"C:\made-up\old"]));
    let shared = f.shared(UiLang::EN);
    assert!(pins::reimport_with(&shared, true));
    let req = last_pins_req(&f);
    pins_reply(&shared, &f, req, &[&[r"C:\made-up\new1", r"C:\made-up\new2"]]);
    assert_eq!(pins::paths(&shared), [wp(r"C:\made-up\new1"), wp(r"C:\made-up\new2")]);
    assert!(shared.opts.borrow().pins_imported);
}

#[cfg(debug_assertions)]
#[test]
fn host_serves_pins() {
    use files_engine::testclient::shell::Direct;
    let root = common::temp::TempRoot::new("host-pins");
    let h = common::hooks(&root);
    let mut env: Vec<(String, String)> = h.env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    env.push(("FILES_TEST_PINS".into(), r"C:\made-up\a|D:\made-up\b".into()));
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (mut d, _) = Direct::ready(&common::files_exe(), &pairs, Duration::from_secs(10)).expect("Hello and Ready");
    d.send(&ShellReq::QuickAccessPins { req: ReqId(5) }).expect("sent");
    let got = d
        .until(Duration::from_secs(20), |e| matches!(e, ShellEvt::ReqDone { .. } | ShellEvt::Failed { .. }))
        .expect("the host answers");
    let pins: Vec<WidePath> = got
        .iter()
        .flat_map(|e| if let ShellEvt::Pins { req: ReqId(5), pins } = e { pins.clone() } else { Vec::new() })
        .collect();
    assert_eq!(pins, [wp(r"C:\made-up\a"), wp(r"D:\made-up\b")]);
    assert_eq!(got.last(), Some(&ShellEvt::ReqDone { req: ReqId(5) }));
}

// ---- F4.10 ----------------------------------------------------------------------------------------------------

fn home_window(f: &Fakes, pins: &[&str]) -> Harness<FilesScreen> {
    let mut h = window_with(f, opts_with_pins(pins), WIDE, Location::Home);
    set_drives(&mut h, &pc_drives());
    h
}

#[test]
fn home_sections_and_nodes() {
    let f = Fakes::new();
    let h = home_window(&f, &[r"C:\made-up\work", r"D:\made-up\media"]);
    let page = home::of(h.screen());
    assert_eq!(page.sections(), [0, 1, 3], "pinned, drives, the hand-offs (no network places)");
    let labels: Vec<&str> = page.items().iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        ["work", "media", "System (C:)", "Data (D:)", "Recycle Bin \u{2197}", "Phones and other devices \u{2197}"]
    );
    h.assert_named();
    let dump = h.a11y_dump();
    assert!(dump.contains("System (C:)") && dump.contains("work"));
}

#[test]
fn empty_pins_section_hidden() {
    let f = Fakes::new();
    let h = home_window(&f, &[]);
    assert!(!home::of(h.screen()).sections().contains(&0));
    let f = Fakes::new();
    let h = home_window(&f, &[r"C:\made-up\work"]);
    assert!(home::of(h.screen()).sections().contains(&0));
}

#[test]
fn capacity_bar_attention_above_90() {
    assert!(!home::bar_attention(90) && home::bar_attention(91));
    let f = Fakes::new();
    let mut h = home_window(&f, &[]);
    set_drives(&mut h, &[drive(b'E', Some("Full"), DriveKind::Fixed, Some(5 * GB), Some(100 * GB), true)]);
    let used: Vec<Option<u64>> = home::of(h.screen()).items().iter().map(|i| i.used_pct).collect();
    assert!(used.contains(&Some(95)) && used.contains(&Some(58)), "{used:?}");
    let _ = h.render();
}

#[test]
fn arrows_rove_and_enter_opens() {
    let f = Fakes::new();
    let mut h = home_window(&f, &[r"C:\made-up\work", r"D:\made-up\media"]);
    let on_home = |h: &Harness<FilesScreen>| h.focused().is_some_and(|n| n.owner() == WidgetId(70));
    for _ in 0..30 {
        if on_home(&h) {
            break;
        }
        h.key("Tab");
    }
    assert!(on_home(&h), "Tab reaches the page");
    let first = h.focused().expect("focus");
    h.key("Tab");
    let next_section = h.focused().expect("focus");
    assert_eq!(next_section.slot(), first.slot() + 2, "one Tab stop per section: Tab lands on the first Drives row");
    h.key("Shift+Tab");
    assert_eq!(h.focused().expect("focus").slot(), first.slot(), "Shift+Tab goes back");
    h.key("Right");
    let second = h.focused().expect("focus");
    assert_eq!(second.slot(), first.slot() + 1, "the arrow roves to the next tile");
    h.key("Enter");
    assert_eq!(location(&h), Location::Fs(wp(r"D:\made-up\media")));
}

#[test]
fn home_steps_stay_inside_their_section() {
    let f = Fakes::new();
    let h = home_window(&f, &[r"C:\made-up\work", r"D:\made-up\media"]);
    let items = home::of(h.screen()).items();
    let (a, b) = (0usize, 1usize);
    assert_eq!(home::step(items, a, oled_ui::Key::RIGHT, 4), Some(b));
    assert_eq!(home::step(items, b, oled_ui::Key::RIGHT, 4), None, "the last tile of the section");
    assert_eq!(home::step(items, 2, oled_ui::Key::UP, 4), None, "the first row of the drives");
    assert_eq!(home::step(items, 2, oled_ui::Key::DOWN, 4), Some(3));
}

#[test]
fn trailing_pin_unpins_and_the_entry_still_opens() {
    let f = Fakes::new();
    let mut h = window_with(&f, opts_with_pins(&[r"C:\made-up\work", r"D:\made-up\media"]), WIDE, Location::Home);
    let shared = shared_of(&h);
    h.render();
    let rows = sidebar::of(h.screen()).rows().to_vec();
    let work = rows.iter().find(|r| r.kind == RowKind::Pin).expect("a pin").clone();
    let pin = sidebar::of(h.screen()).pin_rect(work.key).expect("a pinned folder has its trailing pin");
    let entry = sidebar::of(h.screen()).entry_rect(work.key).expect("shown");
    assert!(pin.r <= entry.r && pin.l > entry.l + entry.w() / 2, "at the right end of the entry");
    h.click(PointL { x: (pin.l + pin.r) / 2, y: (pin.t + pin.b) / 2 });
    h.render();
    assert_eq!(pins::paths(&shared).len(), 1, "one click unpins");
    assert_eq!(pins::paths(&shared)[0], wp(r"D:\made-up\media"));
    assert_eq!(location(&h), Location::Home, "the click did not open the folder");
    // The entry's own area opens the folder.
    let left = sidebar::of(h.screen()).rows().iter().position(|r| r.kind == RowKind::Pin).expect("the other pin");
    h.click(row_pt(&h, left, 60, 0));
    assert_eq!(location(&h), Location::Fs(wp(r"D:\made-up\media")));
}

#[test]
fn keyboard_walks_the_entries_in_order_and_skips_labels() {
    let f = Fakes::new();
    let mut h = window_with(&f, opts_with_pins(&[r"C:\made-up\work"]), WIDE, Location::Home);
    set_drives(&mut h, &pc_drives());
    let rows = sidebar::of(h.screen()).rows().to_vec();
    let home = rows.iter().position(|r| r.kind == RowKind::Home).expect("Home");
    h.click(row_pt(&h, home, 60, 0));
    h.render();
    let slot_row = |h: &Harness<FilesScreen>| {
        let n = h.focused().expect("the focus is in the sidebar");
        let sb = sidebar::of(h.screen());
        sb.rows().get(sb.first_row() + n.slot() as usize - 1).map(|r| r.kind)
    };
    let mut seen = vec![slot_row(&h)];
    for _ in 0..6 {
        h.key("Down");
        h.render();
        seen.push(slot_row(&h));
    }
    let want: Vec<Option<RowKind>> =
        [RowKind::Home, RowKind::Pin, RowKind::Drive(b'C'), RowKind::Drive(b'D'), RowKind::NetHand, RowKind::Recycle]
            .into_iter()
            .map(Some)
            .collect();
    assert_eq!(&seen[..want.len()], &want[..], "Home, the pin, the drives, then the two hand-offs; labels are skipped");
    assert_eq!(seen[want.len()], Some(RowKind::Recycle), "the last entry stays");
}
