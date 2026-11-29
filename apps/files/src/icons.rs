//! Icons (P3-files-app 2.2; FB-OPEN fills it, F2.2): our colour art for folders, known folders, drives, places and the
//! file families, drawn from the first frame; Windows' icons for the rest: class icons through ClassIcons, and item
//! icons (programs, icon files, shortcuts) from the shell host for the visible rows only. The table's icon table is
//! written only through FilesTable::set_icon.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use oled_trust::frame::files::{CallKind, Gen, ItemRef, Location, ShellEvt, ShellReq};
use oled_ui::art::{compose, family_of_ext, Art, Family};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::ListModel;
use oled_ui::theme::HcColors;
use oled_ui::{EventCx, Scale, Tokens};

use crate::decor::cache::IconRef;
use crate::drives::{DriveInfo, DriveKind};
use crate::knownfolders::{KnownFolders, KnownName};
use crate::listing::{EntryId, TabId, WidePath};
use crate::model::{id_of, IconKey};
use crate::services::ReqOwner;
use crate::shell::crumbs;
use crate::shell::images::{LINK_EXT, OWN_ICON_EXTS};
use crate::shell_client::ShellReply;
use crate::window::{FilesScreen, Shared};

/// Logical px of the art in rows, sidebar entries, tabs and Home's rows; and on Home's tiles.
pub const ART_S: i32 = oled_ui::tokens::ICON_S;
pub const ART_L: i32 = 32;

/// How many arts there are (art_index's range).
pub const ART_COUNT: usize = 29;

/// A dense index of every art, for the book's cells.
pub fn art_index(a: Art) -> usize {
    match a {
        Art::Folder => 0,
        Art::Desktop => 1,
        Art::Downloads => 2,
        Art::Documents => 3,
        Art::Pictures => 4,
        Art::Music => 5,
        Art::Videos => 6,
        Art::Home => 7,
        Art::ThisPc => 8,
        Art::DriveSystem => 9,
        Art::DriveFixed => 10,
        Art::DriveRemovable => 11,
        Art::DriveNetwork => 12,
        Art::RecycleBin => 13,
        Art::File(f) => {
            14 + match f {
                Family::Document => 0,
                Family::Pdf => 1,
                Family::Sheet => 2,
                Family::Presentation => 3,
                Family::Image => 4,
                Family::Audio => 5,
                Family::Video => 6,
                Family::Archive => 7,
                Family::Text => 8,
            }
        }
        Art::FileGeneric => 23,
        Art::Program => 24,
        Art::ProcWindows => 25,
        Art::ProcService => 26,
        Art::ProcHardware => 27,
        Art::ProcPending => 28,
    }
}

/// Every art in art_index order.
const ARTS: [Art; ART_COUNT] = [
    Art::Folder,
    Art::Desktop,
    Art::Downloads,
    Art::Documents,
    Art::Pictures,
    Art::Music,
    Art::Videos,
    Art::Home,
    Art::ThisPc,
    Art::DriveSystem,
    Art::DriveFixed,
    Art::DriveRemovable,
    Art::DriveNetwork,
    Art::RecycleBin,
    Art::File(Family::Document),
    Art::File(Family::Pdf),
    Art::File(Family::Sheet),
    Art::File(Family::Presentation),
    Art::File(Family::Image),
    Art::File(Family::Audio),
    Art::File(Family::Video),
    Art::File(Family::Archive),
    Art::File(Family::Text),
    Art::FileGeneric,
    Art::Program,
    Art::ProcWindows,
    Art::ProcService,
    Art::ProcHardware,
    Art::ProcPending,
];

/// The art of an index of art_index.
pub fn art_at(i: usize) -> Option<Art> {
    ARTS.get(i).copied()
}

/// What a window's art depends on: the device px of its two sizes and the high-contrast colours. Never the accent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtKey {
    pub small: u32,
    pub large: u32,
    pub hc: Option<HcColors>,
}

impl ArtKey {
    /// The key of a window at `scale` with `tokens` (under high contrast the art takes the window's two colours).
    pub fn of(scale: Scale, tokens: &Tokens) -> ArtKey {
        let c = &tokens.color;
        let hc = tokens.high_contrast.then_some(HcColors {
            window: c.bg.rgb,
            window_text: c.fg_primary.rgb,
            highlight: c.fill_selected.rgb,
            highlight_text: c.fg_hot.rgb,
            gray_text: c.fg_disabled.rgb,
        });
        let px = |v: i32| u32::try_from(scale.px(v)).unwrap_or(0);
        ArtKey { small: px(ART_S), large: px(ART_L), hc }
    }
}

/// A window's art: each piece composed on first use, once per (art, device px, high contrast), and shared with the
/// window's tables, which read it through a shared reference. A DPI or high-contrast change replaces the whole book
/// (ArtBook::new with the new key): nothing composed for the old key survives. At most two entries per art.
pub struct ArtBook {
    key: ArtKey,
    small: [OnceCell<Rc<IconBitmap>>; ART_COUNT],
    large: [OnceCell<Rc<IconBitmap>>; ART_COUNT],
}

impl std::fmt::Debug for ArtBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ArtBook({:?}, {} composed)", self.key, self.len())
    }
}

impl ArtBook {
    pub fn new(key: ArtKey) -> ArtBook {
        ArtBook {
            key,
            small: std::array::from_fn(|_| OnceCell::new()),
            large: std::array::from_fn(|_| OnceCell::new()),
        }
    }

    /// A book before the window's first layout (sizes 0: it composes nothing visible).
    pub fn empty() -> ArtBook {
        ArtBook::new(ArtKey { small: 0, large: 0, hc: None })
    }

    pub fn key(&self) -> ArtKey {
        self.key
    }

    /// Pieces composed so far.
    pub fn len(&self) -> usize {
        self.small.iter().chain(&self.large).filter(|c| c.get().is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn cell(&self, art: Art, device_px: u32) -> Option<&OnceCell<Rc<IconBitmap>>> {
        let i = art_index(art);
        if device_px == self.key.small {
            self.small.get(i)
        } else if device_px == self.key.large {
            self.large.get(i)
        } else {
            None
        }
    }

    /// The art at one of the book's two sizes; None at any other size.
    pub fn image(&self, art: Art, device_px: u32) -> Option<&IconBitmap> {
        let cell = self.cell(art, device_px)?;
        Some(cell.get_or_init(|| Rc::new(compose(art, device_px, self.key.hc.as_ref()))))
    }

    /// The art at the small size (rows, entries, tabs).
    pub fn small(&self, art: Art) -> &IconBitmap {
        let i = art_index(art).min(ART_COUNT - 1);
        self.small[i].get_or_init(|| Rc::new(compose(art, self.key.small, self.key.hc.as_ref())))
    }

    /// A shared handle of the art for a widget that keeps one (a tab, a sidebar entry); a size the book does not keep
    /// is composed for this caller alone.
    pub fn shared(&self, art: Art, device_px: u32) -> Rc<IconBitmap> {
        match self.cell(art, device_px) {
            Some(c) => Rc::clone(c.get_or_init(|| Rc::new(compose(art, device_px, self.key.hc.as_ref())))),
            None => Rc::new(compose(art, device_px, self.key.hc.as_ref())),
        }
    }
}

/// A family of the art, by the lower-case extension.
fn family_of(ext: &[u8]) -> Option<Family> {
    std::str::from_utf8(ext).ok().filter(|e| !e.is_empty()).and_then(family_of_ext)
}

/// Programs: their own icon from the shell host, the program art until it comes (and if it never does).
fn is_program(ext: &[u8]) -> bool {
    ext.eq_ignore_ascii_case(b"exe") || ext.eq_ignore_ascii_case(b"scr")
}

/// What a file of extension `ext` draws until a Windows icon arrives, and if none does: its family's art, the program
/// art for exe and scr, the generic page for everything else.
pub fn file_art(ext: &[u8]) -> Art {
    match family_of(ext) {
        Some(f) => Art::File(f),
        None if is_program(ext) => Art::Program,
        None => Art::FileGeneric,
    }
}

/// Whether the class icon of `ext` is wanted: never for a family of the art (its art is the icon), for a program (its
/// own icon or the program art) nor for a file without an extension (the class of no extension can come back as a
/// folder's icon: such a file keeps the generic page); for every other extension.
pub fn wants_class_icon(ext: &[u8]) -> bool {
    !ext.is_empty() && family_of(ext).is_none() && !is_program(ext)
}

/// The art of a drive root: the drive holding the Windows folder, a removable drive, a network drive; any other is a
/// fixed drive.
pub fn drive_art(kind: DriveKind, letter: u8, system: Option<u8>) -> Art {
    match kind {
        DriveKind::Removable => Art::DriveRemovable,
        DriveKind::Network => Art::DriveNetwork,
        _ if system == Some(letter.to_ascii_uppercase()) => Art::DriveSystem,
        _ => Art::DriveFixed,
    }
}

/// The art of the folder at `p`: a drive root by its drive's kind (a drive the scan has not reported yet counts as
/// fixed), a share's root the network drive, a known folder its own (by path, never by name), any other the folder.
pub fn place_art(p: &WidePath, known: &KnownFolders, drives: &[DriveInfo]) -> Art {
    if p.is_root() {
        if p.is_unc() {
            return Art::DriveNetwork;
        }
        let letter = p.units().first().and_then(|u| u8::try_from(*u).ok()).unwrap_or(b'C').to_ascii_uppercase();
        let kind = drives.iter().find(|d| d.letter.eq_ignore_ascii_case(&letter)).map_or(DriveKind::Fixed, |d| d.kind);
        return drive_art(kind, letter, known.system_drive());
    }
    known.name_of(p).and_then(KnownName::art).unwrap_or(Art::Folder)
}

/// The art of a tab's location: its folder's (a search, its root's); Home the home art; the options page the program.
pub fn location_art(at: &Location, known: &KnownFolders, drives: &[DriveInfo]) -> Art {
    match at {
        Location::Fs(p) | Location::Search { root: p, .. } => place_art(p, known, drives),
        Location::Home => Art::Home,
        Location::Options => Art::Program,
    }
}

/// Keeps the window's book in step with its scale and high-contrast state (a change replaces the book) and gives it to
/// every tab's table that does not hold it yet. Layout calls it first, so the first frame already draws the art.
pub fn sync_art(s: &mut FilesScreen, scale: Scale, tokens: &Tokens) {
    let key = ArtKey::of(scale, tokens);
    if s.art.key() != key {
        s.art = Rc::new(ArtBook::new(key));
    }
    let known = s.shared.known.borrow().clone();
    for t in s.tabs.iter_mut() {
        let m = t.table.model_mut();
        if !Rc::ptr_eq(m.art(), &s.art) {
            m.set_art(Rc::clone(&s.art));
        }
        if !Rc::ptr_eq(m.known(), &known) {
            m.set_known(Rc::clone(&known));
        }
    }
}

/// Per-item icons the table keeps (FilesTable's own LRU): the window's record of what it asked for follows the same
/// number, so a row whose icon was dropped is asked for again.
pub const ITEM_ICONS_MAX: usize = 512;

/// Whether a file's own icon is asked of the host: an extension of the host's list (shell::images::OWN_ICON_EXTS: the
/// icon is inside the file) or a shortcut (shell::images::LINK_EXT: the host reads the link without resolving it and
/// loads an icon only from a local location that passes the same checks; consoles, command files and customised
/// folders name an icon location the shell would resolve and load, which can reach a remote server, so they keep
/// their class or folder icon), no link, nothing offline or dehydrated (the attributes the listing already holds), and
/// a location of the form `X:\...` (never UNC, a device or a URL; the host checks the drive kind and the file again
/// before any load).
pub fn wants_item_icon(ext: &[u8], attrs: u32, path: &[u16]) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let local_form =
        matches!(path, [l, c, ..] if u8::try_from(*l).is_ok_and(|b| b.is_ascii_alphabetic()) && *c == u16::from(b':'));
    (OWN_ICON_EXTS.iter().any(|e| e.as_bytes() == ext) || ext == LINK_EXT.as_bytes())
        && attrs & (REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) == 0
        && local_form
}

/// What a window knows about its per-item icon requests, by tab.
#[derive(Default)]
pub struct IconState {
    tabs: HashMap<TabId, TabIcons>,
}

#[derive(Default)]
struct TabIcons {
    /// The listing the record belongs to: another one (a navigation) starts it again.
    list_gen: Option<Gen>,
    /// The table's item-icon epoch the record belongs to: icons dropped from the table start it again.
    epoch: u64,
    /// The request on the wire, if any: only its replies are taken.
    req: Option<IconReq>,
    /// Rows asked for and what they brought, with the order they came in.
    have: HashMap<EntryId, u64>,
    stamp: u64,
}

struct IconReq {
    gen: Gen,
    /// The entry of each item of the request, by index.
    ids: Vec<EntryId>,
}

impl TabIcons {
    fn note(&mut self, id: EntryId) {
        self.stamp += 1;
        self.have.insert(id, self.stamp);
        if self.have.len() > ITEM_ICONS_MAX {
            if let Some(oldest) = self.have.iter().min_by_key(|(_, s)| **s).map(|(id, _)| *id) {
                self.have.remove(&oldest);
            }
        }
    }
}

/// After layout, a scroll or a batch: pushes ready icons through FilesTable::set_icon only, and asks the shell host for
/// the item icons of the visible rows. Nothing before the first frame (the rows ask again on the next event).
pub fn request_visible(s: &mut FilesScreen, cx: &mut EventCx) {
    let shared = Rc::clone(&s.shared);
    if !shared.first_frame_done.get() {
        s.visible_due = true;
        return;
    }
    let px = u16::try_from(cx.px(oled_ui::tokens::ICON_S)).unwrap_or(16);
    let tab = s.tabs.active().id;
    s.open.icons.tabs.retain(|id, _| s.tabs.by_id(*id).is_some());
    let visible = Visible::of(s);
    let mut changed = false;
    // Class icons: what the service has is stored; what it is still making arrives with a Fwd::Bump.
    let table = &mut s.tabs.active_mut().table;
    for ext in &visible.exts {
        shared.services.icons.note(ext);
        if let IconRef::Ready(bgra) = shared.services.icons.get(ext, px) {
            changed |= table.model_mut().set_icon(IconKey::Class(ext.clone()), px, bgra);
        }
    }
    if changed {
        cx.redraw();
    }
    ask_items(s, &shared, tab, px, &visible.item_rows);
    crate::details_pane::ask_icon(s, crate::details_pane::icon_request_px(cx.scale()));
}

/// What the visible rows need.
struct Visible {
    /// Distinct lower-case extensions of the files shown whose class icon is wanted.
    exts: Vec<Box<[u8]>>,
    /// Rows (entry, path) whose icon is the item's own.
    item_rows: Vec<(EntryId, crate::listing::WidePath)>,
}

impl Visible {
    fn of(s: &FilesScreen) -> Visible {
        let table = &s.tabs.active().table;
        let model = table.model();
        let listing = model.listing();
        let shell = &s.shared.services.shell;
        let mut v = Visible { exts: Vec::new(), item_rows: Vec::new() };
        for row in table.visible_rows() {
            let key = ListModel::key(model, row);
            let id = id_of(key);
            if listing.entry(id).is_none() {
                continue;
            }
            let is_dir = listing.is_dir(id);
            let ext = listing.ext(id).unwrap_or_default().to_ascii_lowercase();
            let attrs = listing.entry(id).map_or(0, |e| e.attrs);
            if is_dir {
                continue;
            }
            // A pair the breakers turned off is left out row by row: the host blames an end on the item it was loading,
            // while the client checks a request by its first item only. The other rows are still asked.
            let asked = |p: &WidePath| {
                wants_item_icon(&ext, attrs, p.units()) && !shell.disabled(CallKind::Icon, &crumbs::ext_of(p))
            };
            if let Some(p) = model.path_of(key).filter(asked) {
                v.item_rows.push((id, p));
            }
            // A family of the art and a program never ask for their class icon: the art stands in.
            if wants_class_icon(&ext) && !v.exts.iter().any(|x| **x == *ext) {
                v.exts.push(ext.into_boxed_slice());
            }
        }
        v
    }
}

/// One Icons request for the rows that have no item icon yet, newest viewport first: a request still on the wire is
/// cancelled by the newer one.
fn ask_items(s: &mut FilesScreen, shared: &Shared, tab: TabId, px: u16, rows: &[(EntryId, crate::listing::WidePath)]) {
    // The host starts 500 ms after the first frame, not by an icon request: the prespawn timer (or a right button
    // down) asks again for the rows that waited.
    if !shared.host_warm.get() {
        return;
    }
    let list_gen = s.tabs.active().table.model().listing().gen();
    let epoch = s.tabs.active().table.model().item_epoch();
    let st = s.open.icons.tabs.entry(tab).or_default();
    if st.list_gen != Some(list_gen) || st.epoch != epoch {
        *st = TabIcons { list_gen: Some(list_gen), epoch, ..TabIcons::default() };
    }
    let wanted: Vec<&(EntryId, crate::listing::WidePath)> =
        rows.iter().filter(|(id, _)| !st.have.contains_key(id)).collect();
    if wanted.is_empty() {
        return;
    }
    if let Some(r) = &st.req {
        if wanted.iter().all(|(id, _)| r.ids.contains(id)) {
            return;
        }
    }
    let gen = Gen(shared.next_req.get() + 1);
    shared.next_req.set(gen.0);
    let shell = &shared.services.shell;
    // The host's cancel is process-wide (every request below the generation, whichever window sent it), so it is sent
    // only when no other window or tab has an Icons request on the wire.
    let others = shared
        .req_owner
        .borrow()
        .values()
        .any(|o| matches!(o, ReqOwner::Icons { win, tab: t, .. } if (*win, *t) != (s.win, tab)));
    if st.req.take().is_some() && !others {
        // The host drops the image work of generations below this one.
        shell.request(ShellReq::CancelGen { gen });
    }
    let (ids, items): (Vec<EntryId>, Vec<ItemRef>) =
        wanted.into_iter().map(|(id, p)| (*id, ItemRef::Path(p.clone()))).unzip();
    st.req = Some(IconReq { gen, ids });
    if let Some(t) = s.tabs.by_id_mut(tab) {
        t.icon_gen = gen;
    }
    let req = shell.next_req();
    shared.req_owner.borrow_mut().insert(req, ReqOwner::Icons { win: s.win, tab, gen });
    shell.request(ShellReq::Icons { req, gen, items, px });
}

/// A reply of this window's Icons request: an image goes to the table through set_icon; the end of the request (or a
/// fallback) closes it. A reply of a request that is no longer the tab's newest, or of a listing the tab left, is
/// dropped.
pub fn on_icon_reply(s: &mut FilesScreen, cx: &mut EventCx, owner: ReqOwner, reply: &ShellReply) {
    let ReqOwner::Icons { tab, gen, .. } = owner else { return };
    if tab == crate::details_pane::PANE_TAB {
        return crate::details_pane::on_icon_reply(s, cx, owner, reply);
    }
    let Some((listing_gen, epoch)) =
        s.tabs.by_id(tab).map(|t| (t.table.model().listing().gen(), t.table.model().item_epoch()))
    else {
        return;
    };
    let Some(st) = s.open.icons.tabs.get_mut(&tab) else { return };
    if st.list_gen != Some(listing_gen) || st.epoch != epoch || st.req.as_ref().map(|r| r.gen) != Some(gen) {
        return;
    }
    match reply {
        ShellReply::Evt(ShellEvt::Icon { gen: g, index, px, .. }) if *g == gen => {
            let Some(id) = st.req.as_ref().and_then(|r| r.ids.get(*index as usize).copied()) else { return };
            st.note(id);
            if px.w == 0 || px.w != px.h {
                return;
            }
            let bgra: Arc<[u8]> = Arc::from(px.bgra.as_ref());
            let Some(t) = s.tabs.by_id_mut(tab) else { return };
            if t.table.model_mut().set_icon(IconKey::Item(id), px.w, bgra) {
                cx.redraw();
            }
        }
        ShellReply::Evt(ShellEvt::ReqDone { .. } | ShellEvt::Failed { .. }) | ShellReply::Fallback { .. } => {
            // Rows that got no image are not asked for again for this listing.
            if let Some(r) = st.req.take() {
                for id in r.ids {
                    if !st.have.contains_key(&id) {
                        st.note(id);
                    }
                }
            }
        }
        ShellReply::Evt(_) => {}
    }
}

/// Memory pressure: what the window knows about item icons goes; the replies still on the wire are dropped as stale.
pub fn drop_item_icons(s: &mut FilesScreen) {
    s.open.icons.tabs.clear();
    for t in s.tabs.iter_mut() {
        t.table.model_mut().drop_item_icons();
    }
}

/// After the first frame: the class icons' weekly rebuild.
pub fn on_first_frame(shared: &Shared) {
    shared.services.icons.rebuild_if_due();
}

/// SHCNE_ASSOCCHANGED: class icons and type names are stale.
pub fn on_assoc_changed(shared: &Shared) {
    shared.services.icons.assoc_changed();
    shared.types.clear();
}
