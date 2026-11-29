//! The command bar's menus (New, Sort, View and More), what each command of the bar may do now, and the three view
//! switches the menus share with the background menu (Hidden items, File name extensions, Compact view).

use oled_ui::model::{ColId, ListModel, SortDir};
use oled_ui::node::Text;
use oled_ui::{Anchor, CommandId, EventCx, Glyph, MenuId, MenuItem, Reply, UiLang};

use crate::gate;
use crate::keys::Cmd;
use crate::listing::{Gen, NameFamily, Visibility, WidePath};
use crate::menu::{self, pick};
use crate::model::{ColKind, Listing};
use crate::tr::{k, t};
use crate::view::columns::sort_key;
use crate::window::{FilesScreen, Shared};
use crate::{status, view};
use oled_trust::frame::files::Location;

/// New folder in a real folder needs this on top of REAL_DATA_MUTATIONS; the test and live roots do not wait for it.
/// On once the disposable job's mutations record shows a new folder made and its undo; it is flipped, and reverted,
/// in a commit of its own.
pub const NEW_FOLDER_LIVE: bool = true;

/// The ids of the three menu buttons of the command bar (the key table's ids are 1..=0x1030, the picks start at 0x2001).
pub mod btn {
    pub const NEW: u32 = 0x2210;
    pub const SORT: u32 = 0x2211;
    pub const VIEW: u32 = 0x2212;
    pub const FILTER: u32 = 0x2213;
}

/// The picks of the Filter menu: BASE + the family's place in NameFamily::ALL, then Show all.
pub mod filter_pick {
    pub const BASE: u32 = 0x2150;
    pub const SHOW_ALL: u32 = 0x215F;
}

const KINDS: [ColKind; 7] = [
    ColKind::Name,
    ColKind::Modified,
    ColKind::Type,
    ColKind::Size,
    ColKind::Created,
    ColKind::Attributes,
    ColKind::Status,
];

/// The dock as the accent item sees it: whether it runs, and a request that it open its Settings on Appearance.
pub trait DockLink {
    fn running(&self) -> bool;
    fn open_appearance(&self) -> bool;
}

/// The dock of this suite, through the shared link the apps use.
pub struct RealDock;

impl DockLink for RealDock {
    fn running(&self) -> bool {
        oled_sys::docklink::dock_running()
    }

    fn open_appearance(&self) -> bool {
        oled_sys::docklink::open_dock_settings(oled_sys::docklink::SettingsPage::Appearance)
    }
}

/// Why a command cannot run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its build switch is off (or the folder is outside the roots where files may change).
    NotInAlpha,
    NothingSelected,
    SelectOne,
    NoFolder,
    NothingToUndo,
    NothingToRedo,
    /// The accent item needs the dock.
    NoDock,
    /// Paste: the clipboard holds no files.
    ClipboardEmpty,
}

impl Why {
    /// The reason as the tooltip and the menu note say it.
    pub fn text(self, lang: UiLang) -> Text {
        t(
            match self {
                Why::NotInAlpha => k::FILES_MENU_NOT_IN_BETA,
                Why::NothingSelected => k::FILES_CMD_NOTHING_SELECTED,
                Why::SelectOne => k::FILES_CMD_SELECT_ONE,
                Why::NoFolder => k::FILES_CMD_NO_FOLDER,
                Why::NothingToUndo => k::FILES_CMD_NOTHING_TO_UNDO,
                Why::NothingToRedo => k::FILES_CMD_NOTHING_TO_REDO,
                Why::NoDock => k::FILES_MORE_ACCENT_NO_DOCK,
                Why::ClipboardEmpty => k::FILES_CMD_CLIPBOARD_EMPTY,
            },
            lang,
        )
    }
}

/// What each command that changes files may do now: None is enabled, Some is the reason it is not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Avail {
    pub cut: Option<Why>,
    pub copy: Option<Why>,
    pub paste: Option<Why>,
    pub rename: Option<Why>,
    pub delete: Option<Why>,
    pub new_folder: Option<Why>,
    pub undo: Option<Why>,
    pub redo: Option<Why>,
}

/// The commands' states for the folder and the selection of the active tab, under the build switches. Cheap: the
/// folder's answer is kept until the folder changes.
pub fn avail(s: &FilesScreen) -> Avail {
    let tab = s.tabs.active();
    let dir = match tab.nav.location() {
        Location::Fs(p) => Some(p),
        _ => None,
    };
    let n = tab.table.selection().count(ListModel::len(tab.table.model()));
    let changes = dir.is_some_and(|d| s.toolbar.may_change(d));
    // The clipboard commands follow their own switch, then the folder's answer like every change.
    let live = s.shared.paste_live.get();
    let clip = |need_selection: bool| {
        if !live {
            Some(Why::NotInAlpha)
        } else if dir.is_none() {
            Some(Why::NoFolder)
        } else if !changes {
            Some(Why::NotInAlpha)
        } else if need_selection && n == 0 {
            Some(Why::NothingSelected)
        } else {
            None
        }
    };
    let change = |need_selection: bool| {
        if dir.is_none() {
            Some(Why::NoFolder)
        } else if !changes {
            Some(Why::NotInAlpha)
        } else if need_selection && n == 0 {
            Some(Why::NothingSelected)
        } else {
            None
        }
    };
    let lang = s.shared.lang.get();
    let (undo, redo) = {
        let u = s.shared.undo.borrow();
        (u.label(lang).is_some(), u.redo_label(lang).is_some())
    };
    Avail {
        cut: clip(true),
        copy: clip(true),
        paste: clip(false).or_else(|| crate::clip_files::paste_why(s)),
        rename: change(true).or((n > 1).then_some(Why::SelectOne)),
        delete: change(true),
        new_folder: new_folder_why(change(false), gate::REAL_DATA_MUTATIONS, NEW_FOLDER_LIVE),
        undo: change(false).or((!undo).then_some(Why::NothingToUndo)),
        redo: change(false).or((!redo).then_some(Why::NothingToRedo)),
    }
}

/// New folder's reason, from what any change in the folder would say (`change`) and the two build switches: with real
/// data on, New folder also waits for its own switch; the test and live roots do not (real data off). Pure.
pub fn new_folder_why(change: Option<Why>, real_data: bool, new_folder_live: bool) -> Option<Why> {
    match change {
        None if real_data && !new_folder_live => Some(Why::NotInAlpha),
        other => other,
    }
}

/// Whether the folder may be changed: inside a test or live root, or with the real-data switch on.
pub fn may_change_dir(dir: &WidePath) -> bool {
    gate::may_mutate_quick(&[dir])
}

/// A Custom row; `why` is the reason it is disabled (None: enabled).
#[allow(clippy::too_many_arguments)]
pub(crate) fn item(
    s: &FilesScreen,
    id: u32,
    label: Text,
    glyph: Option<Glyph>,
    chord: Option<Cmd>,
    checked: Option<bool>,
    why: Option<Why>,
) -> MenuItem {
    let lang = s.shared.lang.get();
    MenuItem::Custom {
        id: CommandId(id),
        label,
        glyph,
        chord: chord.and_then(|c| menu::chord_of(s, c)),
        enabled: why.is_none(),
        checked,
        note: why.map(|w| w.text(lang)),
        danger: false,
    }
}

/// New: Folder (the system's ShellNew types are not in the first version).
pub fn new_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    vec![item(
        s,
        Cmd::NewFolder as u32,
        t(k::FILES_NEW_FOLDER, lang),
        Some(Glyph::CmdNewFolder),
        Some(Cmd::NewFolder),
        None,
        avail(s).new_folder,
    )]
}

/// Sort by: the sortable columns with the current one checked, then ascending and descending.
pub fn sort_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    let tab = s.tabs.active();
    let (now, dir) = tab.sort;
    let mut items = Vec::new();
    for c in tab.table.columns() {
        let Some(kind) = KINDS.into_iter().find(|kd| *kd as u16 == c.id.0) else { continue };
        if sort_key(kind).is_none() {
            continue;
        }
        items.push(menu::row(
            s,
            pick::SORT_COL + kind as u32,
            c.title.clone(),
            None,
            None,
            Some(kind == now),
            true,
            false,
        ));
    }
    items.push(MenuItem::Separator);
    items.push(menu::row(
        s,
        pick::SORT_ASC,
        t(k::FILES_SORT_ASC, lang),
        None,
        None,
        Some(dir == SortDir::Asc),
        true,
        false,
    ));
    items.push(menu::row(
        s,
        pick::SORT_DESC,
        t(k::FILES_SORT_DESC, lang),
        None,
        None,
        Some(dir == SortDir::Desc),
        true,
        false,
    ));
    items
}

/// The View menu of the bar: Details (checked, the only view), Compact view, then the two switches of the names.
pub fn toolbar_view_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    let o = s.shared.opts.borrow();
    vec![
        menu::row(s, pick::VIEW_DETAILS, t(k::FILES_VIEW_DETAILS, lang), None, None, Some(true), true, false),
        menu::row(s, pick::VIEW_COMPACT, t(k::FILES_VIEW_COMPACT, lang), None, None, Some(o.compact), true, false),
        MenuItem::Separator,
        menu::row(
            s,
            Cmd::DetailsPane as u32,
            t(k::FILES_CMD_DETAILS_PANE, lang),
            None,
            Some(Cmd::DetailsPane),
            Some(o.details_pane),
            true,
            false,
        ),
        menu::row(
            s,
            Cmd::HiddenItems as u32,
            t(k::FILES_VIEW_HIDDEN, lang),
            None,
            Some(Cmd::HiddenItems),
            Some(o.hidden_items),
            true,
            false,
        ),
        menu::row(
            s,
            pick::VIEW_EXTENSIONS,
            t(k::FILES_VIEW_EXTENSIONS, lang),
            None,
            None,
            Some(o.show_extensions),
            true,
            false,
        ),
    ]
}

/// The three switches, as the background menu's View submenu shows them.
pub fn view_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    let o = s.shared.opts.borrow();
    vec![
        menu::row(
            s,
            Cmd::HiddenItems as u32,
            t(k::FILES_VIEW_HIDDEN, lang),
            None,
            Some(Cmd::HiddenItems),
            Some(o.hidden_items),
            true,
            false,
        ),
        menu::row(
            s,
            pick::VIEW_EXTENSIONS,
            t(k::FILES_VIEW_EXTENSIONS, lang),
            None,
            None,
            Some(o.show_extensions),
            true,
            false,
        ),
        menu::row(s, pick::VIEW_COMPACT, t(k::FILES_VIEW_COMPACT, lang), None, None, Some(o.compact), true, false),
    ]
}

/// More: Undo and Redo, the selection commands, the path, Properties and File Explorer, the accent colour and About.
pub fn more_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    let (undo, redo) = {
        let u = s.shared.undo.borrow();
        let at = s.tabs.active().nav.location();
        (u.label_at(lang, at), u.redo_label_at(lang, at))
    };
    let state = avail(s);
    let undo_label: Text = undo.unwrap_or_else(|| t(k::FILES_MORE_UNDO_PLAIN, lang));
    let redo_label: Text = redo.unwrap_or_else(|| t(k::FILES_MORE_REDO, lang));
    let accent_why = (!s.shared.dock.borrow().running()).then_some(Why::NoDock);
    vec![
        item(s, Cmd::Undo as u32, undo_label, Some(Glyph::CmdUndo), Some(Cmd::Undo), None, state.undo),
        item(s, Cmd::Redo as u32, redo_label, Some(Glyph::CmdRedo), Some(Cmd::Redo), None, state.redo),
        MenuItem::Separator,
        MenuItem::Command(CommandId(Cmd::SelectAll as u32)),
        MenuItem::Command(CommandId(Cmd::SelectNone as u32)),
        MenuItem::Command(CommandId(Cmd::Invert as u32)),
        MenuItem::Separator,
        MenuItem::Command(CommandId(Cmd::CopyPath as u32)),
        MenuItem::Command(CommandId(Cmd::Properties as u32)),
        MenuItem::Command(CommandId(Cmd::OpenInExplorer as u32)),
        MenuItem::Separator,
        item(s, pick::ACCENT, t(k::FILES_MORE_ACCENT, lang), Some(Glyph::CmdAccent), None, None, accent_why),
        MenuItem::Separator,
        MenuItem::Command(CommandId(Cmd::About as u32)),
    ]
}

/// The menu of the New button, open; its id says when it closes.
pub fn show_new(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> MenuId {
    let items = new_items(s);
    cx.open_menu(items, at)
}

pub fn show_sort(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> MenuId {
    let items = sort_items(s);
    cx.open_menu(items, at)
}

pub fn show_view(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> MenuId {
    let items = toolbar_view_items(s);
    cx.open_menu(items, at)
}

/// The Filter menu: the families, each checkable, then Show all.
pub fn filter_items(s: &FilesScreen) -> Vec<MenuItem> {
    let lang = s.shared.lang.get();
    let on = s.tabs.active().search.families;
    let mut items: Vec<MenuItem> = NameFamily::ALL
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            menu::row(
                s,
                filter_pick::BASE + i as u32,
                family_name(f, lang),
                None,
                None,
                Some(on.contains(f)),
                true,
                false,
            )
        })
        .collect();
    items.push(MenuItem::Separator);
    items.push(menu::row(
        s,
        filter_pick::SHOW_ALL,
        t(k::FILES_FILTER_SHOW_ALL, lang),
        None,
        None,
        None,
        !on.is_empty(),
        false,
    ));
    items
}

/// A family as the menu and the status line name it.
pub fn family_name(f: NameFamily, lang: UiLang) -> Text {
    t(
        match f {
            NameFamily::Folders => k::FILES_FILTER_FOLDERS,
            NameFamily::Documents => k::FILES_FILTER_DOCUMENTS,
            NameFamily::Sheets => k::FILES_FILTER_SHEETS,
            NameFamily::Images => k::FILES_FILTER_IMAGES,
            NameFamily::Audio => k::FILES_FILTER_AUDIO,
            NameFamily::Video => k::FILES_FILTER_VIDEO,
            NameFamily::Archives => k::FILES_FILTER_ARCHIVES,
            NameFamily::Programs => k::FILES_FILTER_PROGRAMS,
            NameFamily::Other => k::FILES_FILTER_OTHER,
        },
        lang,
    )
}

pub fn show_filter(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> MenuId {
    let items = filter_items(s);
    cx.open_menu(items, at)
}

pub fn open_new(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> Reply {
    show_new(s, cx, at);
    Reply::Redraw
}

pub fn open_sort(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> Reply {
    show_sort(s, cx, at);
    Reply::Redraw
}

pub fn open_view(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> Reply {
    show_view(s, cx, at);
    Reply::Redraw
}

/// More, with the buttons the bar folded at its top.
pub fn open_more(s: &mut FilesScreen, cx: &mut EventCx, at: Anchor) -> Reply {
    let items = crate::toolbar::more_menu(s);
    cx.open_menu(items, at);
    Reply::Redraw
}

/// The picks of Sort and View.
pub fn on_pick(s: &mut FilesScreen, cx: &mut EventCx, id: CommandId) -> Reply {
    let now = s.tabs.active().sort;
    match id.0 {
        pick::ACCENT => {
            if !s.shared.dock.borrow().open_appearance() {
                oled_sys::log!("files: the dock did not take the Appearance request");
            }
            Reply::None
        }
        pick::SORT_ASC => view::details::sort(s, cx, ColId(now.0 as u16), SortDir::Asc),
        pick::SORT_DESC => view::details::sort(s, cx, ColId(now.0 as u16), SortDir::Desc),
        filter_pick::SHOW_ALL => {
            crate::tab::show_all_families(s, cx);
            Reply::Relayout
        }
        n if (filter_pick::BASE..filter_pick::BASE + NameFamily::ALL.len() as u32).contains(&n) => {
            crate::tab::toggle_family(s, cx, NameFamily::ALL[(n - filter_pick::BASE) as usize]);
            Reply::Relayout
        }
        n => match menu::col_of(n) {
            Some(col) => view::details::sort(s, cx, col, now.1),
            None => match n {
                pick::VIEW_EXTENSIONS => toggle(s, cx, |o| o.show_extensions = !o.show_extensions),
                pick::VIEW_COMPACT => toggle(s, cx, |o| o.compact = !o.compact),
                _ => Reply::None,
            },
        },
    }
}

/// HiddenItems (Ctrl+H).
pub fn cmd(s: &mut FilesScreen, cx: &mut EventCx, c: Cmd) -> Reply {
    match c {
        Cmd::HiddenItems => toggle(s, cx, |o| o.hidden_items = !o.hidden_items),
        _ => Reply::None,
    }
}

/// Flips one option through the store, then shows it in every tab of this window.
fn toggle(s: &mut FilesScreen, cx: &mut EventCx, f: fn(&mut crate::options::FilesOptions)) -> Reply {
    s.shared.services.options.modify(&mut |o| f(o));
    let now = s.shared.services.options.get();
    *s.shared.opts.borrow_mut() = now;
    apply_view(s, cx);
    // The other windows show the new switches too.
    crate::window::bump_all(&s.shared);
    Reply::Relayout
}

/// The hidden-items filter the options ask for: every listing made while they hold starts with it.
pub fn visibility(shared: &Shared) -> Visibility {
    let o = shared.opts.borrow();
    Visibility { hidden: o.hidden_items, protected_system: o.protected_system }
}

/// A new listing of `dir` with the options' visibility already on it (the enumeration service makes none of its own).
pub fn listing(shared: &Shared, dir: WidePath, gen: Gen) -> Box<dyn Listing> {
    let mut l = shared.services.enumr.new_listing(dir, gen);
    l.set_visibility(visibility(shared));
    l
}

/// The options' view switches onto every tab of this window: the cells, the hidden-items filter and the row height.
pub fn apply_view(s: &mut FilesScreen, cx: &mut EventCx) {
    let o = s.shared.opts.borrow().clone();
    let vis = visibility(&s.shared);
    let dense = cx.tokens().size.row_dense;
    for tab in s.tabs.iter_mut() {
        let m = tab.table.model_mut();
        m.set_opts(o.view_opts());
        m.listing_mut().set_visibility(vis);
        tab.table.set_row_height(cx, o.compact.then_some(dense));
        tab.table.model_changed(cx, true);
        tab.search.serial += 1;
    }
    status::selection_changed(s, cx);
}
