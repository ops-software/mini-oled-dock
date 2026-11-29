//! The details pane at the right of the list: the art and name of what is selected, its type, a few facts and the
//! buttons that open it. Nothing selected shows the open folder; several items show the first one's art, a count, the
//! files' total size and the types. Everything comes from the listing the window already holds: no content is read
//! and no code of others runs in this process. A program's or a shortcut's own icon is asked of the shell host at 48
//! px exactly and drawn at the size it came in, never enlarged.

use std::rc::Rc;

use oled_sys::i18n::S;
use oled_trust::frame::files::{CallKind, Gen, ItemRef, Location, ShellEvt, ShellReq};
use oled_ui::art::Art;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::{Align, ListModel, RowKey};
use oled_ui::node::{Node, NodeId, Role, Text};
use oled_ui::text::Trim;
use oled_ui::theme::Ink;
use oled_ui::widgets::{Button, ButtonKind, ButtonOut};
use oled_ui::{Event, EventCx, LayoutCx, PaintCx, PointP, RectP, Reply, Scale, TypeRole, UiLang, Widget, WidgetId};

use crate::format::{Fmt, LocalTime};
use crate::icons;
use crate::keys::Cmd;
use crate::listing::{TabId, WidePath};
use crate::model::{id_of, push_wtf8_lossy};
use crate::nav::Page;
use crate::services::ReqOwner;
use crate::shell::crumbs;
use crate::shell_client::ShellReply;
use crate::toolbar::place_name;
use crate::tr::{k, t, tf};
use crate::types::TypeNames;
use crate::window::FilesScreen;

/// Logical px: the pane's width, the window width below which it hides by itself, the padding, the card.
pub const PANE_W: i32 = 276;
pub const HIDE_BELOW: i32 = 960;
const PAD_X: i32 = 18;
const PAD_Y: i32 = 16;
const CARD_H: i32 = 150;
const CARD_R: i32 = 7;
const ART_PX: i32 = 64;
/// The Windows icon of a program or a shortcut, asked for at this size and never drawn larger.
pub const ICON_PX: i32 = 48;
const NAME_GAP: i32 = 14;
const KIND_GAP: i32 = 2;
const FACTS_GAP: i32 = 12;
const FACTS_PAD: i32 = 10;
const ROW_H: i32 = 24;
const BUTTONS_GAP: i32 = 16;
const BUTTON_GAP: i32 = 8;
const NAME_LINES: usize = 3;
const RIM_ALPHA: u32 = 20;
const KEY_GAP: i32 = 8;
const TYPES_SHOWN: usize = 3;
const TYPES_KEPT: usize = 16;

const ID_PRIMARY: WidgetId = WidgetId(400);
const ID_SECOND: WidgetId = WidgetId(401);
const ID_PANE: WidgetId = WidgetId(402);

/// The owner tab of the pane's icon request: no real tab has this id, so the table's own requests never see it as theirs.
pub const PANE_TAB: TabId = TabId(u32::MAX);

const ATTR_READONLY: u32 = 0x1;
const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_DIRECTORY: u32 = 0x10;

/// The size of the Windows icon request in device px: 48 logical px exactly.
pub fn icon_request_px(scale: Scale) -> u16 {
    u16::try_from(scale.px(ICON_PX)).unwrap_or(48)
}

/// The side an icon that came in at `got` px is drawn at when the slot is `slot` px: never larger than it came.
pub fn icon_draw_px(got: u32, slot: u32) -> u32 {
    got.min(slot)
}

/// Whether the pane is on: the saved choice, a folder page, and a window at least HIDE_BELOW wide (logical px).
pub fn visible(saved: bool, folder_page: bool, window_logical_w: i32) -> bool {
    saved && folder_page && window_logical_w >= HIDE_BELOW
}

/// What the buttons under the facts are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    None,
    /// Open and Open with.
    File,
    /// Open and Open in a new tab.
    Folder,
}

/// What the card draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    pub art: Art,
    /// The path whose own Windows icon is wanted (programs and shortcuts), when there is one.
    pub icon: Option<WidePath>,
    pub title: String,
    pub kind: String,
    pub facts: Vec<(String, String)>,
    pub buttons: Buttons,
}

/// One item as the listing holds it.
#[derive(Clone, Debug)]
pub struct ItemData {
    pub name: String,
    pub ext: Vec<u8>,
    pub is_dir: bool,
    pub attrs: u32,
    pub size: u64,
    pub mtime: i64,
    pub ctime: i64,
}

/// "None", or "Hidden, Read-only, System" for the bits that are set.
pub fn attrs_text(attrs: u32, lang: UiLang) -> String {
    let mut parts: Vec<Text> = Vec::new();
    for (bit, key) in [
        (ATTR_HIDDEN, k::FILES_PANE_ATTR_HIDDEN),
        (ATTR_READONLY, k::FILES_PANE_ATTR_READONLY),
        (ATTR_SYSTEM, k::FILES_PANE_ATTR_SYSTEM),
    ] {
        if attrs & bit != 0 {
            parts.push(t(key, lang));
        }
    }
    if parts.is_empty() {
        return t(k::FILES_PANE_ATTR_NONE, lang).into_owned();
    }
    parts.iter().map(|p| &**p).collect::<Vec<&str>>().join(", ")
}

fn fact(key: S, lang: UiLang, value: String) -> (String, String) {
    (t(key, lang).into_owned(), value)
}

/// The facts of one item: its size (files only), the times, the folder it is in and its attributes.
pub fn item_facts(it: &ItemData, parent: &str, fmt: &Fmt, now: LocalTime, lang: UiLang) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if !it.is_dir {
        rows.push(fact(k::FILES_PANE_SIZE, lang, fmt.size(it.size, false)));
    }
    rows.push(fact(k::FILES_PANE_MODIFIED, lang, fmt.modified(it.mtime, now, false)));
    rows.push(fact(k::FILES_PANE_CREATED, lang, fmt.modified(it.ctime, now, false)));
    rows.push(fact(k::FILES_PANE_FOLDER, lang, parent.to_string()));
    rows.push(fact(k::FILES_PANE_ATTRIBUTES, lang, attrs_text(it.attrs, lang)));
    rows
}

/// The facts of the open folder when nothing is selected: its items, when it changed, its drive and the room left.
pub fn folder_facts(
    items: u32,
    mtime: Option<i64>,
    drive: Option<(String, Option<u64>)>,
    fmt: &Fmt,
    now: LocalTime,
    lang: UiLang,
) -> Vec<(String, String)> {
    let mut rows = vec![fact(k::FILES_PANE_ITEMS, lang, fmt.count(u64::from(items)))];
    if let Some(ft) = mtime {
        rows.push(fact(k::FILES_PANE_MODIFIED, lang, fmt.modified(ft, now, false)));
    }
    if let Some((name, free)) = drive {
        let value = match free {
            Some(f) => {
                tf(k::FILES_PANE_DRIVE_FREE, lang, &[("name", &name), ("free", &fmt.size(f, false))]).into_owned()
            }
            None => name,
        };
        rows.push(fact(k::FILES_PANE_DRIVE, lang, value));
    }
    rows
}

/// What several selected items add up to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub count: usize,
    pub files: usize,
    pub folders: usize,
    pub bytes: u64,
    /// The type names in the order they were met, each once.
    pub kinds: Vec<String>,
}

/// The facts of several items: the files' total size (with the folders counted aside) and the types.
pub fn many_facts(tot: &Totals, fmt: &Fmt, lang: UiLang) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if tot.files > 0 {
        let size = fmt.size(tot.bytes, false);
        let value = match tot.folders {
            0 => size,
            1 => tf(k::FILES_PANE_PLUS_FOLDER, lang, &[("size", &size)]).into_owned(),
            n => tf(k::FILES_PANE_PLUS_FOLDERS, lang, &[("size", &size), ("n", &fmt.count(n as u64))]).into_owned(),
        };
        rows.push(fact(k::FILES_PANE_TOTAL_SIZE, lang, value));
    }
    let shown: Vec<&str> = tot.kinds.iter().take(TYPES_SHOWN).map(String::as_str).collect();
    let mut types = shown.join(", ");
    if tot.kinds.len() > TYPES_SHOWN {
        let more = (tot.kinds.len() - TYPES_SHOWN).to_string();
        types = tf(k::FILES_PANE_TYPES_MORE, lang, &[("list", &types), ("n", &more)]).into_owned();
    }
    rows.push(fact(k::FILES_PANE_TYPES, lang, types));
    rows
}

/// The name cut into at most `max_lines` lines that fit `max_w`: whole lines break at the last space when there is one,
/// else at the character; what is left after the last whole line goes on the last line as it is, for the painter to
/// shorten in the middle.
pub fn break_lines(name: &str, max_w: i32, width: &mut dyn FnMut(&str) -> i32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut rest = name;
    while !rest.is_empty() && lines.len() + 1 < max_lines {
        if width(rest) <= max_w {
            break;
        }
        let bounds: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let (mut lo, mut hi) = (0usize, bounds.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if width(&rest[..bounds[mid - 1]]) <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let fit = bounds.get(lo.max(1) - 1).copied().unwrap_or(rest.len());
        let cut = rest[..fit].rfind(' ').filter(|p| *p > 0).map_or(fit, |p| p + 1);
        lines.push(rest[..cut].trim_end().to_string());
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        lines.push(rest.to_string());
    }
    lines
}

/// The pane's state: where the last layout put things, the buttons and the Windows icon of the shown item.
pub struct Pane {
    shown: bool,
    rect: RectP,
    sep: RectP,
    laid: Laid,
    content: Option<Content>,
    primary: Button,
    second: Button,
    /// The Windows icon that came for `icon.0`.
    icon: Option<(WidePath, Rc<IconBitmap>)>,
    /// The path the host was asked about last, and the generation of that request while it is on the wire.
    asked: Option<WidePath>,
    flight: Option<Gen>,
    art: Option<(Art, u32, Rc<IconBitmap>)>,
    /// The open folder's time, by folder (read once per folder).
    folder_time: Option<(WidePath, Option<i64>)>,
    forced_time: Option<i64>,
}

#[derive(Default)]
struct Laid {
    card: RectP,
    art: Option<(Rc<IconBitmap>, PointP, i32)>,
    name: Vec<(String, RectP)>,
    kind: RectP,
    facts_sep: Option<(i32, i32, i32)>,
    rows: Vec<(RectP, RectP)>,
    primary: RectP,
    second: RectP,
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pane")
    }
}

impl Default for Pane {
    fn default() -> Pane {
        Pane::new()
    }
}

impl Pane {
    pub fn new() -> Pane {
        let e = || Text::Borrowed("");
        Pane {
            shown: false,
            rect: RectP::EMPTY,
            sep: RectP::EMPTY,
            laid: Laid::default(),
            content: None,
            primary: Button::new(ID_PRIMARY, e(), ButtonKind::Primary),
            second: Button::new(ID_SECOND, e(), ButtonKind::Plate),
            icon: None,
            asked: None,
            flight: None,
            art: None,
            folder_time: None,
            forced_time: None,
        }
    }

    /// Whether the last layout showed the pane, and where.
    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn rect(&self) -> RectP {
        self.rect
    }

    /// What the last layout drew (tests and scenes read it).
    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// The button rects of the last layout: the primary one and the second (empty when absent).
    pub fn button_rects(&self) -> (RectP, RectP) {
        (self.laid.primary, self.laid.second)
    }

    /// The primary button's node: where F6 puts the keyboard. None when the pane has no button.
    pub fn focus_node(&self) -> Option<NodeId> {
        (!self.laid.primary.is_empty()).then(|| self.primary.node_id())
    }

    /// The path whose Windows icon the pane waits for, if any.
    pub fn wants_icon(&self) -> Option<&WidePath> {
        let want = self.content.as_ref()?.icon.as_ref()?;
        (self.icon.as_ref().is_none_or(|(p, _)| p != want)).then_some(want)
    }

    /// For scenes and tests: the time of the open folder, in place of the file system's.
    pub fn force_folder_time(&mut self, ft: Option<i64>) {
        self.forced_time = ft;
    }

    /// For scenes and tests: hands the pane a Windows icon as the host would.
    pub fn set_icon(&mut self, path: WidePath, px: u16, bgra: &[u8]) -> bool {
        let n = usize::from(px) * usize::from(px);
        if px == 0 || bgra.len() < n * 4 {
            return false;
        }
        let pixels: Vec<u32> =
            bgra.chunks_exact(4).take(n).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        self.icon = Some((path, Rc::new(IconBitmap { width: u32::from(px), height: u32::from(px), pixels })));
        true
    }

    /// The side the Windows icon is drawn at now (0: none), for tests.
    pub fn icon_side(&self) -> u32 {
        self.laid.art.as_ref().map_or(0, |(_, _, side)| *side as u32)
    }
}

/// The Windows icon the pane shows, if it is the one of the item shown.
fn own_icon<'a>(pane: &'a Pane, c: &Content) -> Option<&'a Rc<IconBitmap>> {
    let (p, img) = pane.icon.as_ref()?;
    (c.icon.as_ref() == Some(p)).then_some(img)
}

fn type_name(shared: &crate::window::Shared, it: &ItemData, lang: UiLang) -> String {
    if it.is_dir {
        return t(k::FILES_PANE_TYPE_FOLDER, lang).into_owned();
    }
    match if it.ext.is_empty() { None } else { shared.types.get(&it.ext) } {
        Some(n) => n.to_string(),
        None => TypeNames::fallback(&it.ext, lang),
    }
}

fn item_of(m: &crate::model::FilesTable, key: RowKey) -> Option<ItemData> {
    let id = id_of(key);
    let listing = m.listing();
    let e = listing.entry(id)?;
    let mut name = String::new();
    push_wtf8_lossy(&mut name, listing.name(id)?);
    Some(ItemData {
        name,
        ext: listing.ext(id).unwrap_or_default().to_ascii_lowercase(),
        is_dir: e.attrs & ATTR_DIRECTORY != 0,
        attrs: e.attrs,
        size: e.size,
        mtime: e.mtime,
        ctime: e.ctime,
    })
}

/// The drive of a folder on a lettered drive, as the cache knows it: its title and free bytes.
fn drive_of(s: &FilesScreen, p: &WidePath, lang: UiLang) -> Option<(String, Option<u64>)> {
    let text = p.to_string_lossy();
    let b = text.as_bytes();
    if b.get(1) != Some(&b':') || !b.first()?.is_ascii_alphabetic() {
        return None;
    }
    let letter = b[0].to_ascii_uppercase();
    let drives = s.shared.drives.borrow();
    let d = drives.all().iter().find(|d| d.letter == letter)?;
    Some((crate::sidebar::drive_title(d, lang), d.free))
}

/// The time the file system holds for a folder (one read per folder; a path that cannot be read has none).
fn read_folder_time(p: &WidePath) -> Option<i64> {
    use std::os::windows::fs::MetadataExt;
    let md = std::fs::metadata(std::path::PathBuf::from(p.to_string_lossy())).ok()?;
    i64::try_from(md.last_write_time()).ok().filter(|t| *t > 0)
}

/// What the pane shows for the window now.
pub fn gather(s: &mut FilesScreen, lang: UiLang) -> Content {
    let fmt = s.shared.fmt.borrow().clone();
    let now = s.shared.services.clock.local_now();
    let here = s.tabs.active().nav.location().clone();
    let folder_name = place_name(&here, lang);
    let (selected, first_key, tot, first, dir) = {
        let table = &s.tabs.active().table;
        let m = table.model();
        let sel = table.selection();
        let n = sel.count(ListModel::len(m));
        let mut first_key: Option<RowKey> = None;
        let mut tot = Totals { count: n, ..Totals::default() };
        let mut first: Option<ItemData> = None;
        if n > 0 {
            sel.for_each(m, &mut |_, key| {
                let Some(it) = item_of(m, key) else { return };
                if first_key.is_none() {
                    first_key = Some(key);
                }
                if it.is_dir {
                    tot.folders += 1;
                } else {
                    tot.files += 1;
                    tot.bytes += it.size;
                }
                if n > 1 && tot.kinds.len() < TYPES_KEPT {
                    let name = type_name(&s.shared, &it, lang);
                    if !tot.kinds.contains(&name) {
                        tot.kinds.push(name);
                    }
                }
                if first.is_none() {
                    first = Some(it);
                }
            });
        }
        (n, first_key, tot, first, m.listing().dir().clone())
    };
    let known = s.shared.known.borrow().clone();
    let drives = s.shared.drives.borrow().all().to_vec();
    let path_of = |key: RowKey| s.tabs.active().table.model().path_of(key);
    let single = match (first, first_key) {
        (Some(it), Some(key)) if selected > 0 => Some((it, key)),
        _ => None,
    };
    let Some((it, key)) = single else {
        let art = icons::location_art(&here, &known, &drives);
        let mtime = folder_time(s, &dir);
        let drive = drive_of(s, &dir, lang);
        let items = ListModel::len(s.tabs.active().table.model()) as u32;
        return Content {
            art,
            icon: None,
            title: folder_name,
            kind: t(k::FILES_PANE_TYPE_FOLDER, lang).into_owned(),
            facts: folder_facts(items, mtime, drive, &fmt, now, lang),
            buttons: Buttons::None,
        };
    };
    let path = path_of(key);
    let art = if it.is_dir {
        path.as_ref().map_or(Art::Folder, |p| icons::place_art(p, &known, &drives))
    } else {
        icons::file_art(&it.ext)
    };
    if selected > 1 {
        let title = tf(k::FILES_PANE_SELECTED, lang, &[("n", &fmt.count(selected as u64))]).into_owned();
        return Content {
            art,
            icon: None,
            title,
            kind: String::new(),
            facts: many_facts(&tot, &fmt, lang),
            buttons: Buttons::None,
        };
    }
    let icon = path.filter(|p| {
        !it.is_dir
            && icons::wants_item_icon(&it.ext, it.attrs, p.units())
            && !s.shared.services.shell.disabled(CallKind::Icon, &crumbs::ext_of(p))
    });
    Content {
        art,
        icon,
        title: it.name.clone(),
        kind: type_name(&s.shared, &it, lang),
        facts: item_facts(&it, &folder_name, &fmt, now, lang),
        buttons: if it.is_dir { Buttons::Folder } else { Buttons::File },
    }
}

fn folder_time(s: &mut FilesScreen, dir: &WidePath) -> Option<i64> {
    if let Some(ft) = s.pane.forced_time {
        return Some(ft);
    }
    if let Some((d, ft)) = &s.pane.folder_time {
        if d == dir {
            return *ft;
        }
    }
    let ft = read_folder_time(dir);
    s.pane.folder_time = Some((dir.clone(), ft));
    ft
}

/// The pane's place at the right of `body`; returns the rest for the list. A hidden pane leaves `body` whole.
pub fn layout(s: &mut FilesScreen, cx: &mut LayoutCx, body: RectP, window_w: i32) -> RectP {
    let page = s.tabs.active().nav.page();
    let folder_page =
        matches!(page, Page::Listing | Page::Empty | Page::Loading { .. } | Page::Busy | Page::StillLoading)
            && matches!(s.tabs.active().nav.location(), Location::Fs(_));
    let saved = s.shared.opts.borrow().details_pane;
    let on = visible(saved, folder_page, cx.scale().logical(window_w));
    s.pane.shown = on;
    s.pane.laid = Laid::default();
    s.pane.content = None;
    if !on {
        s.pane.rect = RectP::EMPTY;
        s.pane.sep = RectP::EMPTY;
        return body;
    }
    let w = cx.px(PANE_W).min(body.w());
    let rect = RectP { l: body.r - w, ..body };
    let sep_w = cx.px(1).max(1);
    s.pane.rect = rect;
    s.pane.sep = RectP { r: rect.l + sep_w, ..rect };
    let lang = s.shared.lang.get();
    let content = gather(s, lang);
    lay_out(s, cx, rect, &content);
    s.pane.content = Some(content);
    RectP { r: rect.l, ..body }
}

fn lay_out(s: &mut FilesScreen, cx: &mut LayoutCx, rect: RectP, c: &Content) {
    let lang = s.shared.lang.get();
    let sep_w = cx.px(1).max(1);
    // The pane's node goes first: the buttons laid out after it are on top of it for the pointer.
    cx.push(Node::new(NodeId::new(ID_PANE, 0), Role::Pane, rect).label(t(k::FILES_PANE_NAME, lang)).description(
        Text::Owned(if c.kind.is_empty() { c.title.clone() } else { format!("{}, {}", c.title, c.kind) }),
    ));
    let inner = RectP {
        l: rect.l + sep_w + cx.px(PAD_X) - sep_w,
        r: rect.r - cx.px(PAD_X),
        t: rect.t + cx.px(PAD_Y),
        b: rect.b,
    };
    let mut laid = Laid::default();
    // The card, with the art or the Windows icon centred in it.
    let card = RectP { b: inner.t + cx.px(CARD_H), ..inner };
    laid.card = card;
    let device = |v: i32| u32::try_from(cx.px(v)).unwrap_or(0);
    let own = own_icon(&s.pane, c).cloned();
    let (img, side) = match own {
        Some(img) => {
            let side = i32::try_from(icon_draw_px(img.width, device(ICON_PX))).unwrap_or(0);
            (Some(img), side)
        }
        None => {
            let px = device(ART_PX);
            let cached = s.pane.art.as_ref().filter(|(a, p, _)| *a == c.art && *p == px).map(|(_, _, i)| Rc::clone(i));
            let img = cached.unwrap_or_else(|| {
                let made = s.art.shared(c.art, px);
                s.pane.art = Some((c.art, px, Rc::clone(&made)));
                made
            });
            (Some(img), i32::try_from(px).unwrap_or(0))
        }
    };
    if let Some(img) = img {
        let side = side.min(card.w()).min(card.h());
        let at = PointP { x: card.l + (card.w() - side) / 2, y: card.t + (card.h() - side) / 2 };
        laid.art = Some((img, at, side));
    }
    // The name: up to three lines, the last shortened in the middle.
    let mut y = card.b + cx.px(NAME_GAP);
    let role = TypeRole::Subtitle;
    let line_h = cx.px(role.spec().line);
    let font = cx.font(role);
    let lines = break_lines(&c.title, inner.w(), &mut |text| cx.text().width(text, font), NAME_LINES);
    for line in lines {
        let r = RectP { l: inner.l, r: inner.r, t: y, b: y + line_h };
        laid.name.push((line, r));
        y += line_h;
    }
    y += cx.px(KIND_GAP);
    if !c.kind.is_empty() {
        let h = cx.px(TypeRole::Caption.spec().line);
        laid.kind = RectP { l: inner.l, r: inner.r, t: y, b: y + h };
        y += h;
    }
    // The facts: a rule above, padding, rows of 24.
    y += cx.px(FACTS_GAP);
    laid.facts_sep = Some((inner.l, inner.r, y));
    y += cx.px(FACTS_PAD);
    let row_h = cx.px(ROW_H);
    let cap_font = cx.font(TypeRole::Caption);
    for (key, _) in &c.facts {
        let kw = cx.text().width(key, cap_font).min(inner.w());
        let key_r = RectP { l: inner.l, r: inner.l + kw, t: y, b: y + row_h };
        let val_r = RectP { l: (inner.l + kw + cx.px(KEY_GAP)).min(inner.r), r: inner.r, t: y, b: y + row_h };
        laid.rows.push((key_r, val_r));
        y += row_h;
    }
    // The buttons.
    let (primary, second) = (&mut s.pane.primary, &mut s.pane.second);
    if c.buttons != Buttons::None {
        y += cx.px(BUTTONS_GAP);
        let h = cx.px(cx.tokens().size.click_h);
        let gap = cx.px(BUTTON_GAP);
        primary.set_label(t(k::FILES_MENU_OPEN, lang));
        *second = match c.buttons {
            Buttons::Folder => Button::new(ID_SECOND, t(k::FILES_MENU_OPEN_NEW_TAB, lang), ButtonKind::Plate),
            _ => Button::new(ID_SECOND, t(k::FILES_PANE_OPEN_WITH, lang), ButtonKind::Plate).with_chevron(),
        };
        let second_w = second.preferred(cx).w;
        let min_primary = cx.px(88);
        if c.buttons == Buttons::Folder && second_w + gap + min_primary > inner.w() {
            laid.primary = RectP { l: inner.l, r: inner.r, t: y, b: y + h };
            laid.second = RectP { l: inner.l, r: inner.r, t: y + h + gap, b: y + 2 * h + gap };
        } else {
            let sw = second_w.min(inner.w() - gap - min_primary);
            laid.second = RectP { l: inner.r - sw, r: inner.r, t: y, b: y + h };
            laid.primary = RectP { l: inner.l, r: laid.second.l - gap, t: y, b: y + h };
        }
        primary.layout(cx, laid.primary);
        second.layout(cx, laid.second);
    }
    s.pane.laid = laid;
}

/// The pane, the separator on its left and the buttons.
pub fn paint(s: &FilesScreen, cx: &mut PaintCx) {
    let p = &s.pane;
    let Some(c) = p.content.as_ref().filter(|_| p.shown) else { return };
    let tk = cx.tokens().color.clone();
    let hot = if cx.tokens().high_contrast { tk.fg_primary } else { tk.fg_hot };
    let rim = Ink { a: RIM_ALPHA, ..tk.fg_primary };
    let one = cx.px(1).max(1);
    let (rect, sep) = (p.rect, p.sep);
    let laid = &p.laid;
    let (primary, second) = (&p.primary, &p.second);
    cx.with_clip(rect, &mut |cx| {
        cx.fill(sep, 0, tk.separator);
        cx.stroke(laid.card, cx.px(CARD_R), one, rim);
        if let Some((img, at, side)) = &laid.art {
            cx.image(img, *at, *side, 255);
        }
        let last = laid.name.len().saturating_sub(1);
        for (i, (line, r)) in laid.name.iter().enumerate() {
            let trim = if i == last { Trim::Middle { tail: 10 } } else { Trim::None };
            cx.text_in(line, TypeRole::Subtitle, *r, Align::Start, trim, hot);
        }
        if !c.kind.is_empty() {
            cx.text_in(&c.kind, TypeRole::Caption, laid.kind, Align::Start, Trim::End, tk.fg_secondary);
        }
        if let Some((l, r, y)) = laid.facts_sep {
            cx.fill(RectP { l, r, t: y, b: y + one }, 0, tk.separator);
        }
        for ((key, value), (key_r, val_r)) in c.facts.iter().zip(&laid.rows) {
            cx.text_in(key, TypeRole::Caption, *key_r, Align::Start, Trim::End, tk.fg_tertiary);
            cx.text_in(value, TypeRole::Caption, *val_r, Align::End, Trim::End, tk.fg_primary);
        }
        if !laid.primary.is_empty() {
            primary.paint(cx);
            second.paint(cx);
        }
    });
}

/// The buttons' clicks: Open, and Open with (the system's choice) or Open in a new tab.
pub fn event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    if !s.pane.shown || s.pane.laid.primary.is_empty() {
        return None;
    }
    if let Some(ButtonOut::Clicked) = s.pane.primary.event(cx, ev) {
        return Some(crate::keys::run(s, cx, Cmd::Open));
    }
    if let Some(ButtonOut::Clicked) = s.pane.second.event(cx, ev) {
        let folder = matches!(s.pane.content.as_ref().map(|c| c.buttons), Some(Buttons::Folder));
        return Some(if folder {
            crate::keys::run(s, cx, Cmd::OpenNewTab)
        } else {
            crate::menu::on_pick(s, cx, oled_ui::CommandId(crate::menu::pick::OPEN_WITH))
        });
    }
    None
}

/// Alt+Shift+P and the Details button: the saved choice flips, in every window.
pub fn cmd(s: &mut FilesScreen, _cx: &mut EventCx, c: Cmd) -> Reply {
    if c != Cmd::DetailsPane {
        return Reply::None;
    }
    let on = !s.shared.opts.borrow().details_pane;
    s.shared.services.options.modify(&mut |o| o.details_pane = on);
    let now = s.shared.services.options.get();
    *s.shared.opts.borrow_mut() = now;
    crate::window::bump_all(&s.shared);
    Reply::Relayout
}

/// Whether the pane is on for a window `window_w` logical px wide, as the Details button shows it.
pub fn is_on(s: &FilesScreen, window_w: i32) -> bool {
    let page = s.tabs.active().nav.page();
    let folder_page =
        matches!(page, Page::Listing | Page::Empty | Page::Loading { .. } | Page::Busy | Page::StillLoading)
            && matches!(s.tabs.active().nav.location(), Location::Fs(_));
    visible(s.shared.opts.borrow().details_pane, folder_page, window_w)
}

/// After a layout: asks the shell host for the Windows icon of the item shown, once per item. Nothing before the first
/// frame or before the host is warm (the rows' own requests wait the same way).
pub fn ask_icon(s: &mut FilesScreen, px: u16) {
    let shared = Rc::clone(&s.shared);
    if !shared.first_frame_done.get() || !shared.host_warm.get() {
        return;
    }
    let Some(path) = s.pane.wants_icon().cloned() else { return };
    if s.pane.asked.as_ref() == Some(&path) {
        return;
    }
    let gen = Gen(shared.next_req.get() + 1);
    shared.next_req.set(gen.0);
    let shell = &shared.services.shell;
    let req = shell.next_req();
    shared.req_owner.borrow_mut().insert(req, ReqOwner::Icons { win: s.win, tab: PANE_TAB, gen });
    shell.request(ShellReq::Icons { req, gen, items: vec![ItemRef::Path(path.clone())], px });
    s.pane.asked = Some(path);
    s.pane.flight = Some(gen);
}

/// A reply of the pane's own Icons request.
pub fn on_icon_reply(s: &mut FilesScreen, cx: &mut EventCx, owner: ReqOwner, reply: &ShellReply) {
    let ReqOwner::Icons { gen, .. } = owner else { return };
    if s.pane.flight != Some(gen) {
        return;
    }
    match reply {
        ShellReply::Evt(ShellEvt::Icon { gen: g, px, .. }) if *g == gen => {
            if px.w == 0 || px.w != px.h {
                return;
            }
            if let Some(path) = s.pane.asked.clone() {
                if s.pane.set_icon(path, px.w, &px.bgra[..]) {
                    cx.relayout();
                }
            }
        }
        ShellReply::Evt(ShellEvt::ReqDone { .. } | ShellEvt::Failed { .. }) | ShellReply::Fallback { .. } => {
            s.pane.flight = None;
        }
        ShellReply::Evt(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en() -> UiLang {
        UiLang::EN
    }

    fn it() -> UiLang {
        UiLang::IT
    }

    fn at() -> LocalTime {
        LocalTime { year: 2026, month: 11, day: 21, hour: 14, minute: 40 }
    }

    fn doc() -> ItemData {
        ItemData {
            name: "report.docx".into(),
            ext: b"docx".to_vec(),
            is_dir: false,
            attrs: 0x20,
            size: 1_240_000,
            mtime: crate::fakes::FT_2026_11_21,
            ctime: crate::fakes::FT_2026_11_21 - 864_000_000_000,
        }
    }

    #[test]
    fn attributes_name_the_bits_in_both_languages() {
        assert_eq!(attrs_text(0x20, en()), "None");
        assert_eq!(attrs_text(0x20, it()), "Nessuno");
        assert_eq!(attrs_text(ATTR_HIDDEN | ATTR_READONLY | 0x20, en()), "Hidden, Read-only");
        assert_eq!(attrs_text(ATTR_HIDDEN | ATTR_READONLY, it()), "Nascosto, Sola lettura");
        assert_eq!(attrs_text(ATTR_SYSTEM, it()), "Sistema");
    }

    #[test]
    fn a_file_has_five_facts_a_folder_four() {
        let f = item_facts(&doc(), "Projects", &Fmt::fixed_en(), at(), en());
        let keys: Vec<&str> = f.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(keys, ["Size", "Last modified", "Created", "Folder", "Attributes"]);
        assert_eq!(f[3].1, "Projects");
        let f = item_facts(&doc(), "Progetti", &Fmt::fixed_it(), at(), it());
        let keys: Vec<&str> = f.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(keys, ["Dimensione", "Ultima modifica", "Creato", "Cartella", "Attributi"]);
        let dir = ItemData { is_dir: true, ..doc() };
        let f = item_facts(&dir, "Progetti", &Fmt::fixed_it(), at(), it());
        assert_eq!(f.len(), 4, "a folder has no size here");
        assert_eq!(f[0].0, "Ultima modifica");
    }

    #[test]
    fn the_open_folder_says_its_items_time_and_drive() {
        let f = folder_facts(
            15,
            Some(crate::fakes::FT_2026_11_21),
            Some(("System (C:)".into(), Some(412_000_000_000))),
            &Fmt::fixed_en(),
            at(),
            en(),
        );
        let keys: Vec<&str> = f.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(keys, ["Items", "Last modified", "Drive"]);
        assert_eq!(f[0].1, "15");
        assert!(f[2].1.starts_with("System (C:), ") && f[2].1.ends_with(" free"), "{}", f[2].1);
        let f = folder_facts(1, None, None, &Fmt::fixed_it(), at(), it());
        assert_eq!(f.len(), 1, "a time or a drive that is not known leaves its row out");
        assert_eq!(f[0].0, "Elementi");
    }

    #[test]
    fn several_items_add_up_files_and_name_the_folders_aside() {
        let tot = Totals {
            count: 4,
            files: 2,
            folders: 2,
            bytes: 3_000_000,
            kinds: vec!["Folder".into(), "PDF File".into()],
        };
        let f = many_facts(&tot, &Fmt::fixed_en(), en());
        assert_eq!((f[0].0.as_str(), f[1].0.as_str()), ("Total size", "Types"));
        assert!(f[0].1.ends_with(", plus 2 folders"), "{}", f[0].1);
        let f = many_facts(&tot, &Fmt::fixed_it(), it());
        assert!(f[0].1.ends_with(", più 2 cartelle"), "{}", f[0].1);
        assert_eq!(f[1].1, "Folder, PDF File");
        let one = Totals { folders: 1, ..tot.clone() };
        assert!(many_facts(&one, &Fmt::fixed_it(), it())[0].1.ends_with(", più 1 cartella"));
        let only = Totals { files: 0, bytes: 0, folders: 3, count: 3, kinds: vec!["Cartella".into()] };
        let f = many_facts(&only, &Fmt::fixed_it(), it());
        assert_eq!(f.len(), 1, "folders have no total size");
        let kinds: Vec<String> = (0..5).map(|i| format!("T{i}")).collect();
        let many = Totals { kinds, files: 5, count: 5, ..Totals::default() };
        assert_eq!(many_facts(&many, &Fmt::fixed_en(), en())[1].1, "T0, T1, T2 and 2 more");
    }

    fn width(s: &str) -> i32 {
        s.chars().count() as i32
    }

    #[test]
    fn a_long_name_takes_three_lines_and_leaves_the_rest_for_the_middle_ellipsis() {
        let name = "contract draft for the apartment on the long street 07 with all the annexes and the signatures of everyone.docx";
        let lines = break_lines(name, 20, &mut |s| width(s), 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].chars().count() <= 20 && lines[1].chars().count() <= 20);
        assert!(lines[2].chars().count() > 20, "the last line keeps what is left for the painter to shorten");
        assert_eq!(break_lines("short.txt", 20, &mut |s| width(s), 3), ["short.txt"]);
        let one_word = "x".repeat(50);
        let lines = break_lines(&one_word, 20, &mut |s| width(s), 3);
        assert_eq!((lines[0].len(), lines[1].len(), lines[2].len()), (20, 20, 10));
        assert!(break_lines("", 20, &mut |s| width(s), 3).is_empty());
    }

    #[test]
    fn the_windows_icon_is_asked_at_48_logical_px_and_never_enlarged() {
        assert_eq!(icon_request_px(Scale { dpi: 96 }), 48);
        assert_eq!(icon_request_px(Scale { dpi: 144 }), 72);
        assert_eq!(icon_request_px(Scale { dpi: 192 }), 96);
        assert_eq!(icon_draw_px(48, 48), 48);
        assert_eq!(icon_draw_px(32, 48), 32, "a smaller icon stays as small as it came");
        assert_eq!(icon_draw_px(256, 48), 48);
    }

    #[test]
    fn the_pane_hides_under_960_and_on_pages_without_a_folder() {
        assert!(visible(true, true, 960));
        assert!(!visible(true, true, 959));
        assert!(!visible(false, true, 1600));
        assert!(!visible(true, false, 1600));
    }
}
