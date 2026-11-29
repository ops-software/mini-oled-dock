//! The sidebar (P3-files-app 2.2; FD-SIDE, F4.9): the pinned folders, This PC with its drives, the network places and
//! the folder tree, with the SplitView that sizes it. Everything it shows is read from Shared (pins, drives, session) and
//! from what its own jobs bring back (the tree's folders, whether a pinned folder still exists); nothing blocks.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::MetadataExt;

use crate::drives::{DriveInfo, DriveKind};
use crate::format::Fmt;
use crate::handoff::{self, Target};
use crate::icons::{self, ArtBook};
use crate::keys::Cmd;
use crate::knownfolders::{KnownFolders, KnownName};
use crate::listing::natural::natural_cmp;
use crate::listing::{CancelToken, WidePath};
use crate::msg::JobDone;
use crate::pins;
use crate::status::{self, Notice};
use crate::tr::{k, t, tf};
use crate::window::{self, FilesScreen, Shared};
use oled_trust::frame::files::Location;
use oled_ui::art::Art;
use oled_ui::node::Text;
use oled_ui::widgets::sidebar::{
    DriveLine, NavAction, NavEntry, NavLook, NavOut, DRIVE_H, ENTRIES_STYLE, ENTRY_H, SECTION_H,
};
use oled_ui::widgets::{SidebarItem, SidebarList, SidebarOut, SplitOut, SplitView};
use oled_ui::{
    Anchor, CommandId, Event, EventCx, Glyph, Key, LayoutCx, MenuItem, MouseButton, PaintCx, PointP, RectP, Reply,
    WheelDelta, Widget, WidgetId,
};
use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS};

/// The SplitView's range and default, logical px.
pub const WIDTH_MIN: i32 = 160;
pub const WIDTH_MAX: i32 = 400;
pub const WIDTH_DEFAULT: i32 = 224;
/// Below this window width (logical px) the sidebar folds away.
pub const FOLD_BELOW: i32 = 760;
/// A tree level lists at most this many folders.
pub const MAX_CHILDREN: usize = 2_048;
/// Recent network places are shown for this many days.
pub const NETWORK_DAYS: i64 = 30;
/// Recent network places kept.
const NETWORK_KEPT: usize = 16;
/// Rows scrolled by one wheel notch.
const WHEEL_ROWS: f32 = 3.0;

const ID_LIST: WidgetId = WidgetId(60);
const ID_SPLIT: WidgetId = WidgetId(61);
/// An entry's height (the kit's), logical px.
const ROW_H: i32 = ENTRY_H;
/// The list's padding above and below the entries.
const PAD_Y: i32 = 6;

/// The ids of the sidebar's own menu (picked through menu::on_pick, which hands them to on_pick below).
const CMD_OPEN: u32 = 0x5001;
const CMD_OPEN_TAB: u32 = 0x5002;
const CMD_PIN: u32 = 0x5003;
const CMD_UNPIN: u32 = 0x5004;
const CMD_REIMPORT: u32 = 0x5005;

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Section,
    /// "Home".
    Home,
    /// A known folder of the current user (a fixed entry of Quick access).
    Known,
    Pin,
    Drive(u8),
    /// A UNC root of the recent places.
    Net,
    /// "Network ↗".
    NetHand,
    /// "Recycle Bin ↗".
    Recycle,
    /// A folder of the tree.
    Dir,
}

/// One row of the list as the model knows it (the SidebarItem is its drawing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: u64,
    pub kind: RowKind,
    pub depth: u16,
    pub path: Option<WidePath>,
    pub disabled: bool,
    /// The entry's height, logical px (a section label, a drive with its capacity bar, an entry).
    pub h: i32,
}

/// What the list shows of an entry: its key, whether it is a section label, and whether it draws art or a glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub key: u64,
    pub section: bool,
    pub art: bool,
    pub glyph: bool,
}

impl Shown {
    fn of(it: &SidebarItem) -> Shown {
        Shown { key: it.key, section: it.section, art: it.icon.is_some(), glyph: it.glyph.is_some() }
    }
}

/// Everything build() reads.
pub struct Inputs<'a> {
    pub lang: oled_ui::UiLang,
    pub fmt: &'a Fmt,
    pub like_explorer: bool,
    pub pins: &'a [WidePath],
    /// Pins known not to exist (same_key).
    pub missing: &'a HashSet<String>,
    pub drives: &'a [DriveInfo],
    pub network: &'a [WidePath],
    pub expanded: &'a HashSet<u64>,
    pub children: &'a HashMap<u64, Vec<Box<str>>>,
    /// The row whose folders are being listed.
    pub busy: Option<u64>,
    /// The window's art, and the known folders whose art a folder draws (by path).
    pub art: &'a ArtBook,
    pub known: &'a KnownFolders,
}

pub struct Built {
    pub items: Vec<SidebarItem>,
    pub rows: Vec<Row>,
    /// What the kit's entries have beyond an item: the pin, the drive's capacity line, the hand-off arrow.
    pub entries: Vec<(u64, NavEntry)>,
}

/// A stable key: FNV-1a of the parent, the kind and the lower-cased text.
pub fn key_of(parent: u64, tag: &str, text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in parent.to_le_bytes().iter().chain(tag.as_bytes()).chain(&[0]).chain(text.to_lowercase().as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// "<label> (<letter>:)", the letter alone when the drive has no label.
pub fn drive_title(d: &DriveInfo, lang: oled_ui::UiLang) -> String {
    let letter = (d.letter as char).to_string();
    match d.label.as_deref() {
        Some(label) => tf(k::FILES_SIDE_DRIVE, lang, &[("label", label), ("letter", &letter)]).into_owned(),
        None => format!("{letter}:"),
    }
}

/// The drive's root.
pub fn drive_root(letter: u8) -> Option<WidePath> {
    WidePath::parse(&format!("{}:\\", letter.to_ascii_uppercase() as char)).ok()
}

/// A folder's name for a row: its last component, else the whole path (a root).
pub fn place_name(p: &WidePath) -> String {
    p.file_name().map(String::from_utf16_lossy).unwrap_or_else(|| p.to_string_lossy())
}

/// True under 10 % free.
pub fn low_space(d: &DriveInfo) -> bool {
    matches!((d.free, d.total), (Some(f), Some(t)) if t > 0 && f.saturating_mul(10) < t)
}

/// How full a drive is, 0.0 to 1.0; None when its size is not known.
pub fn used_fraction(d: &DriveInfo) -> Option<f32> {
    let (free, total) = (d.free?, d.total.filter(|t| *t > 0)?);
    Some((total.saturating_sub(free) as f64 / total as f64) as f32)
}

fn item(key: u64, label: String, glyph: Option<Glyph>, depth: u16) -> SidebarItem {
    SidebarItem {
        key,
        label: Text::Owned(label),
        glyph,
        icon: None,
        depth,
        expandable: false,
        expanded: false,
        section: false,
        trailing: None,
        disabled: false,
        busy: false,
    }
}

/// The item drawing `art` (from the window's book, at the entries' size) instead of a glyph.
fn with_art(mut it: SidebarItem, inp: &Inputs, art: Art) -> SidebarItem {
    it.glyph = None;
    it.icon = Some(inp.art.shared(art, inp.art.key().small));
    it
}

/// The art of a folder entry at `p`: a drive root by its kind, a known folder by its path, else the folder.
fn folder_art(inp: &Inputs, p: &WidePath) -> Art {
    icons::place_art(p, inp.known, inp.drives)
}

fn section(tag: &str, label: Text) -> (SidebarItem, Row) {
    let key = key_of(0, "sec", tag);
    let mut it = item(key, label.into_owned(), None, 0);
    it.section = true;
    (it, Row { key, kind: RowKind::Section, depth: 0, path: None, disabled: false, h: SECTION_H })
}

/// The fixed entries of Quick access, in their order.
const KNOWN_FIXED: [KnownName; 6] = [
    KnownName::Desktop,
    KnownName::Downloads,
    KnownName::Documents,
    KnownName::Pictures,
    KnownName::Music,
    KnownName::Videos,
];

/// The label of a known folder's entry.
fn known_label(n: KnownName) -> oled_sys::i18n::S {
    match n {
        KnownName::Desktop => k::FILES_SIDE_KNOWN_DESKTOP,
        KnownName::Downloads => k::FILES_SIDE_KNOWN_DOWNLOADS,
        KnownName::Documents => k::FILES_SIDE_KNOWN_DOCUMENTS,
        KnownName::Pictures => k::FILES_SIDE_KNOWN_PICTURES,
        KnownName::Music => k::FILES_SIDE_KNOWN_MUSIC,
        KnownName::Videos | KnownName::Profile => k::FILES_SIDE_KNOWN_VIDEOS,
    }
}

/// The known folders of Quick access that are there: found by path, never by name, and left out when a check found
/// the folder missing.
pub fn known_shown<'a>(known: &'a KnownFolders, missing: &HashSet<String>) -> Vec<(KnownName, &'a WidePath)> {
    KNOWN_FIXED
        .iter()
        .filter_map(|n| known.list().iter().find(|(k, _)| k == n).map(|(k, p)| (*k, p)))
        .filter(|(_, p)| !missing.contains(&pins::same_key(&p.to_string_lossy())))
        .collect()
}

/// A row of an entry's own height.
fn plain_row(key: u64, kind: RowKind, depth: u16, path: Option<WidePath>, disabled: bool) -> Row {
    Row { key, kind, depth, path, disabled, h: ROW_H }
}

/// The rows of the sidebar: Home, Quick access (the known folders, then the pinned ones), This PC with its drives, the
/// network places and the two hand-offs, then the open tree levels. Pure.
pub fn build(inp: &Inputs) -> Built {
    let mut out = Built { items: Vec::new(), rows: Vec::new(), entries: Vec::new() };
    let push = |o: &mut Built, (i, r): (SidebarItem, Row)| {
        o.items.push(i);
        o.rows.push(r);
    };
    let home = key_of(0, "home", "");
    let it = with_art(item(home, t(k::FILES_SIDE_HOME, inp.lang).into_owned(), None, 0), inp, Art::Home);
    push(&mut out, (it, plain_row(home, RowKind::Home, 0, None, false)));
    let known = known_shown(inp.known, inp.missing);
    // A pin that is one of the fixed folders is not listed twice.
    let pinned: Vec<&WidePath> =
        inp.pins.iter().filter(|p| !matches!(inp.known.name_of(p), Some(n) if KNOWN_FIXED.contains(&n))).collect();
    if !known.is_empty() || !pinned.is_empty() {
        push(&mut out, section("pinned", t(k::FILES_SIDE_PINNED, inp.lang)));
    }
    for (n, p) in known {
        let key = key_of(0, "known", n.key());
        let mut it = with_art(item(key, t(known_label(n), inp.lang).into_owned(), None, 0), inp, folder_art(inp, p));
        it.expandable = true;
        tree_state(&mut it, inp, key);
        push(&mut out, (it, plain_row(key, RowKind::Known, 0, Some(p.clone()), false)));
        children(&mut out, inp, key, p, 1);
    }
    for p in pinned {
        let key = key_of(0, "pin", &p.to_string_lossy());
        let gone = inp.missing.contains(&pins::same_key(&p.to_string_lossy()));
        let mut it = with_art(item(key, place_name(p), None, 0), inp, folder_art(inp, p));
        (it.disabled, it.expandable) = (gone, !gone);
        tree_state(&mut it, inp, key);
        push(&mut out, (it, plain_row(key, RowKind::Pin, 0, Some(p.clone()), gone)));
        if !gone {
            let tip = t(k::FILES_SIDE_UNPIN_TIP, inp.lang);
            out.entries.push((key, NavEntry { action: Some((NavAction::Pin, tip)), ..NavEntry::default() }));
            children(&mut out, inp, key, p, 1);
        }
    }
    push(&mut out, section("this_pc", t(k::FILES_SIDE_THIS_PC, inp.lang)));
    let drive_rows = |o: &mut Built, d: &DriveInfo| {
        let key = key_of(0, "drive", &(d.letter as char).to_string());
        let art = icons::drive_art(d.kind, d.letter, inp.known.system_drive());
        let mut it = with_art(item(key, drive_title(d, inp.lang), None, 0), inp, art);
        it.disabled = !d.ready;
        it.expandable = d.ready;
        let local = d.kind != DriveKind::Network;
        let mut h = ROW_H;
        if !d.ready {
            let note = t(k::FILES_SIDE_NOT_READY, inp.lang);
            let drive = local.then_some(DriveLine { free: Text::Borrowed(""), used: 0.0 });
            h = if local { DRIVE_H } else { ROW_H };
            o.entries.push((key, NavEntry { drive, not_ready: Some(note), ..NavEntry::default() }));
        } else if let (true, Some(used), Some(free)) = (local, used_fraction(d), d.free) {
            let text = tf(k::FILES_STATUS_FREE, inp.lang, &[("size", &inp.fmt.size(free, inp.like_explorer))]);
            let drive = Some(DriveLine { free: Text::Owned(text.into_owned()), used });
            h = DRIVE_H;
            o.entries.push((key, NavEntry { drive, ..NavEntry::default() }));
        }
        tree_state(&mut it, inp, key);
        let path = drive_root(d.letter);
        let row = Row { key, kind: RowKind::Drive(d.letter), depth: 0, path: path.clone(), disabled: !d.ready, h };
        o.items.push(it);
        o.rows.push(row);
        if let (true, Some(p)) = (d.ready, path) {
            children(o, inp, key, &p, 1);
        }
    };
    for d in inp.drives.iter().filter(|d| d.kind != DriveKind::Network) {
        drive_rows(&mut out, d);
    }
    push(&mut out, section("network", t(k::FILES_SIDE_NETWORK, inp.lang)));
    for d in inp.drives.iter().filter(|d| d.kind == DriveKind::Network) {
        drive_rows(&mut out, d);
    }
    for p in inp.network {
        let key = key_of(0, "net", &p.to_string_lossy());
        let mut it = with_art(item(key, p.to_string_lossy(), None, 0), inp, Art::DriveNetwork);
        it.expandable = true;
        tree_state(&mut it, inp, key);
        push(&mut out, (it, plain_row(key, RowKind::Net, 0, Some(p.clone()), false)));
        children(&mut out, inp, key, p, 1);
    }
    let hand = |o: &mut Built, tag: &str, label: Text, kind: RowKind| {
        let key = key_of(0, tag, "");
        let it = item(key, label.into_owned(), None, 0);
        // "Network" hands off to File Explorer: a line glyph; the Recycle Bin draws its art. Both end in the arrow.
        let it = match kind {
            RowKind::Recycle => with_art(it, inp, Art::RecycleBin),
            _ => SidebarItem { glyph: Some(Glyph::LineGlobe), ..it },
        };
        let tip = t(k::FILES_SIDE_HANDOFF_TIP, inp.lang);
        o.entries.push((key, NavEntry { action: Some((NavAction::External, tip)), ..NavEntry::default() }));
        o.items.push(it);
        o.rows.push(plain_row(key, kind, 0, None, false));
    };
    hand(&mut out, "nethand", t(k::FILES_SIDE_NETWORK_HAND, inp.lang), RowKind::NetHand);
    hand(&mut out, "recycle", t(k::FILES_SIDE_RECYCLE_HAND, inp.lang), RowKind::Recycle);
    out
}

fn tree_state(it: &mut SidebarItem, inp: &Inputs, key: u64) {
    it.expanded = it.expandable && inp.expanded.contains(&key);
    it.busy = inp.busy == Some(key);
}

/// The loaded folders of an expanded row, then theirs.
fn children(out: &mut Built, inp: &Inputs, parent: u64, path: &WidePath, depth: u16) {
    if !inp.expanded.contains(&parent) {
        return;
    }
    let Some(names) = inp.children.get(&parent) else { return };
    for n in names {
        let Ok(p) = path.join(&n.encode_utf16().collect::<Vec<u16>>()) else { continue };
        let key = key_of(parent, "dir", n);
        let mut it = with_art(item(key, n.to_string(), None, depth), inp, folder_art(inp, &p));
        it.expandable = true;
        tree_state(&mut it, inp, key);
        out.items.push(it);
        out.rows.push(plain_row(key, RowKind::Dir, depth, Some(p.clone()), false));
        children(out, inp, key, &p, depth + 1);
    }
}

/// F6 into the sidebar: the focus goes to the current row, else to the first row that takes it.
pub fn focus(s: &mut FilesScreen, cx: &mut EventCx) {
    let sb = &s.side;
    let loc = s.tabs.active().nav.location();
    let at = current_key(&sb.rows, loc)
        .and_then(|k| sb.rows.iter().position(|r| r.key == k))
        .filter(|i| !sb.rows[*i].disabled)
        .or_else(|| sb.rows.iter().position(|r| r.kind != RowKind::Section && !r.disabled));
    if let Some(slot) = at.and_then(|i| i.checked_sub(sb.first)).filter(|i| *i < sb.fit) {
        cx.set_focus(oled_ui::NodeId::new(ID_LIST, slot as u32 + 1));
    }
}

/// The key of the entry whose folder is the open one (the same path, compared without case), or Home's on the Home
/// page. A folder with no entry of its own has no current entry.
pub fn current_key(rows: &[Row], at: &Location) -> Option<u64> {
    match at {
        Location::Home => rows.iter().find(|r| r.kind == RowKind::Home).map(|r| r.key),
        Location::Fs(p) => {
            let loc = pins::same_key(&p.to_string_lossy());
            rows.iter()
                .find(|r| r.path.as_ref().is_some_and(|rp| pins::same_key(&rp.to_string_lossy()) == loc))
                .map(|r| r.key)
        }
        _ => None,
    }
}

/// How many entries from `first` fit in `avail` physical px, at least one.
fn fit_from(heights: &[i32], first: usize, avail: i32) -> usize {
    let mut used = 0;
    let n = heights.iter().skip(first).take_while(|h| {
        used += **h;
        used <= avail
    });
    n.count().max(1)
}

/// The first entry from which everything after it fits in `avail` physical px.
fn last_first(heights: &[i32], avail: i32) -> usize {
    let (mut first, mut used) = (heights.len(), 0);
    while first > 0 && used + heights[first - 1] <= avail {
        first -= 1;
        used += heights[first];
    }
    first.min(heights.len().saturating_sub(1))
}

/// The tree level's request in flight.
struct Job {
    req: u64,
    key: u64,
    cancel: CancelToken,
}

/// The sidebar state of a window (tests and the other regions read it).
pub fn of(s: &FilesScreen) -> &Sidebar {
    &s.side
}

pub struct Sidebar {
    split: SplitView,
    list: SidebarList,
    rows: Vec<Row>,
    /// The first row shown, and how many fit (the list has no scroll of its own).
    first: usize,
    fit: usize,
    pane: RectP,
    shown: bool,
    expanded: HashSet<u64>,
    children: HashMap<u64, Vec<Box<str>>>,
    job: Option<Job>,
    queue: VecDeque<(u64, WidePath)>,
    /// Pins: same_key -> exists; the requests of the checks in flight.
    checked: HashMap<String, bool>,
    checks: HashMap<u64, String>,
    /// A width dragged and not saved yet.
    pending_width: Option<i32>,
    menu_key: Option<u64>,
    walk: Option<WidePath>,
    scrolled_to: Option<u64>,
    /// The drive letters present and the pins (same keys) at the last bump: a missing pin is asked again only when
    /// either changed.
    seen: Option<(u32, Vec<String>)>,
    /// The entries the list shows, as the last layout gave them (tests read their icons).
    shown_items: Vec<Shown>,
}

impl std::fmt::Debug for Sidebar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sidebar")
    }
}

impl Default for Sidebar {
    fn default() -> Sidebar {
        Sidebar::new()
    }
}

fn new_list() -> SidebarList {
    SidebarList::new(ID_LIST, ENTRIES_STYLE).with_look(NavLook::Entries)
}

impl Sidebar {
    pub fn new() -> Sidebar {
        Sidebar {
            split: SplitView::new(ID_SPLIT, WIDTH_MIN, WIDTH_MAX, WIDTH_DEFAULT),
            list: new_list(),
            rows: Vec::new(),
            first: 0,
            fit: usize::MAX,
            pane: RectP::EMPTY,
            shown: false,
            expanded: HashSet::new(),
            children: HashMap::new(),
            job: None,
            queue: VecDeque::new(),
            checked: HashMap::new(),
            checks: HashMap::new(),
            pending_width: None,
            menu_key: None,
            walk: None,
            scrolled_to: None,
            seen: None,
            shown_items: Vec::new(),
        }
    }

    /// Scenes only: marks a pinned folder as found (or not) without asking the file system.
    pub(crate) fn seed_exists(&mut self, p: &WidePath, there: bool) {
        self.checked.insert(pins::same_key(&p.to_string_lossy()), there);
    }

    /// Scenes only: a row expanded with the folders it shows, without listing anything.
    pub(crate) fn seed_tree(&mut self, key: u64, names: &[&str]) {
        self.expanded.insert(key);
        self.children.insert(key, names.iter().map(|n| Box::from(*n)).collect());
    }

    /// The entries shown, as the last layout gave them to the list.
    pub fn shown_items(&self) -> &[Shown] {
        &self.shown_items
    }

    /// The rows as the last layout built them.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Whether the sidebar takes width now.
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// An entry's plate as the last layout placed it (physical px); None when it is scrolled out.
    pub fn entry_rect(&self, key: u64) -> Option<RectP> {
        self.list.entry_rect(key)
    }

    /// The hit target of an entry's trailing pin (physical px), when it has one.
    pub fn pin_rect(&self, key: u64) -> Option<RectP> {
        self.list.action_rect(key)
    }

    /// The sidebar's rect, physical px (empty when folded).
    pub fn pane(&self) -> RectP {
        self.pane
    }

    pub fn is_expanded(&self, key: u64) -> bool {
        self.expanded.contains(&key)
    }

    /// The rows from 'first' that fit, for tests and the scroll keys.
    pub fn first_row(&self) -> usize {
        self.first
    }

    /// Whether a pinned folder is known not to exist (Home reads it too).
    pub fn is_missing(&self, p: &WidePath) -> bool {
        self.checked.get(&pins::same_key(&p.to_string_lossy())) == Some(&false)
    }

    fn row(&self, key: u64) -> Option<(usize, &Row)> {
        self.rows.iter().enumerate().find(|(_, r)| r.key == key)
    }
}

/// Days since 1970-01-01 of the date of the clock's local time.
fn today(shared: &Shared) -> i64 {
    let t = shared.services.clock.local_now();
    days_from_civil(i64::from(t.year), i64::from(t.month), i64::from(t.day))
}

/// Howard Hinnant's days_from_civil.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The UNC roots visited in the last 30 days, newest first.
pub fn network_places(shared: &Shared) -> Vec<WidePath> {
    let now = today(shared);
    shared
        .session
        .borrow()
        .network_recent
        .iter()
        .filter(|(_, day)| now.checked_sub(*day).is_some_and(|d| d <= NETWORK_DAYS) && *day <= now.saturating_add(1))
        .filter_map(|(p, _)| WidePath::parse(p).ok())
        .collect()
}

/// The inputs from the window's state.
fn inputs_run<R>(s: &FilesScreen, f: impl FnOnce(&Inputs) -> R) -> R {
    let shared = &s.shared;
    let fmt = shared.fmt.borrow().clone();
    let (pins, network) = (pins::paths(shared), network_places(shared));
    let drives = shared.drives.borrow();
    let missing: HashSet<String> = s.side.checked.iter().filter(|(_, ok)| !**ok).map(|(k, _)| k.clone()).collect();
    let known = shared.known.borrow();
    let inp = Inputs {
        lang: shared.lang.get(),
        fmt: &fmt,
        like_explorer: shared.opts.borrow().sizes_like_explorer,
        pins: &pins,
        missing: &missing,
        drives: drives.all(),
        network: &network,
        expanded: &s.side.expanded,
        children: &s.side.children,
        busy: s.side.job.as_ref().map(|j| j.key),
        art: &s.art,
        known: &known,
    };
    f(&inp)
}

fn next_req(shared: &Shared) -> u64 {
    let r = shared.next_req.get();
    shared.next_req.set(r + 1);
    r
}

/// Asks whether each pinned folder and each known folder exists (a Bg job on its lane; the answer is a Children with one name when it does).
fn check_pins(s: &mut FilesScreen) {
    let shared = std::rc::Rc::clone(&s.shared);
    let mut want = pins::paths(&shared);
    want.extend(shared.known.borrow().list().iter().filter(|(n, _)| KNOWN_FIXED.contains(n)).map(|(_, p)| p.clone()));
    for p in want {
        let key = pins::same_key(&p.to_string_lossy());
        if s.side.checked.contains_key(&key) || s.side.checks.values().any(|v| *v == key) {
            continue;
        }
        let req = next_req(&shared);
        s.side.checks.insert(req, key);
        let lane = crate::bg::lane_of(&p, &shared.drives.borrow());
        shared.services.bg.run(
            s.win,
            lane,
            Box::new(move || {
                // SAFETY: this thread's error mode only; it keeps a missing medium from raising a system box.
                let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
                let there = std::fs::metadata(wide_path(&p)).is_ok_and(|m| m.is_dir());
                let dirs: Vec<Box<str>> = if there { vec![".".into()] } else { Vec::new() };
                Some(JobDone::Children { req, parent: p, dirs, done: true })
            }),
        );
    }
}

fn wide_path(p: &WidePath) -> std::path::PathBuf {
    std::path::PathBuf::from(OsString::from_wide(p.units()))
}

/// The folders of a directory: at most MAX_CHILDREN, natural order; hidden and system ones only when asked. None when
/// the job was cancelled.
pub fn list_dirs(path: &WidePath, hidden: bool, cancel: &CancelToken) -> Option<Vec<Box<str>>> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(wide_path(path)) {
        for e in rd.flatten() {
            if cancel.is_cancelled() {
                return None;
            }
            let Ok(m) = e.metadata() else { continue };
            let a = m.file_attributes();
            if a & 0x10 == 0 || (!hidden && a & 0x6 != 0) {
                continue;
            }
            names.push(e.file_name().to_string_lossy().into_owned());
            if names.len() >= MAX_CHILDREN {
                break;
            }
        }
    }
    names.sort_by(|a, b| natural_cmp(a.as_bytes(), b.as_bytes()));
    (!cancel.is_cancelled()).then(|| names.into_iter().map(String::into_boxed_str).collect())
}

/// Lists the folders of row 'key' (one job at a time: another waits its turn).
fn want_children(s: &mut FilesScreen, key: u64, path: WidePath) {
    if s.side.job.is_some() {
        if !s.side.queue.iter().any(|(q, _)| *q == key) {
            s.side.queue.push_back((key, path));
        }
        return;
    }
    let shared = std::rc::Rc::clone(&s.shared);
    let req = next_req(&shared);
    let cancel = CancelToken::new();
    let (c, p, hidden) = (cancel.clone(), path.clone(), shared.opts.borrow().hidden_items);
    let lane = crate::bg::lane_of(&path, &shared.drives.borrow());
    shared.services.bg.run(
        s.win,
        lane,
        Box::new(move || {
            // SAFETY: this thread's error mode only; it keeps a missing medium from raising a system box.
            let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
            let dirs = list_dirs(&p, hidden, &c)?;
            Some(JobDone::Children { req, parent: p, dirs, done: true })
        }),
    );
    s.side.job = Some(Job { req, key, cancel });
}

/// A tree level arrived (or a pin's existence answer). True when the request was the sidebar's.
pub fn on_children(
    s: &mut FilesScreen,
    cx: &mut EventCx,
    req: u64,
    parent: &WidePath,
    dirs: &[Box<str>],
    done: bool,
) -> bool {
    let _ = (parent, done);
    if let Some(key) = s.side.checks.remove(&req) {
        s.side.checked.insert(key, !dirs.is_empty());
        cx.relayout();
        return true;
    }
    if s.side.job.as_ref().is_none_or(|j| j.req != req) {
        return false;
    }
    if let Some(job) = s.side.job.take() {
        if s.side.expanded.contains(&job.key) {
            s.side.children.insert(job.key, dirs.to_vec());
        }
    }
    pump_queue(s);
    continue_walk(s, cx);
    cx.relayout();
    true
}

/// Starts the next queued level, when no job runs.
fn pump_queue(s: &mut FilesScreen) {
    while s.side.job.is_none() {
        let Some((key, path)) = s.side.queue.pop_front() else { break };
        if s.side.expanded.contains(&key) {
            want_children(s, key, path);
        }
    }
}

/// Marks a row expanded and lists its folders when they are not known yet.
fn open_level(s: &mut FilesScreen, key: u64, path: WidePath) {
    s.side.expanded.insert(key);
    if !s.side.children.contains_key(&key) {
        want_children(s, key, path);
    }
}

/// Expands or collapses a row. Collapsing cancels a pending job of the row or of anything under it and drops the
/// folders it showed.
fn expand(s: &mut FilesScreen, cx: &mut EventCx, key: u64, on: bool) {
    let Some((idx, row)) = s.side.row(key).map(|(i, r)| (i, r.clone())) else { return };
    if on {
        if let Some(p) = row.path {
            open_level(s, key, p);
        }
    } else {
        let mut gone = vec![key];
        gone.extend(s.side.rows.iter().skip(idx + 1).take_while(|r| r.depth > row.depth).map(|r| r.key));
        for g in &gone {
            s.side.expanded.remove(g);
            s.side.children.remove(g);
        }
        if let Some(j) = s.side.job.as_ref().filter(|j| gone.contains(&j.key)) {
            j.cancel.cancel();
            s.side.job = None;
        }
        s.side.queue.retain(|(q, _)| !gone.contains(q));
        pump_queue(s);
    }
    cx.relayout();
}

/// Ctrl+Shift+E: expands from the drive down to the current folder, one level per job.
fn continue_walk(s: &mut FilesScreen, cx: &mut EventCx) {
    let Some(target) = s.side.walk.clone() else { return };
    let mut chain = vec![target.clone()];
    while let Some(p) = chain.last().and_then(|p| p.parent()) {
        chain.push(p);
    }
    chain.reverse();
    let root_key = s.side.rows.iter().find_map(|r| {
        let rp = r.path.as_ref()?;
        (matches!(r.kind, RowKind::Drive(_) | RowKind::Net)
            && pins::same_key(&rp.to_string_lossy()) == pins::same_key(&chain.first()?.to_string_lossy()))
        .then_some(r.key)
    });
    let Some(mut cur) = root_key else {
        s.side.walk = None;
        return;
    };
    for pair in chain.windows(2) {
        let name = pair.get(1).and_then(|p| p.file_name()).map(String::from_utf16_lossy).unwrap_or_default();
        if !s.side.expanded.contains(&cur) {
            if let Some(p) = pair.first() {
                open_level(s, cur, p.clone());
            }
        }
        let Some(list) = s.side.children.get(&cur) else {
            if s.side.job.is_none() && s.side.queue.is_empty() {
                s.side.walk = None;
            }
            return;
        };
        let Some(found) = list.iter().find(|n| n.to_lowercase() == name.to_lowercase()) else {
            s.side.walk = None;
            return;
        };
        cur = key_of(cur, "dir", found);
    }
    s.side.walk = None;
    s.side.scrolled_to = None;
    cx.relayout();
    let _ = cur;
}

/// The body rect beside the sidebar (folded below 760 px or when hidden).
pub fn layout(s: &mut FilesScreen, cx: &mut LayoutCx, r: RectP) -> RectP {
    check_pins(s);
    let visible = s.shared.opts.borrow().sidebar_visible;
    if !visible || cx.scale().logical(r.w()) < FOLD_BELOW {
        s.side.shown = false;
        s.side.pane = RectP::EMPTY;
        return r;
    }
    s.side.shown = true;
    if s.side.pending_width.is_none() {
        let w = i32::from(s.shared.opts.borrow().sidebar_width);
        s.side.split.set_first(w);
    }
    let w = cx.px(s.side.split.first()).clamp(0, r.w());
    let pane = RectP { r: r.l + w, ..r };
    let body = RectP { l: (r.l + w + 1).min(r.r), ..r };
    let built = inputs_run(s, build);
    let loc = s.tabs.active().nav.location().clone();
    let current = current_key(&built.rows, &loc);
    let pad = cx.px(PAD_Y);
    let avail = (pane.h() - 2 * pad).max(0);
    let heights: Vec<i32> = built.rows.iter().map(|r| cx.px(r.h)).collect();
    let sb = &mut s.side;
    let max_first = last_first(&heights, avail);
    sb.first = sb.first.min(max_first);
    if sb.scrolled_to != current {
        sb.scrolled_to = current;
        if let Some(i) = built.rows.iter().position(|r| Some(r.key) == current) {
            let fit = fit_from(&heights, sb.first, avail);
            if i < sb.first || i >= sb.first + fit {
                sb.first = i.saturating_sub(fit / 2).min(max_first);
            }
        }
    }
    let fit = fit_from(&heights, sb.first, avail);
    sb.fit = fit;
    let end = (sb.first + fit).min(built.rows.len());
    let shown: Vec<SidebarItem> = built.items.into_iter().skip(sb.first).take(end - sb.first).collect();
    sb.rows = built.rows;
    sb.shown_items = shown.iter().map(Shown::of).collect();
    sb.list = new_list().with_items(shown);
    for (key, entry) in built.entries {
        if sb.shown_items.iter().any(|x| x.key == key) {
            sb.list.set_entry(key, entry);
        }
    }
    sb.list.set_current(current);
    sb.pane = pane;
    sb.list.layout(cx, RectP { t: pane.t + pad, b: pane.b - pad, ..pane });
    sb.split.layout(cx, r);
    body
}

pub fn paint(s: &FilesScreen, cx: &mut PaintCx) {
    if !s.side.shown {
        return;
    }
    cx.with_clip(s.side.pane, &mut |cx| s.side.list.paint(cx));
    s.side.split.paint(cx);
}

/// SidebarOut and the splitter.
pub fn event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    if matches!(ev, Event::PointerUp { .. }) {
        flush_width(s);
    }
    if !s.side.shown {
        return None;
    }
    if let Some(out) = s.side.split.event(cx, ev) {
        let dragging = matches!(ev, Event::DragStart { .. } | Event::DragMove { .. });
        let w = match out {
            SplitOut::Moved(w) => w,
            SplitOut::Reset => WIDTH_DEFAULT,
        };
        s.side.pending_width = Some(w);
        if !dragging {
            flush_width(s);
        }
        return Some(Reply::Relayout);
    }
    if let Some(r) = scroll_keys(s, cx, ev) {
        return Some(r);
    }
    if let Some(out) = s.side.list.event_nav(cx, ev) {
        let key_at = |s: &FilesScreen, k: u64| s.side.row(k).map(|(_, r)| r.clone());
        return Some(match out {
            NavOut::Entry(SidebarOut::Activated(k)) => match key_at(s, k) {
                Some(r) => activate(s, cx, &r),
                None => Reply::None,
            },
            NavOut::Entry(SidebarOut::Expand(k, on)) => {
                expand(s, cx, k, on);
                Reply::Relayout
            }
            NavOut::Entry(SidebarOut::ContextMenu(k, at)) => open_menu(s, cx, Some(k), at),
            NavOut::Action(k) => match key_at(s, k) {
                Some(Row { kind: RowKind::Pin, path: Some(p), .. }) => {
                    pins::remove(&s.shared, &p);
                    Reply::Relayout
                }
                _ => Reply::None,
            },
        });
    }
    match ev {
        Event::Wheel { pos, delta, .. } if s.side.pane.contains(*pos) => {
            let rows = match delta {
                WheelDelta::Lines(l) => -(l * WHEEL_ROWS).round() as isize,
                WheelDelta::Pixels(p) => -((p / ROW_H as f32).round() as isize),
            };
            Some(scroll_by(s, rows))
        }
        Event::Click { pos, button: MouseButton::Right, .. } if s.side.pane.contains(*pos) => {
            // The click landed where the list takes none: a missing folder's row, a section header or the empty rest.
            let at = s
                .side
                .shown_items
                .iter()
                .find(|x| s.side.list.entry_rect(x.key).is_some_and(|r| (r.t..r.b).contains(&pos.y)));
            let key = at.and_then(|x| s.side.row(x.key)).filter(|(_, r)| r.kind == RowKind::Pin).map(|(_, r)| r.key);
            Some(open_menu(s, cx, key, *pos))
        }
        _ => None,
    }
}

fn flush_width(s: &mut FilesScreen) {
    if let Some(w) = s.side.pending_width.take() {
        let w = w.clamp(WIDTH_MIN, WIDTH_MAX) as u16;
        s.shared.services.options.modify(&mut |o| o.sidebar_width = w);
        *s.shared.opts.borrow_mut() = s.shared.services.options.get();
    }
}

fn scroll_by(s: &mut FilesScreen, rows: isize) -> Reply {
    let max = s.side.rows.len().saturating_sub(s.side.fit);
    let to = (s.side.first as isize + rows).clamp(0, max as isize) as usize;
    if to == s.side.first {
        return Reply::None;
    }
    s.side.first = to;
    Reply::Relayout
}

/// Up and Down at the edge of the rows that are shown move the window of rows, and the focus with it.
fn scroll_keys(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    let Event::Key { key, down: true, .. } = ev else { return None };
    let target = cx.target().filter(|n| n.owner() == ID_LIST && n.slot() >= 1)?;
    let slot = target.slot() as usize;
    let shown = s.side.fit.min(s.side.rows.len() - s.side.first.min(s.side.rows.len()));
    let (edge, step): (bool, isize) = match *key {
        Key::DOWN => (slot == shown && s.side.first + shown < s.side.rows.len(), 1),
        Key::UP => (slot == 1 && s.side.first > 0, -1),
        _ => return None,
    };
    if !edge {
        return None;
    }
    cx.consume();
    let r = scroll_by(s, step);
    cx.set_focus(target);
    Some(r)
}

fn activate(s: &mut FilesScreen, cx: &mut EventCx, r: &Row) -> Reply {
    match r.kind {
        RowKind::Recycle => handoff::hand_off(s, cx, Target::RecycleBin, false),
        RowKind::NetHand => handoff::hand_off(s, cx, Target::Network, false),
        RowKind::Home => {
            window::navigate(s, cx, Location::Home, None);
            Reply::Redraw
        }
        RowKind::Section => Reply::None,
        _ => match &r.path {
            Some(p) if !r.disabled => {
                window::navigate(s, cx, Location::Fs(p.clone()), None);
                Reply::Redraw
            }
            _ => Reply::None,
        },
    }
}

fn open_menu(s: &mut FilesScreen, cx: &mut EventCx, key: Option<u64>, at: PointP) -> Reply {
    let lang = s.shared.lang.get();
    let row = key.and_then(|k| s.side.row(k)).map(|(_, r)| r.clone());
    s.side.menu_key = row.as_ref().map(|r| r.key);
    let custom = |id: u32, label: Text, enabled: bool, note: Option<Text>| MenuItem::Custom {
        id: CommandId(id),
        label,
        glyph: None,
        chord: None,
        enabled,
        checked: None,
        note,
        danger: false,
    };
    let mut items = Vec::new();
    if let Some(Row { path: Some(p), kind, disabled, .. }) = &row {
        items.push(custom(CMD_OPEN, t(k::FILES_MENU_OPEN, lang), !disabled, None));
        items.push(custom(CMD_OPEN_TAB, t(k::FILES_MENU_OPEN_NEW_TAB, lang), !disabled, None));
        items.push(MenuItem::Separator);
        if pins::contains(&s.shared, p) || *kind == RowKind::Pin {
            items.push(custom(CMD_UNPIN, t(k::FILES_MENU_UNPIN, lang), true, None));
        } else {
            items.push(custom(CMD_PIN, t(k::FILES_MENU_PIN, lang), true, None));
        }
    }
    if row.as_ref().is_none_or(|r| r.kind == RowKind::Pin) {
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        let on = pins::reimport_enabled();
        let note = (!on).then(|| t(k::FILES_MENU_NOT_IN_BETA, lang));
        items.push(custom(CMD_REIMPORT, t(k::FILES_SIDE_REIMPORT, lang), on, note));
    }
    if items.is_empty() {
        return Reply::None;
    }
    cx.open_menu(items, Anchor::Point(at));
    Reply::Redraw
}

/// A pick of the sidebar's menu; None for any other id.
pub fn on_pick(s: &mut FilesScreen, cx: &mut EventCx, id: CommandId) -> Option<Reply> {
    if !(CMD_OPEN..=CMD_REIMPORT).contains(&id.0) {
        return None;
    }
    let row = s.side.menu_key.and_then(|k| s.side.row(k)).map(|(_, r)| r.clone());
    let path = row.as_ref().and_then(|r| r.path.clone());
    Some(match (id.0, path) {
        (CMD_OPEN, Some(p)) => {
            window::navigate(s, cx, Location::Fs(p), None);
            Reply::Redraw
        }
        (CMD_OPEN_TAB, Some(p)) => {
            if !crate::tab::open_background(s, cx, Location::Fs(p)) {
                let text = t(k::FILES_MENU_NOT_IN_BETA, s.shared.lang.get());
                status::notice(s, cx, Notice::new(text));
            }
            Reply::Redraw
        }
        (CMD_PIN, Some(p)) => {
            pins::add(&s.shared, &p);
            Reply::Relayout
        }
        (CMD_UNPIN, Some(p)) => {
            pins::remove(&s.shared, &p);
            Reply::Relayout
        }
        (CMD_REIMPORT, _) => {
            pins::reimport(&s.shared);
            Reply::None
        }
        _ => Reply::None,
    })
}

/// The root of a UNC path, "\\server\share".
fn unc_root(p: &WidePath) -> Option<WidePath> {
    let mut cur = p.clone();
    while !cur.is_root() {
        cur = cur.parent()?;
    }
    cur.is_unc().then_some(cur)
}

/// network_recent for a UNC path (today's date, newest first, 16 kept); the session is written only when it changed.
pub fn on_navigated(shared: &Shared, to: &Location) {
    let Location::Fs(p) = to else { return };
    let Some(root) = unc_root(p) else { return };
    let (text, day) = (root.to_string_lossy(), today(shared));
    let mut session = shared.session.borrow_mut();
    let key = pins::same_key(&text);
    if session.network_recent.first().is_some_and(|(t, d)| pins::same_key(t) == key && *d == day) {
        return;
    }
    session.network_recent.retain(|(t, _)| pins::same_key(t) != key);
    session.network_recent.insert(0, (text, day));
    session.network_recent.truncate(NETWORK_KEPT);
    if !session.save(&*shared.services.own) {
        oled_sys::log!("files: session.json was not written");
    }
}

/// Drives or pins changed: a pin that was missing is asked again.
pub fn on_bump(s: &mut FilesScreen, cx: &mut EventCx) {
    let mask = s
        .shared
        .drives
        .borrow()
        .all()
        .iter()
        .filter_map(|d| d.letter.to_ascii_uppercase().checked_sub(b'A').filter(|n| *n < 26))
        .fold(0u32, |m, n| m | 1 << n);
    let pins: Vec<String> = pins::paths(&s.shared).iter().map(|p| pins::same_key(&p.to_string_lossy())).collect();
    let now = Some((mask, pins));
    if s.side.seen != now {
        // The last answers stay until then: a missing pin is not drawn enabled while a check is in flight.
        s.side.checked.retain(|_, there| *there);
        s.side.seen = now;
    }
    cx.relayout();
}

/// ExpandTree (Ctrl+Shift+E) and Sidebar (Ctrl+B).
pub fn cmd(s: &mut FilesScreen, cx: &mut EventCx, c: Cmd) -> Reply {
    match c {
        Cmd::Sidebar => {
            let on = !s.shared.opts.borrow().sidebar_visible;
            s.shared.services.options.modify(&mut |o| o.sidebar_visible = on);
            *s.shared.opts.borrow_mut() = s.shared.services.options.get();
            for w in s.shared.main_windows() {
                s.shared.hub.post_to(w, crate::msg::Msg::Fwd(crate::msg::Fwd::Bump));
            }
            Reply::Relayout
        }
        Cmd::ExpandTree => {
            if let Location::Fs(p) = s.tabs.active().nav.location().clone() {
                s.side.walk = Some(p);
                continue_walk(s, cx);
            }
            Reply::Relayout
        }
        _ => Reply::None,
    }
}
