//! The address row (Back, Forward, Up and the path field) and the command bar under it (New, the clipboard and
//! rename commands, Delete, Sort, View, More), with the tooltips that say what each does or why it cannot.

use std::cell::{Cell, RefCell};

use oled_sys::i18n::S;
use oled_trust::frame::files::Location;
use oled_ui::node::{NodeId, Text};
use oled_ui::widgets::icon_button::{IconInk, IconSize};
use oled_ui::widgets::{
    BarEntry, BarStyle, ButtonKind, ButtonOut, CommandBar, CommandBarOut, CommandItem, FieldKind, FieldOut, IconButton,
    TextField,
};
use oled_ui::{
    Anchor, CommandId, Event, EventCx, Glyph, Key, LayoutCx, MenuId, MouseButton, PaintCx, RectP, Reply, UiLang,
    Widget, WidgetId,
};

use crate::keys::{self, Cmd};
use crate::listing::{TabId, WidePath};
use crate::nav::Page;
use crate::toolmenus::{self, btn, Avail};
use crate::tr::{k, t, tf};
use crate::window::FilesScreen;
use crate::{menu, nav, pathline, tab};

/// Logical px.
const PAD: i32 = 10;
const GAP: i32 = 2;
/// The room between Up and the path field, and after the path field.
const FIELD_GAP: i32 = 8;

const ID_BACK: WidgetId = WidgetId(10);
const ID_FORWARD: WidgetId = WidgetId(11);
const ID_UP: WidgetId = WidgetId(12);
const ID_BAR: WidgetId = WidgetId(14);
const ID_SEARCH: WidgetId = WidgetId(15);
const ID_SEARCH_BUTTON: WidgetId = WidgetId(16);

/// The search field's width (logical px), and the window widths below which it is 200 wide, then an icon.
const SEARCH_W: i32 = 300;
const SEARCH_W_SMALL: i32 = 200;
const SEARCH_SMALL_BELOW: i32 = 900;
const SEARCH_ICON_BELOW: i32 = 700;

/// The search field of the address row, or the icon-only button that opens it over the path in a narrow window.
pub struct SearchBox {
    field: TextField,
    button: IconButton,
    /// The window is narrow: the field is an icon until it is opened.
    narrow: bool,
    /// A narrow window's field is open over the path (until Esc or until the focus leaves).
    open: bool,
    /// The field's place in the last layout (empty while it is only an icon).
    rect: RectP,
    button_rect: RectP,
    /// The tab whose text the field shows.
    owner: Option<TabId>,
}

impl SearchBox {
    fn new() -> SearchBox {
        let mut field = TextField::new(ID_SEARCH, FieldKind::Search);
        field.set_click_style(true);
        field.set_clear_button(true);
        SearchBox {
            field,
            button: IconButton::new(ID_SEARCH_BUTTON, Glyph::Search, Text::Borrowed("")),
            narrow: false,
            open: false,
            rect: RectP::EMPTY,
            button_rect: RectP::EMPTY,
            owner: None,
        }
    }

    /// For the scenes and the tests: the field's text.
    pub fn text(&self) -> &str {
        self.field.text()
    }

    /// Whether the window is narrow enough for the icon, and whether the field is open over the path.
    pub fn narrow(&self) -> (bool, bool) {
        (self.narrow, self.open)
    }

    /// Where the field and the icon button were laid out (an empty rect: not shown).
    pub fn rects(&self) -> (RectP, RectP) {
        (self.rect, self.button_rect)
    }

    /// The field's node: where the keyboard is when it holds the focus.
    pub fn field_node(&self) -> NodeId {
        self.field.node_id()
    }
}

/// A command's id, label, what it does, its shortcut and why it cannot run now.
type Row = (u32, Text, Text, Option<Text>, Option<toolmenus::Why>);

/// Back, Forward, Up, and the command bar.
pub struct Toolbar {
    back: IconButton,
    forward: IconButton,
    up: IconButton,
    bar: CommandBar,
    /// The cells of Back and Forward from the last layout: their history menus open under them.
    back_r: RectP,
    forward_r: RectP,
    /// The menu the bar opened and the button it belongs to (None: More).
    open: Option<(MenuId, Option<CommandId>)>,
    /// The commands' states the bar shows now.
    seen: Cell<Avail>,
    /// Whether the folder may be changed, for the folder it was asked about last.
    changes: RefCell<Option<(WidePath, bool)>>,
    /// For scenes and tests: the answer in place of the folder's own.
    forced: Cell<Option<bool>>,
    /// For scenes: a command whose tooltip is drawn under it.
    tip_of: Option<CommandId>,
    search: SearchBox,
}

impl std::fmt::Debug for Toolbar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Toolbar")
    }
}

impl Default for Toolbar {
    fn default() -> Toolbar {
        Toolbar::new()
    }
}

fn command(id: u32, glyph: Glyph, kind: ButtonKind, rank: u8) -> BarEntry {
    BarEntry::Item(CommandItem::new(CommandId(id), glyph, Text::Borrowed(""), kind).fold(rank))
}

fn entries() -> Vec<BarEntry> {
    let new = CommandItem::new(CommandId(btn::NEW), Glyph::LinePlus, Text::Borrowed(""), ButtonKind::Plate)
        .with_menu(Vec::new());
    let menu = |id: u32, glyph: Glyph, rank: u8| {
        BarEntry::Item(CommandItem::new(CommandId(id), glyph, Text::Borrowed(""), ButtonKind::Menu).fold(rank))
    };
    vec![
        BarEntry::Item(new),
        BarEntry::Separator,
        command(Cmd::Cut as u32, Glyph::CmdCut, ButtonKind::Command, 1),
        command(Cmd::Copy as u32, Glyph::CmdCopy, ButtonKind::Command, 2),
        command(Cmd::Paste as u32, Glyph::CmdPaste, ButtonKind::Command, 3),
        command(Cmd::Rename as u32, Glyph::CmdRename, ButtonKind::Command, 4),
        command(Cmd::Recycle as u32, Glyph::CmdDelete, ButtonKind::Destructive, 5),
        BarEntry::Separator,
        menu(btn::SORT, Glyph::CmdSort, 6),
        menu(btn::VIEW, Glyph::CmdView, 7),
        BarEntry::Item(
            CommandItem::new(CommandId(btn::FILTER), Glyph::CmdFilter, Text::Borrowed(""), ButtonKind::Toggle)
                .with_menu(Vec::new())
                .fold(8),
        ),
        BarEntry::Separator,
        BarEntry::More,
        BarEntry::Spacer,
        BarEntry::Item(CommandItem::new(
            CommandId(Cmd::DetailsPane as u32),
            Glyph::CmdDetailsPane,
            Text::Borrowed(""),
            ButtonKind::Toggle,
        )),
    ]
}

impl Toolbar {
    pub fn new() -> Toolbar {
        let e = || Text::Borrowed("");
        let mut bar = CommandBar::new(ID_BAR, BarStyle::Bar, entries());
        bar.set_name(e());
        Toolbar {
            back: IconButton::new(ID_BACK, Glyph::ChevronLeft, e()),
            forward: IconButton::new(ID_FORWARD, Glyph::ChevronRight, e()),
            up: IconButton::new(ID_UP, Glyph::ChevronUp, e()),
            bar,
            back_r: RectP::EMPTY,
            forward_r: RectP::EMPTY,
            open: None,
            seen: Cell::new(Avail::default()),
            changes: RefCell::new(None),
            forced: Cell::new(None),
            tip_of: None,
            search: SearchBox::new(),
        }
    }

    /// The search field and its icon, for the tests and the scenes.
    pub fn search(&self) -> &SearchBox {
        &self.search
    }

    /// Whether files may change in `dir`: asked of the gate once per folder.
    pub(crate) fn may_change(&self, dir: &WidePath) -> bool {
        if let Some(on) = self.forced.get() {
            return on;
        }
        let mut cache = self.changes.borrow_mut();
        match cache.as_ref() {
            Some((d, on)) if d == dir => *on,
            _ => {
                let on = toolmenus::may_change_dir(dir);
                *cache = Some((dir.clone(), on));
                on
            }
        }
    }

    /// For scenes and tests: answers the gate's question for every folder (None: the gate answers again).
    pub fn force_changes(&self, on: Option<bool>) {
        self.forced.set(on);
    }

    /// For scenes: draws the tooltip of this command under its button (None: no tooltip).
    pub fn preview_tip(&mut self, id: Option<CommandId>) {
        self.tip_of = id;
    }

    /// The command bar, for the tests and the scenes.
    pub fn bar(&self) -> &CommandBar {
        &self.bar
    }
}

/// The last path component, the drive for a root, the app's Home word for Home.
pub fn place_name(l: &Location, lang: UiLang) -> String {
    match l {
        Location::Fs(p) => {
            let s = p.to_string_lossy();
            let trimmed = s.trim_end_matches('\\');
            match trimmed.rsplit('\\').next() {
                Some(last) if !last.is_empty() && trimmed.contains('\\') && !trimmed.ends_with(':') => last.to_string(),
                _ => trimmed.to_string(),
            }
        }
        Location::Home => t(k::FILES_APP_HOME, lang).to_string(),
        _ => String::new(),
    }
}

fn with_chord(base: Text, cmd: Cmd, lang: UiLang) -> Text {
    let label = keys::TABLE
        .iter()
        .find(|r| r.cmd == cmd)
        .and_then(|r| r.chords.first())
        .and_then(|c| c.chord())
        .map(|c| c.label(lang));
    match label {
        Some(l) => Text::Owned(format!("{base} \u{b7} {l}")),
        None => base,
    }
}

fn nav_button(id: WidgetId, glyph: Glyph, tip: Text, off: Text, enabled: bool) -> IconButton {
    let mut b = IconButton::new(id, glyph, tip);
    b.set_size(IconSize::Large);
    b.set_ink(IconInk::Primary);
    b.set_off_tip(Some(off));
    b.set_enabled(enabled);
    b
}

/// The address row: Back, Forward and Up, then the path field filling the rest. The search field of a later change
/// takes its room off the field's right end (`field_right`).
pub fn layout(s: &mut FilesScreen, cx: &mut LayoutCx, r: RectP) {
    let lang = s.shared.lang.get();
    let (back_to, fwd_to, up_to, can) = {
        let nav = &s.tabs.active().nav;
        let back = nav.history(true, 1).into_iter().next().map(|(_, l)| place_name(&l, lang));
        let fwd = nav.history(false, 1).into_iter().next().map(|(_, l)| place_name(&l, lang));
        let up = nav::parent_of(nav.location()).map(|l| place_name(&l, lang));
        (back, fwd, up, (nav.can_back(), nav.can_forward(), nav.can_up()))
    };
    let tip = |plain: S, named: S, who: Option<String>, c: Cmd| {
        let base = match who {
            Some(n) => tf(named, lang, &[("name", &n)]),
            None => t(plain, lang),
        };
        with_chord(base, c, lang)
    };
    let tb = &mut s.toolbar;
    tb.back = nav_button(
        ID_BACK,
        Glyph::ChevronLeft,
        tip(k::FILES_NAV_BACK, k::FILES_NAV_BACK_TO, back_to, Cmd::Back),
        t(k::FILES_NAV_NO_BACK, lang),
        can.0,
    );
    tb.forward = nav_button(
        ID_FORWARD,
        Glyph::ChevronRight,
        tip(k::FILES_NAV_FORWARD, k::FILES_NAV_FORWARD_TO, fwd_to, Cmd::Forward),
        t(k::FILES_NAV_NO_FORWARD, lang),
        can.1,
    );
    tb.up = nav_button(
        ID_UP,
        Glyph::ChevronUp,
        tip(k::FILES_NAV_UP, k::FILES_NAV_UP_TO, up_to, Cmd::Up),
        t(k::FILES_NAV_NO_UP, lang),
        can.2,
    );
    let side = cx.px(cx.tokens().size.click_h);
    let y = r.t + (r.h() - side) / 2;
    let mut x = r.l + cx.px(PAD);
    let mut cells = [RectP::EMPTY; 3];
    for cell in &mut cells {
        *cell = RectP::wh(x, y, side, side);
        x += side + cx.px(GAP);
    }
    tb.back.layout(cx, cells[0]);
    tb.forward.layout(cx, cells[1]);
    tb.up.layout(cx, cells[2]);
    (tb.back_r, tb.forward_r) = (cells[0], cells[1]);
    let left = cells[2].r + cx.px(FIELD_GAP);
    let right = layout_search(s, cx, r, left);
    pathline::layout(s, cx, RectP { l: left.min(right), r: right, ..r });
}

/// The search field (or its icon) at the right end of the row; where the path field ends.
fn layout_search(s: &mut FilesScreen, cx: &mut LayoutCx, r: RectP, left: i32) -> i32 {
    let lang = s.shared.lang.get();
    let (id, text, name, home) = {
        let t = s.tabs.active();
        (t.id, t.search.text.clone(), place_name(t.nav.location(), lang), matches!(t.nav.page(), Page::Home))
    };
    let keycap = menu::chord_of(s, Cmd::FocusSearch);
    let sb = &mut s.toolbar.search;
    let placeholder = tf(k::FILES_SEARCH_PLACEHOLDER, lang, &[("name", &name)]);
    sb.field.set_placeholder(placeholder.clone());
    sb.field.set_label(t(k::FILES_SEARCH_LABEL, lang));
    sb.field.set_keycap(keycap);
    sb.field.set_enabled(!home);
    if sb.owner != Some(id) || sb.field.text() != text {
        sb.field.preview(&text, false, None, None, None);
        sb.owner = Some(id);
    }
    let right = r.r - cx.px(PAD);
    sb.narrow = r.w() < cx.px(SEARCH_ICON_BELOW);
    if !sb.narrow {
        sb.open = false;
    }
    sb.button = IconButton::new(ID_SEARCH_BUTTON, Glyph::Search, placeholder);
    sb.button.set_size(IconSize::Large);
    sb.button.set_ink(IconInk::Primary);
    sb.button.set_enabled(!home);
    let side = cx.px(cx.tokens().size.click_h);
    sb.button_rect = RectP::EMPTY;
    sb.rect = RectP::EMPTY;
    let path_right;
    if sb.narrow {
        let at = RectP::wh(right - side, r.t + (r.h() - side) / 2, side, side);
        path_right = at.l - cx.px(FIELD_GAP);
        if sb.open {
            sb.rect = RectP { l: left.min(right), r: right, ..r };
        } else {
            sb.button_rect = at;
            sb.button.layout(cx, at);
        }
    } else {
        let w = cx.px(if r.w() < cx.px(SEARCH_SMALL_BELOW) { SEARCH_W_SMALL } else { SEARCH_W });
        sb.rect = RectP { l: right - w, r: right, ..r };
        path_right = sb.rect.l - cx.px(FIELD_GAP);
    }
    // A field that is only an icon has no place: its node waits for the focus that opens it.
    sb.field.layout(cx, sb.rect);
    path_right
}

/// Ctrl+F, Ctrl+E and F3: the keyboard goes to the search field (opened first when it is an icon).
pub fn focus_search(s: &mut FilesScreen, cx: &mut EventCx) -> Reply {
    if matches!(s.tabs.active().nav.page(), Page::Home) {
        return Reply::None;
    }
    let sb = &mut s.toolbar.search;
    if sb.narrow {
        sb.open = true;
    }
    let node = sb.field_node();
    cx.set_focus(node);
    let all = sb.field.text().len();
    sb.field.select(cx, 0..all);
    Reply::Relayout
}

/// Whether the search field holds the keyboard focus.
pub fn search_has_focus(s: &FilesScreen, cx: &EventCx) -> bool {
    cx.focused() == Some(s.toolbar.search.field_node())
}

/// Esc with the keyboard in the search field and nothing left to clear: the list takes the focus back and a narrow
/// window's field closes. True when the keyboard was in the field.
pub fn leave_search(s: &mut FilesScreen, cx: &mut EventCx) -> bool {
    if !search_has_focus(s, cx) {
        return false;
    }
    s.toolbar.search.open = false;
    cx.set_focus(NodeId::new(tab::TABLE_ID, 0));
    true
}

/// Sets the field's text from the program (a cleared search).
pub fn set_search_text(s: &mut FilesScreen, cx: &mut EventCx, text: &str) {
    s.toolbar.search.field.set_text(cx, text, false);
}

/// The field's answers: the text asks for the narrowed list after the debounce, Enter at once with the focus on the
/// first match, Esc clears the text.
fn search_out(s: &mut FilesScreen, cx: &mut EventCx, out: FieldOut) -> Reply {
    match out {
        FieldOut::Changed => {
            let text = s.toolbar.search.field.text().to_string();
            tab::search_typed(s, cx, &text);
            Reply::Relayout
        }
        FieldOut::Committed(text) => {
            tab::search_commit(s, cx, &text);
            s.toolbar.search.open = false;
            Reply::Relayout
        }
        FieldOut::Cancelled => {
            tab::clear_search_text(s, cx);
            Reply::Relayout
        }
        _ => Reply::None,
    }
}

/// The field's events (and the icon's): None when they are not its own.
fn search_event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    let node = s.toolbar.search.field_node();
    let sb = &mut s.toolbar.search;
    if !sb.rect.is_empty() {
        if let Some(out) = sb.field.event(cx, ev) {
            return Some(search_out(s, cx, out));
        }
    }
    let sb = &mut s.toolbar.search;
    match ev {
        Event::FocusIn(_) if cx.target() == Some(node) && sb.narrow && !sb.open => {
            sb.open = true;
            return Some(Reply::Relayout);
        }
        Event::FocusOut if cx.target() == Some(node) && sb.narrow && sb.open => {
            sb.open = false;
            return Some(Reply::Relayout);
        }
        _ => {}
    }
    if sb.narrow && !sb.open && !sb.button_rect.is_empty() {
        if let Some(ButtonOut::Clicked) = sb.button.event(cx, ev) {
            return Some(focus_search(s, cx));
        }
    }
    None
}

/// What each command of the bar says and may do now, from the folder, the selection and the build switches.
fn refresh(s: &mut FilesScreen) {
    let lang = s.shared.lang.get();
    let a = toolmenus::avail(s);
    let chord = |c: Cmd| menu::chord_of(s, c);
    let kit = |key| lang.kit(key);
    // Id, label, what it does, its shortcut, why it cannot.
    let rows: [Row; 10] = [
        (btn::NEW, t(k::FILES_MENU_NEW, lang), t(k::FILES_CMD_NEW_TIP, lang), None, None),
        (Cmd::Cut as u32, t(k::FILES_CMD_CUT, lang), t(k::FILES_CMD_CUT_TIP, lang), chord(Cmd::Cut), a.cut),
        (Cmd::Copy as u32, t(k::FILES_CMD_COPY, lang), t(k::FILES_CMD_COPY_TIP, lang), chord(Cmd::Copy), a.copy),
        (Cmd::Paste as u32, t(k::FILES_CMD_PASTE, lang), t(k::FILES_CMD_PASTE_TIP, lang), chord(Cmd::Paste), a.paste),
        (
            Cmd::Rename as u32,
            t(k::FILES_MENU_RENAME, lang),
            t(k::FILES_CMD_RENAME_TIP, lang),
            Some(Text::from("F2")), // lint: not UI
            a.rename,
        ),
        (
            Cmd::Recycle as u32,
            kit(oled_ui::strings::k::KIT_VERB_DELETE),
            t(k::FILES_CMD_DELETE_TIP, lang),
            chord(Cmd::Recycle),
            a.delete,
        ),
        (btn::SORT, t(k::FILES_MENU_SORT, lang), t(k::FILES_CMD_SORT_TIP, lang), None, None),
        (btn::VIEW, t(k::FILES_MENU_VIEW, lang), t(k::FILES_CMD_VIEW_TIP, lang), None, None),
        (btn::FILTER, t(k::FILES_MENU_FILTER, lang), t(k::FILES_CMD_FILTER_TIP, lang), None, None),
        (
            Cmd::DetailsPane as u32,
            t(k::FILES_CMD_DETAILS, lang),
            t(k::FILES_CMD_DETAILS_TIP, lang),
            chord(Cmd::DetailsPane),
            None,
        ),
    ];
    let families_on = !s.tabs.active().search.families.is_empty();
    let tb = &mut s.toolbar;
    tb.seen.set(a);
    for (id, label, tip, shortcut, why) in rows {
        if let Some(it) = tb.bar.item_mut(CommandId(id)) {
            it.label = label;
            it.enabled = why.is_none();
            it.tip = why.map_or(tip, |w| w.text(lang));
            it.shortcut = shortcut;
        }
    }
    tb.bar.set_on(CommandId(btn::FILTER), families_on);
    tb.bar.set_name(t(k::FILES_MENU_NEW, lang));
}

/// The command bar under the address row.
pub fn layout_commands(s: &mut FilesScreen, cx: &mut LayoutCx, r: RectP) {
    refresh(s);
    let pane_on = crate::details_pane::is_on(s, cx.scale().logical(r.w()));
    s.toolbar.bar.set_on(CommandId(Cmd::DetailsPane as u32), pane_on);
    s.toolbar.bar.layout(cx, r);
}

/// The commands' states changed since the bar was laid out: it needs a new layout.
pub fn stale(s: &FilesScreen) -> bool {
    toolmenus::avail(s) != s.toolbar.seen.get()
}

pub fn paint(s: &FilesScreen, cx: &mut PaintCx) {
    let tb = &s.toolbar;
    for w in [&tb.back, &tb.forward, &tb.up] {
        w.paint(cx);
    }
    let sb = &tb.search;
    if sb.narrow && sb.open {
        sb.field.paint(cx);
    } else {
        pathline::paint(s, cx);
        if sb.narrow {
            sb.button.paint(cx);
        } else {
            sb.field.paint(cx);
        }
    }
    tb.bar.paint(cx);
}

/// A command's tooltip drawn under its button, for the scenes (the offscreen window has no pointer to rest on it).
pub fn paint_tip(s: &FilesScreen, cx: &mut PaintCx) {
    let tb = &s.toolbar;
    let Some(id) = tb.tip_of else { return };
    let (Some(r), Some(text)) = (tb.bar.rect_of(id), tb.bar.description_of(id)) else { return };
    let (plain, chord) = match text.split_once(" \u{b7} ") {
        Some((a, b)) => (a, Some(b)),
        None => (&*text, None),
    };
    let at = oled_ui::PointP { x: r.l, y: r.b + cx.px(6) };
    oled_ui::widgets::paint_chip(cx, at, plain, chord);
}

/// The node of a command's button (None while it is folded away).
pub fn command_node(s: &FilesScreen, id: u32) -> Option<NodeId> {
    let id = CommandId(id);
    s.toolbar.bar.rect_of(id).and(s.toolbar.bar.node_of(id))
}

/// The node of the More button.
pub fn more_node(s: &FilesScreen) -> Option<NodeId> {
    s.toolbar.bar.more_node()
}

/// Back, Forward, Up -> keys::run; the bar's commands -> keys::run, its menu buttons -> the menus; a right click or the
/// Menu key over Back or Forward -> tab::history_menu.
pub fn event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    // Esc takes a scene's tooltip away, as it does a real one.
    if s.toolbar.tip_of.is_some() && matches!(ev, Event::Key { key: Key::ESC, down: true, .. }) {
        s.toolbar.tip_of = None;
        return Some(Reply::Redraw);
    }
    if let Event::MenuClosed(id) = ev {
        if s.toolbar.open.is_some_and(|(m, _)| m == *id) {
            s.toolbar.open = None;
            s.toolbar.bar.set_open(None);
            s.toolbar.bar.set_more_open(false);
            return Some(Reply::Relayout);
        }
    }
    if let Some(r) = search_event(s, cx, ev) {
        return Some(r);
    }
    if let Some(r) = history_menu_event(s, cx, ev) {
        return Some(r);
    }
    let tb = &mut s.toolbar;
    let nav =
        [(tb.back.event(cx, ev), Cmd::Back), (tb.forward.event(cx, ev), Cmd::Forward), (tb.up.event(cx, ev), Cmd::Up)]
            .into_iter()
            .find_map(|(o, c)| matches!(o, Some(ButtonOut::Clicked)).then_some(c));
    if let Some(c) = nav {
        return Some(keys::run(s, cx, c));
    }
    match s.toolbar.bar.event(cx, ev)? {
        CommandBarOut::Command(id) => Some(keys::cmd_of(id).map_or(Reply::None, |c| keys::run(s, cx, c))),
        CommandBarOut::OpenMenu(id, rect) => {
            crate::clip_files::look(s, cx);
            let at = Anchor::Below(rect);
            let menu = match id.0 {
                btn::NEW => toolmenus::show_new(s, cx, at),
                btn::SORT => toolmenus::show_sort(s, cx, at),
                btn::VIEW => toolmenus::show_view(s, cx, at),
                btn::FILTER => toolmenus::show_filter(s, cx, at),
                _ => return None,
            };
            s.toolbar.open = Some((menu, Some(id)));
            s.toolbar.bar.set_open(Some(id));
            Some(Reply::Relayout)
        }
        CommandBarOut::OpenMore(rect) => {
            // Paste's state as the clipboard is now: the folded buttons come into the menu with it.
            if crate::clip_files::look(s, cx) {
                refresh(s);
            }
            let items = more_menu(s);
            let menu = cx.open_menu(items, Anchor::Below(rect));
            s.toolbar.open = Some((menu, None));
            s.toolbar.bar.set_more_open(true);
            Some(Reply::Relayout)
        }
    }
}

/// The More menu: the buttons the bar had no room for, in bar order, then its own items. A folded menu button takes
/// its menu along as a submenu.
pub fn more_menu(s: &mut FilesScreen) -> Vec<oled_ui::MenuItem> {
    for id in s.toolbar.bar.folded_ids() {
        let items = match id.0 {
            btn::NEW => toolmenus::new_items(s),
            btn::SORT => toolmenus::sort_items(s),
            btn::VIEW => toolmenus::toolbar_view_items(s),
            btn::FILTER => toolmenus::filter_items(s),
            _ => continue,
        };
        if let Some(it) = s.toolbar.bar.item_mut(id) {
            it.submenu = items;
        }
    }
    let own = toolmenus::more_items(s);
    s.toolbar.bar.more_menu(own)
}

/// A right click, or the Menu key, on Back or Forward opens that button's history.
fn history_menu_event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    let asked =
        matches!(ev, Event::Click { button: MouseButton::Right, .. } | Event::Key { key: Key::APPS, down: true, .. });
    if !asked {
        return None;
    }
    let (back, below) = match cx.target() {
        Some(n) if n == NodeId::new(ID_BACK, 0) => (true, s.toolbar.back_r),
        Some(n) if n == NodeId::new(ID_FORWARD, 0) => (false, s.toolbar.forward_r),
        _ => return None,
    };
    tab::history_menu(s, cx, back, Anchor::Below(below)).then_some(Reply::Redraw)
}
