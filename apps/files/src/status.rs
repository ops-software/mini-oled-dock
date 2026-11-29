//! The status line (P3-files-app 2.2; FA-WIN, F1a.9): counts, the selection's size, free space, and the notice every
//! group shows through notice().

use oled_trust::frame::files::{Location, OpId};
use std::cell::Cell;
use std::rc::Rc;

use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::{FgRole, ListModel};
use oled_ui::node::Text;
use oled_ui::theme::TypeRole;
use oled_ui::widgets::progress::paint_capacity;
use oled_ui::widgets::{Button, ButtonKind, ButtonOut, TextLabel};
use oled_ui::{Event, EventCx, Ink, LayoutCx, PaintCx, PointP, RectP, Reply, UiLang, Widget, WidgetId};

use crate::drives::DriveInfo;
use crate::icons;
use crate::keys::Cmd;
use crate::listing::{FamilySet, TabId, WidePath};
use crate::model::id_of;
use crate::names;
use crate::nav::Page;
use crate::tr::{k, t, tf};
use crate::window::{self, FilesScreen};
use crate::{handoff, notices, open, ops_ui, toolmenus};

const ID_ITEMS: WidgetId = WidgetId(30);
const ID_SELECTED: WidgetId = WidgetId(31);
const ID_FREE: WidgetId = WidgetId(32);
const ID_NOTICE: WidgetId = WidgetId(33);
/// The notice's action button.
pub const ID_ACTION: WidgetId = WidgetId(34);
const ID_DRIVE: WidgetId = WidgetId(35);

/// Logical px.
const INSET: i32 = 16;
const GAP: i32 = 8;
const ACTION_H: i32 = 24;
/// The separator between the count and the selection: 1 x 14, 12 on each side, white at alpha 38.
const SEP_W: i32 = 1;
const SEP_H: i32 = 14;
const SEP_GAP: i32 = 12;
const SEP_ALPHA: u32 = 38;
/// The open folder's drive at the right: its art, its name, a bar of this width and the free space.
const DRIVE_ART: i32 = 16;
const DRIVE_BAR_W: i32 = 48;
/// Above this share used the bar and the free space ask for attention.
const FULL: f32 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeAct {
    Retry,
    OpenInExplorer,
    Reopen,
    Rest(OpId),
    Undo(OpId),
    Redo(OpId),
    OpenRecycleBin,
    Details(OpId),
    /// The loop guard's notice: the hand-off it held back (F4.13).
    HandOff,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: Text,
    pub action: Option<(Text, NoticeAct)>,
    /// 6,000 by default.
    pub hold_ms: u32,
}

/// How long a notice stays by default.
pub const NOTICE_HOLD_MS: u32 = 6_000;

impl Notice {
    /// A notice with no action, held NOTICE_HOLD_MS.
    pub fn new(text: Text) -> Notice {
        Notice { text, action: None, hold_ms: NOTICE_HOLD_MS }
    }
}

/// What the line counts: items of the shown listing, the selected rows and the sum of the selected files' sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub items: u32,
    /// With a search or families on: the items of the folder before they narrow it.
    pub total: u32,
    pub filtered: bool,
    pub families: FamilySet,
    pub selected: usize,
    pub bytes: u64,
    /// At least one selected row is not a folder: only then is a size shown.
    pub files: bool,
}

/// What a count of the folder's items is made for: the tab, the listing's size and the search's serial.
type TotalKey = (TabId, u32, u64);

/// The counts, the free space, the notice slot and the labels the last layout built from them.
pub struct Status {
    stats: Stats,
    /// The free bytes of the volume of the folder the path names.
    free: Option<(WidePath, u64)>,
    notice: Option<Notice>,
    /// Counts every notice posted, and is kept after the notice goes: an action's owner compares it with the serial it
    /// noted when it posted its own notice.
    serial: u64,
    /// Whether the last layout drew the free space.
    laid_free: bool,
    items: TextLabel,
    selected: TextLabel,
    free_label: TextLabel,
    text: TextLabel,
    action: Option<(Button, NoticeAct)>,
    /// The separator between the count and the selection, as the last layout placed it.
    sep: RectP,
    /// The drive block of the last layout: art, name, bar and its share used.
    drive: Option<DriveBlock>,
    placed: Placed,
    /// Whether the last layout had room for the separator and the selection text.
    sel_shown: bool,
    /// The folder's items before the search narrows them, by what they were counted for: the tab, the listing's
    /// size and the search's serial.
    total_for: Cell<Option<(TotalKey, u32)>>,
}

/// Where the last layout put the parts of the line (tests read it); an empty rect is a part that is not shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placed {
    pub items: RectP,
    pub selection: RectP,
    /// The drive's art, name and bar together.
    pub drive: RectP,
    pub free: RectP,
    /// The notice's text and its action button together.
    pub notice: RectP,
    /// The notice's text and button got their whole width: nothing of it is cut.
    pub notice_whole: bool,
}

/// The open folder's drive at the right end of the line.
struct DriveBlock {
    art: Rc<IconBitmap>,
    art_r: RectP,
    name: TextLabel,
    bar: RectP,
    used: f32,
}

/// What the drive block shows of a drive and its free bytes (tests read it).
#[derive(Clone, Debug, PartialEq)]
pub struct DriveShown {
    pub name: String,
    pub free_text: String,
    pub used: f32,
    /// Over 90 % used: the bar and the free text are in the attention colour.
    pub attention: bool,
}

/// The share of a drive used above which the line asks for attention.
pub fn attention(used: f32) -> bool {
    used > FULL
}

/// The drive block's words and share for `d` with `free` bytes free (the volume's own answer when it is newer than
/// the drive cache's). None when the drive's size is not known.
pub fn drive_shown(d: &DriveInfo, free: Option<u64>, fmt: &crate::format::Fmt, lang: UiLang) -> Option<DriveShown> {
    let total = d.total.filter(|t| *t > 0)?;
    let free = free.or(d.free)?;
    let used = (total.saturating_sub(free) as f64 / total as f64) as f32;
    let free_text =
        tf(k::FILES_STATUS_FREE_OF, lang, &[("free", &fmt.size(free, false)), ("total", &fmt.size(total, false))]);
    Some(DriveShown {
        name: crate::sidebar::drive_title(d, lang),
        free_text: free_text.into_owned(),
        used,
        attention: attention(used),
    })
}

impl std::fmt::Debug for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Status")
    }
}

impl Default for Status {
    fn default() -> Status {
        Status::new()
    }
}

impl Status {
    pub fn new() -> Status {
        let e = || Text::Borrowed("");
        Status {
            stats: Stats::default(),
            free: None,
            notice: None,
            serial: 0,
            laid_free: false,
            items: TextLabel::new(ID_ITEMS, e(), TypeRole::Caption, FgRole::Secondary),
            selected: TextLabel::new(ID_SELECTED, e(), TypeRole::Caption, FgRole::Primary),
            free_label: TextLabel::new(ID_FREE, e(), TypeRole::Caption, FgRole::Secondary),
            text: TextLabel::new(ID_NOTICE, e(), TypeRole::Caption, FgRole::Primary),
            action: None,
            sep: RectP::EMPTY,
            drive: None,
            placed: Placed::default(),
            sel_shown: false,
            total_for: Cell::new(None),
        }
    }

    /// Where the last layout put the parts of the line.
    pub fn placed(&self) -> Placed {
        self.placed
    }

    /// The counts as of the last refresh.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// The serial of the latest notice posted (0 before the first).
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The notice on show, if any.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }
}

/// The counts of the active tab; the selection's size only when asked (it walks the selected rows).
fn count(s: &FilesScreen, with_selection: bool, before: Stats) -> Stats {
    let t = s.tabs.active();
    let m = t.table.model();
    let rows = ListModel::len(m);
    let mut st = Stats { items: rows as u32, ..before };
    st.filtered = t.search.is_on();
    st.families = t.search.applied.families;
    st.total = if st.filtered {
        let key = (t.id, m.listing().len(), t.search.serial);
        match s.status.total_for.get() {
            Some((k, n)) if k == key => n,
            _ => {
                let n = m.listing().unfiltered_len();
                s.status.total_for.set(Some((key, n)));
                n
            }
        }
    } else {
        rows as u32
    };
    if with_selection {
        let sel = t.table.selection();
        st.selected = sel.count(rows);
        st.bytes = 0;
        st.files = false;
        if st.selected > 0 {
            sel.for_each(m, &mut |_, key| {
                let id = id_of(key);
                if !m.listing().is_dir(id) {
                    st.files = true;
                    st.bytes += m.listing().entry(id).map_or(0, |e| e.size);
                }
            });
        }
    }
    st
}

/// Recounts. True when something the line shows changed, so its labels must be laid out again.
pub fn refresh(s: &mut FilesScreen, with_selection: bool) -> bool {
    let st = count(s, with_selection, s.status.stats);
    let changed = st != s.status.stats;
    s.status.stats = st;
    changed
}

/// The free space of a folder, when the tab is still there.
pub fn on_free_space(s: &mut FilesScreen, cx: &mut EventCx, root: WidePath, free: Option<u64>) {
    let here = matches!(s.tabs.active().nav.location(), Location::Fs(p) if *p == root);
    if !here {
        return;
    }
    s.status.free = free.map(|f| (root, f));
    cx.relayout();
}

/// "1 item" / "1,204 items".
fn items_text(s: &FilesScreen, st: Stats, lang: UiLang) -> Text {
    let fmt = s.shared.fmt.borrow().clone();
    if st.filtered {
        let (n, total) = (fmt.count(u64::from(st.items)), fmt.count(u64::from(st.total)));
        let one = st.total == 1;
        if st.families.is_empty() {
            let key = if one { k::FILES_STATUS_OF_ONE } else { k::FILES_STATUS_OF };
            return tf(key, lang, &[("n", &n), ("total", &total)]);
        }
        let names: Vec<String> =
            st.families.members().into_iter().map(|f| toolmenus::family_name(f, lang).to_string()).collect();
        let key = if one { k::FILES_STATUS_FILTERED_ONE } else { k::FILES_STATUS_FILTERED };
        return tf(key, lang, &[("families", &names.join(", ")), ("n", &n), ("total", &total)]);
    }
    if st.items == 1 {
        return t(k::FILES_STATUS_ITEMS_ONE, lang);
    }
    tf(k::FILES_STATUS_ITEMS_OTHER, lang, &[("n", &fmt.count(u64::from(st.items)))])
}

/// "3 selected, 4.2 MB", or nothing when nothing is selected.
fn selected_text(s: &FilesScreen, st: Stats, lang: UiLang) -> String {
    if st.selected == 0 {
        return String::new();
    }
    let fmt = s.shared.fmt.borrow().clone();
    let mut out = String::new();
    if st.selected == 1 {
        out.push_str(&t(k::FILES_STATUS_SELECTED_ONE, lang));
    } else {
        out.push_str(&tf(k::FILES_STATUS_SELECTED_OTHER, lang, &[("n", &fmt.count(st.selected as u64))]));
    }
    if st.files {
        out.push_str(", ");
        out.push_str(&fmt.size(st.bytes, false));
    }
    out
}

/// The width a notice on show needs to be read whole: its text, and its action button after the gap. None without a
/// notice. The drive block yields to it, and the chip stands clear of it (ops_ui::chip_layout).
pub fn notice_width(s: &FilesScreen, cx: &mut LayoutCx) -> Option<i32> {
    let n = s.status.notice.as_ref()?;
    let mut text = TextLabel::new(ID_NOTICE, n.text.clone(), TypeRole::Caption, FgRole::Primary);
    let mut w = text.preferred(cx).w;
    if let Some((label, _)) = &n.action {
        let mut b = Button::new(ID_ACTION, label.clone(), ButtonKind::Secondary);
        w += cx.scale().px(GAP) + b.preferred(cx).w;
    }
    Some(w)
}

/// The room a notice on show takes from the line's left edge, the gap after it included: what the chip must leave it
/// (ops_ui::chip_layout). None without a notice.
pub fn notice_room(s: &FilesScreen, cx: &mut LayoutCx) -> Option<i32> {
    let w = notice_width(s, cx)?;
    let sc = cx.scale();
    Some(sc.px(INSET) + w + sc.px(GAP))
}

/// The line's inset at both ends.
pub fn inset(cx: &LayoutCx) -> i32 {
    cx.scale().px(INSET)
}

/// The items and the selection on the left (or the notice in their place), the free space on the right.
pub fn layout(s: &mut FilesScreen, cx: &mut LayoutCx, r: RectP) {
    refresh(s, true);
    let notice_w = notice_width(s, cx);
    let lang = s.shared.lang.get();
    let st = s.status.stats;
    let home = matches!(s.tabs.active().nav.page(), Page::Home);
    let items = items_text(s, st, lang);
    let selected = selected_text(s, st, lang);
    // Only the drive of the folder the tab shows: the old volume's numbers go at once on a navigation.
    let at = match s.tabs.active().nav.location() {
        Location::Fs(p) => Some(p.clone()),
        _ => None,
    };
    let fmt = s.shared.fmt.borrow().clone();
    let fresh = match (&s.status.free, home) {
        (Some((root, f)), false) if at.as_ref() == Some(root) => Some(*f),
        _ => None,
    };
    let drive = if home { None } else { at.as_ref().and_then(|p| open_drive(s, p)) };
    let shown = drive.as_ref().and_then(|d| drive_shown(d, fresh, &fmt, lang).map(|sh| (d, sh)));
    let free: Option<(Text, FgRole)> = match (&shown, fresh) {
        (Some((_, sh)), _) => {
            let role = if sh.attention { FgRole::Attention } else { FgRole::Secondary };
            Some((Text::Owned(sh.free_text.clone()), role))
        }
        (None, Some(f)) => Some((tf(k::FILES_STATUS_FREE, lang, &[("size", &fmt.size(f, false))]), FgRole::Secondary)),
        _ => None,
    };
    let block = shown.map(|(d, sh)| {
        let art = icons::drive_art(d.kind, d.letter, s.shared.known.borrow().system_drive());
        (s.art.shared(art, s.art.key().small), sh)
    });
    let sc = cx.scale();
    let line = sc.px(TypeRole::Caption.spec().line);
    let y = r.t + (r.h() - line) / 2;
    let (x0, right) = (r.l + sc.px(INSET), r.r - sc.px(INSET));
    let gap = sc.px(GAP);
    let sep_gap = sc.px(SEP_GAP);
    let chip = s.flyout.chip_back();
    let me = &mut s.status;
    me.drive = None;
    me.placed = Placed::default();
    me.sel_shown = false;
    me.items = TextLabel::new(ID_ITEMS, items, TypeRole::Caption, FgRole::Secondary);
    let notice = me.notice.clone();
    if let Some(n) = &notice {
        me.text = TextLabel::new(ID_NOTICE, n.text.clone(), TypeRole::Caption, FgRole::Primary);
    }
    // The least the left side keeps: the count, or the whole notice (it is read whole: the drive block yields to it).
    let left_min = match notice_w {
        Some(w) => w,
        None => me.items.preferred(cx).w,
    };
    // The right side starts after the chip's backdrop, or after what the left side keeps.
    let from = match chip {
        Some(c) => (c.r + gap).max(x0),
        None => x0 + left_min + sep_gap,
    };
    let room = (right - from).max(0);
    let mut free_label = free.map(|(text, role)| TextLabel::new(ID_FREE, text, TypeRole::Caption, role));
    let free_w = free_label.as_mut().map_or(0, |l| l.preferred(cx).w);
    let mut name = block
        .as_ref()
        .map(|(_, sh)| TextLabel::new(ID_DRIVE, Text::Owned(sh.name.clone()), TypeRole::Caption, FgRole::Secondary));
    let (side, bar_w) = (sc.px(DRIVE_ART), sc.px(DRIVE_BAR_W));
    let name_w = name.as_mut().map_or(0, |l| l.preferred(cx).w);
    let block_w = side + gap + name_w + gap + bar_w + gap;
    // What does not fit goes whole, before anything collides: the art, the name and the bar first, then the free text.
    let show_block = free_label.is_some() && name.is_some() && free_w + block_w <= room;
    let show_free = free_label.is_some() && (show_block || free_w <= room);
    me.laid_free = show_free;
    let mut edge = right;
    if let (true, Some(label)) = (show_free, free_label.as_mut()) {
        label.layout(cx, RectP { l: right - free_w, t: y, r: right, b: y + line });
        me.placed.free = RectP { l: right - free_w, t: y, r: right, b: y + line };
        edge = right - free_w;
        if let (true, Some((art, sh)), Some(mut name)) = (show_block, block, name.take()) {
            let bar = RectP::wh(edge - gap - bar_w, r.t + (r.h() - sc.px(4)) / 2, bar_w, sc.px(4));
            name.layout(cx, RectP { l: bar.l - gap - name_w, t: y, r: bar.l - gap, b: y + line });
            let art_r = RectP::wh(bar.l - gap - name_w - gap - side, r.t + (r.h() - side) / 2, side, side);
            edge = art_r.l;
            me.placed.drive = art_r.union(bar);
            me.drive = Some(DriveBlock { art, art_r, name, bar, used: sh.used });
        }
        edge -= sep_gap;
    }
    if let Some(l) = free_label {
        me.free_label = l;
    }
    // The left side ends before the right block and before the chip's backdrop.
    let limit = chip.map_or(edge, |c| edge.min(c.l - gap));
    let avail = (limit - x0).max(0);
    match notice {
        Some(n) => {
            let text_full = me.text.preferred(cx).w;
            let mut text_w = text_full.min(avail);
            me.action = n.action.map(|(label, act)| (Button::new(ID_ACTION, label, ButtonKind::Secondary), act));
            let (mut btn_w, mut btn_full) = (0, 0);
            if let Some((b, _)) = me.action.as_mut() {
                btn_full = b.preferred(cx).w;
                btn_w = btn_full.min(avail / 2);
                text_w = text_w.min((avail - btn_w - gap).max(0));
            }
            me.text.layout(cx, RectP { l: x0, t: y, r: x0 + text_w, b: y + line });
            let mut right_end = x0 + text_w;
            if let Some((b, _)) = me.action.as_mut() {
                let (bh, bx) = (sc.px(ACTION_H), x0 + text_w + gap);
                let by = r.t + (r.h() - bh) / 2;
                b.layout(cx, RectP { l: bx, t: by, r: bx + btn_w, b: by + bh });
                right_end = bx + btn_w;
            }
            me.placed.notice = RectP { l: x0, t: y, r: right_end, b: y + line };
            me.placed.notice_whole = text_w >= text_full && btn_w >= btn_full;
        }
        None => {
            me.action = None;
            me.selected =
                TextLabel::new(ID_SELECTED, Text::Owned(selected.clone()), TypeRole::Caption, FgRole::Primary);
            let iw = me.items.preferred(cx).w.min(avail);
            let items_r = RectP { l: x0, t: y, r: x0 + iw, b: y + line };
            me.items.layout(cx, items_r);
            me.placed.items = items_r;
            me.sep = RectP::EMPTY;
            if !selected.is_empty() {
                let sx = x0 + iw + sep_gap;
                let (sw, sh) = (sc.px(SEP_W).max(1), sc.px(SEP_H));
                let sep = RectP::wh(sx, r.t + (r.h() - sh) / 2, sw, sh);
                let lx = sep.r + sep_gap;
                let w = me.selected.preferred(cx).w;
                // The selection yields to the right block and to the chip: whole or not at all.
                if lx + w <= limit {
                    me.sep = sep;
                    me.sel_shown = true;
                    me.selected.layout(cx, RectP { l: lx, t: y, r: lx + w, b: y + line });
                    me.placed.selection = RectP { l: lx, t: y, r: lx + w, b: y + line };
                }
            }
        }
    }
}

/// The drive of a folder on a lettered drive, as the cache knows it.
fn open_drive(s: &FilesScreen, p: &WidePath) -> Option<DriveInfo> {
    let text = p.to_string_lossy();
    let b = text.as_bytes();
    if b.get(1) != Some(&b':') || !b.first()?.is_ascii_alphabetic() {
        return None;
    }
    let letter = b[0].to_ascii_uppercase();
    s.shared.drives.borrow().all().iter().find(|d| d.letter == letter).cloned()
}

pub fn paint(s: &FilesScreen, cx: &mut PaintCx) {
    let me = &s.status;
    if me.laid_free {
        me.free_label.paint(cx);
    }
    if let Some(d) = &me.drive {
        cx.image(&d.art, PointP { x: d.art_r.l, y: d.art_r.t }, d.art_r.w(), 255);
        d.name.paint(cx);
        let c = cx.tokens().color.clone();
        paint_capacity(cx, d.bar, d.used, if attention(d.used) { c.accent_attention } else { c.res_disk });
    }
    if me.notice.is_some() {
        me.text.paint(cx);
        if let Some((b, _)) = &me.action {
            b.paint(cx);
        }
        return;
    }
    me.items.paint(cx);
    if me.stats.selected > 0 && me.sel_shown {
        let c = cx.tokens().color.clone();
        cx.fill(me.sep, 0, Ink { a: SEP_ALPHA, ..c.fg_primary });
        me.selected.paint(cx);
    }
}

fn notice_timer() -> oled_ui::TimerId {
    window::timer(names::TIMER_NOTICE, TabId(0))
}

/// Shows the notice in place of the items for its hold or until Esc.
pub fn notice(s: &mut FilesScreen, cx: &mut EventCx, n: Notice) {
    oled_sys::log!("files: notice: {}", n.text);
    cx.set_timer(notice_timer(), n.hold_ms);
    s.status.notice = Some(n);
    s.status.serial += 1;
    cx.relayout();
}

/// The selection changed: the line counts it.
pub fn selection_changed(s: &mut FilesScreen, cx: &mut EventCx) {
    if refresh(s, true) {
        cx.relayout();
    }
}

fn clear_notice(s: &mut FilesScreen, cx: &mut EventCx) {
    cx.cancel_timer(notice_timer());
    s.status.notice = None;
    s.status.action = None;
    cx.relayout();
}

/// The notice's action button: a click on it runs on_notice_action with the notice's NoticeAct.
pub fn event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    let (b, act) = s.status.action.as_mut()?;
    let act = *act;
    match b.event(cx, ev) {
        Some(ButtonOut::Clicked) => {
            clear_notice(s, cx);
            Some(on_notice_action(s, cx, act))
        }
        None => None,
    }
}

/// Esc dismisses a notice first; true when one was showing.
pub fn on_escape(s: &mut FilesScreen, cx: &mut EventCx) -> bool {
    if s.status.notice.is_none() {
        return false;
    }
    clear_notice(s, cx);
    true
}

/// Timer kind 9: the hold is over.
pub fn on_notice_timer(s: &mut FilesScreen, cx: &mut EventCx) {
    if s.status.notice.is_some() {
        s.status.notice = None;
        s.status.action = None;
        cx.relayout();
    }
}

/// Retry -> window::cmd(Refresh); OpenInExplorer -> open::hand_off_current; Reopen -> notices::reopen; Rest ->
/// ops_ui::on_rest; Undo -> undo::undo_there and Redo -> undo::redo_there (the change it names, wherever it is);
/// OpenRecycleBin -> handoff::hand_off; Details -> ops_ui::flyout_open; HandOff -> handoff::open_held.
pub fn on_notice_action(s: &mut FilesScreen, cx: &mut EventCx, a: NoticeAct) -> Reply {
    match a {
        NoticeAct::Retry => match open::retry(s, cx) {
            Some(r) => r,
            None => window::cmd(s, cx, Cmd::Refresh),
        },
        NoticeAct::OpenInExplorer => open::hand_off_current(s, cx),
        NoticeAct::Reopen => notices::reopen(s, cx),
        NoticeAct::Rest(op) => ops_ui::on_rest(s, cx, op),
        NoticeAct::Undo(op) => crate::undo::undo_there(s, cx, op),
        NoticeAct::Redo(op) => crate::undo::redo_there(s, cx, op),
        NoticeAct::OpenRecycleBin => handoff::hand_off(s, cx, handoff::Target::RecycleBin, false),
        NoticeAct::Details(op) => ops_ui::flyout_open(s, cx, Some(op)),
        NoticeAct::HandOff => handoff::open_held(s, cx),
    }
}
