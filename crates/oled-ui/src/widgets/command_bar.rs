//! CommandBar: a row of labelled commands that folds into a More menu when it runs out of room, in two styles. The bar is
//! the Folio command bar (44 high, padding 0 8, gap 2, a rule under it); the band is the Tasks command band (a 44 high
//! panel with a leading selection slot and an empty-state text). Items are Command, Menu, Plate, Destructive or Toggle
//! buttons in groups divided by a 1 x 20 separator, with a flexible spacer.
//!
//! Overflow: every button is measured at its full label; while they do not fit, the foldable button with the highest
//! fold rank (the rightmost of equal ranks) moves to the top of the More menu, in bar order. A separator folds with the
//! last button of its group. Labels are never dropped and a button never turns icon-only. A folded button comes back
//! when the width fits it plus 8 px, so a bar being resized does not flicker.
//!
//! The bar is one Tab stop; the arrows, Home and End rove among its enabled buttons; Enter and Space act; Down (and a
//! click) on a menu button asks the screen to open its menu. The screen opens the menus (`CommandBarOut`), builds the
//! More menu with `more_menu` and tells the bar which menu is open.

use super::button::{height, measure, paint_face, ButtonKind, ButtonShow, Face, Metrics};
use crate::command::CommandId;
use crate::cx::{EventCx, LayoutCx, MenuItem, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{PointP, RectP, SizeP};
use crate::gfx::image::IconBitmap;
use crate::glyph::Glyph;
use crate::model::Align;
use crate::node::{Actions, Focusable, Node, NodeFlags, NodeId, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::strings::k;
use crate::text::Trim;
use crate::theme::TypeRole;

/// Whether (and in which order) a button may fold into the More menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// Always on the bar.
    Never,
    /// May fold: the highest rank folds first, the rightmost of equal ranks first.
    Rank(u8),
}

/// One button of the bar.
#[derive(Clone, Debug)]
pub struct CommandItem {
    pub id: CommandId,
    pub glyph: Glyph,
    pub label: Text,
    pub kind: ButtonKind,
    /// A chevron after the label and a menu to open (a Menu button always has one; a Plate button may).
    pub menu: bool,
    pub enabled: bool,
    /// The state of a Toggle button.
    pub on: bool,
    /// What it does, or why it is disabled.
    pub tip: Text,
    /// The shortcut, shown after the tip while the button is enabled.
    pub shortcut: Option<Text>,
    pub fold: Fold,
    /// The menu of a menu button, used as a submenu while the button is folded.
    pub submenu: Vec<MenuItem>,
    show: ButtonShow,
}

impl CommandItem {
    pub fn new(id: CommandId, glyph: Glyph, label: Text, kind: ButtonKind) -> CommandItem {
        CommandItem {
            id,
            glyph,
            label,
            kind,
            menu: kind == ButtonKind::Menu,
            enabled: true,
            on: false,
            tip: Text::from(""),
            shortcut: None,
            fold: Fold::Never,
            submenu: Vec::new(),
            show: ButtonShow::Live,
        }
    }

    pub fn tip(mut self, t: Text) -> CommandItem {
        self.tip = t;
        self
    }

    pub fn shortcut(mut self, t: Text) -> CommandItem {
        self.shortcut = Some(t);
        self
    }

    pub fn fold(mut self, rank: u8) -> CommandItem {
        self.fold = Fold::Rank(rank);
        self
    }

    pub fn with_menu(mut self, items: Vec<MenuItem>) -> CommandItem {
        self.menu = true;
        self.submenu = items;
        self
    }

    pub fn enabled(mut self, on: bool) -> CommandItem {
        self.enabled = on;
        self
    }

    pub fn on(mut self, on: bool) -> CommandItem {
        self.on = on;
        self
    }

    fn chevron(&self) -> bool {
        self.menu || self.kind == ButtonKind::Menu
    }

    /// The tooltip and accessible description: the tip and, for a live button, the shortcut after it.
    fn description(&self) -> Option<Text> {
        let shortcut = self.shortcut.as_ref().filter(|_| self.enabled);
        match (self.tip.is_empty(), shortcut) {
            (true, None) => None,
            (false, None) => Some(self.tip.clone()),
            (true, Some(s)) => Some(s.clone()),
            (false, Some(s)) => Some(Text::from(format!("{}{}{}", self.tip, CHORD_SEP, s))),
        }
    }
}

/// The separator between a tip and its shortcut in a description (the tooltip splits on it).
const CHORD_SEP: &str = " \u{b7} "; // lint: not UI

/// What the bar holds, left to right.
#[derive(Clone, Debug)]
pub enum BarEntry {
    Item(CommandItem),
    /// A divider between two groups: 1 x 20, 6 px on each side. It folds with the last button of its group.
    Separator,
    /// Flexible space: what the other entries leave over.
    Spacer,
    /// The More button (three dots, the kit's label): it opens the menu `more_menu` builds.
    More,
}

/// The two looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarStyle {
    /// The Folio command bar: 44 high, a rule under it.
    Bar,
    /// The Tasks command band: a panel with the selection at its left.
    Band,
}

/// The leading slot of a band: the selected thing.
#[derive(Clone, Debug)]
pub struct BandSelection {
    pub glyph: Glyph,
    pub name: Text,
    /// "3 processes".
    pub count: Option<Text>,
}

/// What the bar tells its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandBarOut {
    /// A plain command was chosen.
    Command(CommandId),
    /// A menu button asks for its menu, to open below the rect.
    OpenMenu(CommandId, RectP),
    /// The More button asks for the More menu, to open below the rect.
    OpenMore(RectP),
}

/// The slot of the first entry's node; the group node is slot 0.
const BASE_SLOT: u32 = 100;
/// Layout constants, logical px.
const GAP: i32 = 2;
const SEP_W: i32 = 1;
const SEP_H: i32 = 20;
const SEP_SIDE: i32 = 6;
const HYSTERESIS: i32 = 8;
const BAR_PAD: (i32, i32) = (8, 8);
const BAND_PAD: (i32, i32) = (14, 6);
const NAME_MAX: i32 = 200;
const SEL_GAP: i32 = 8;
const COUNT_GAP: i32 = 6;
const RULE_ALPHA: u32 = 30;

/// An element of one row: a visible button (by entry index), a separator or a spacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Elem {
    Item(usize),
    Sep,
    Spacer,
}

/// Where the selection slot's parts are.
#[derive(Clone, Copy, Debug, Default)]
struct SelLayout {
    icon: RectP,
    name: RectP,
    count: Option<RectP>,
    sep: RectP,
}

/// The command bar or band.
pub struct CommandBar {
    id: WidgetId,
    style: BarStyle,
    name: Text,
    entries: Vec<BarEntry>,
    selection: Option<BandSelection>,
    /// The picture the selection slot paints in the glyph's place.
    selection_icon: Option<IconBitmap>,
    empty_text: Option<Text>,
    rule: bool,
    open: Option<CommandId>,
    more_open: bool,
    /// Entries folded into the More menu, in the order they folded (the last one comes back first).
    folded: Vec<usize>,
    /// The entry that is the Tab stop.
    cur: Option<usize>,
    show_more: ButtonShow,
    // From the last layout.
    rect: RectP,
    slots: Vec<(usize, RectP)>,
    seps: Vec<RectP>,
    metrics: Vec<Metrics>,
    sel: Option<SelLayout>,
    empty_rect: RectP,
}

impl CommandBar {
    /// A bar takes the nodes of `id` itself.
    pub fn new(id: WidgetId, style: BarStyle, entries: Vec<BarEntry>) -> CommandBar {
        CommandBar {
            id,
            style,
            name: Text::from(""),
            entries,
            selection: None,
            selection_icon: None,
            empty_text: None,
            rule: style == BarStyle::Bar,
            open: None,
            more_open: false,
            folded: Vec::new(),
            cur: None,
            show_more: ButtonShow::Live,
            rect: RectP::EMPTY,
            slots: Vec::new(),
            seps: Vec::new(),
            metrics: Vec::new(),
            sel: None,
            empty_rect: RectP::EMPTY,
        }
    }

    /// The accessible name of the toolbar.
    pub fn set_name(&mut self, t: Text) {
        self.name = t;
    }

    /// A band shows this thing at its left; None shows the empty-state text (when there is one) instead of the buttons.
    pub fn set_selection(&mut self, s: Option<BandSelection>) {
        self.selection = s;
    }

    /// The picture of the selection's slot (the thing's own icon); None paints the selection's glyph.
    pub fn set_selection_icon(&mut self, icon: Option<IconBitmap>) {
        self.selection_icon = icon;
    }

    /// The picture of the selection's slot, when there is one.
    pub fn selection_icon(&self) -> Option<&IconBitmap> {
        self.selection_icon.as_ref()
    }

    /// The text a band shows with nothing selected.
    pub fn set_empty_text(&mut self, t: Option<Text>) {
        self.empty_text = t;
    }

    /// Draws (or not) the rule under a bar.
    pub fn set_rule(&mut self, on: bool) {
        self.rule = on;
    }

    /// The button whose menu is open (its open plate and the chevron up); None when no menu of the bar is open.
    pub fn set_open(&mut self, id: Option<CommandId>) {
        self.open = id;
    }

    /// The More menu is open.
    pub fn set_more_open(&mut self, on: bool) {
        self.more_open = on;
    }

    /// Forces a state of a button for a still picture; the id of the More button is None.
    pub fn show(&mut self, id: Option<CommandId>, s: ButtonShow) {
        match id {
            Some(id) => {
                if let Some(it) = self.item_mut(id) {
                    it.show = s;
                }
            }
            None => self.show_more = s,
        }
    }

    pub fn item_mut(&mut self, id: CommandId) -> Option<&mut CommandItem> {
        self.entries.iter_mut().find_map(|e| match e {
            BarEntry::Item(it) if it.id == id => Some(it),
            _ => None,
        })
    }

    pub fn item(&self, id: CommandId) -> Option<&CommandItem> {
        self.entries.iter().find_map(|e| match e {
            BarEntry::Item(it) if it.id == id => Some(it),
            _ => None,
        })
    }

    pub fn set_enabled(&mut self, id: CommandId, on: bool) {
        if let Some(it) = self.item_mut(id) {
            it.enabled = on;
        }
    }

    pub fn set_on(&mut self, id: CommandId, on: bool) {
        if let Some(it) = self.item_mut(id) {
            it.on = on;
        }
    }

    pub fn set_tip(&mut self, id: CommandId, tip: Text) {
        if let Some(it) = self.item_mut(id) {
            it.tip = tip;
        }
    }

    pub fn set_label(&mut self, id: CommandId, label: Text) {
        if let Some(it) = self.item_mut(id) {
            it.label = label;
        }
    }

    /// The commands on the bar after the last layout, left to right.
    pub fn visible(&self) -> Vec<CommandId> {
        self.slots.iter().filter_map(|(i, _)| self.command_at(*i)).collect()
    }

    /// The commands folded into the More menu after the last layout, in bar order.
    pub fn folded_ids(&self) -> Vec<CommandId> {
        self.folded_sorted().into_iter().filter_map(|i| self.command_at(i)).collect()
    }

    /// How many separators the last layout drew.
    pub fn separators(&self) -> usize {
        self.seps.len()
    }

    /// The tooltip text of a command's button: the tip and the shortcut, or the reason it is disabled.
    pub fn description_of(&self, id: CommandId) -> Option<Text> {
        self.item(id).and_then(CommandItem::description)
    }

    /// The node of a command's button.
    pub fn node_of(&self, id: CommandId) -> Option<NodeId> {
        let i = self.entries.iter().position(|e| matches!(e, BarEntry::Item(it) if it.id == id))?;
        Some(self.node(i))
    }

    /// The node of the More button.
    pub fn more_node(&self) -> Option<NodeId> {
        self.entries.iter().position(|e| matches!(e, BarEntry::More)).map(|i| self.node(i))
    }

    /// The rect of a command's button after the last layout (None while it is folded).
    pub fn rect_of(&self, id: CommandId) -> Option<RectP> {
        let i = self.entries.iter().position(|e| matches!(e, BarEntry::Item(it) if it.id == id))?;
        self.slots.iter().find(|(e, _)| *e == i).map(|(_, r)| *r)
    }

    /// The rect of the More button after the last layout (None while it is not shown).
    pub fn more_rect(&self) -> Option<RectP> {
        let i = self.entries.iter().position(|e| matches!(e, BarEntry::More))?;
        self.slots.iter().find(|(e, _)| *e == i).map(|(_, r)| *r)
    }

    /// Damages the buttons whose menu is open (their open plate and chevron, ring included), before a set_open or a
    /// set_more_open changes them.
    pub fn damage_open(&self, cx: &mut EventCx) {
        let open = self.open.and_then(|id| self.rect_of(id));
        let more = if self.more_open { self.more_rect() } else { None };
        for r in [open, more].into_iter().flatten() {
            cx.damage_ringed(r);
        }
    }

    /// The More menu: the folded buttons in bar order, then a separator, then `own` (the menu's own items).
    pub fn more_menu(&self, own: Vec<MenuItem>) -> Vec<MenuItem> {
        let mut out: Vec<MenuItem> = self
            .folded_sorted()
            .into_iter()
            .filter_map(|i| match self.entries.get(i) {
                Some(BarEntry::Item(it)) => Some(folded_row(it)),
                _ => None,
            })
            .collect();
        if !out.is_empty() && !own.is_empty() {
            out.push(MenuItem::Separator);
        }
        out.extend(own);
        out
    }

    fn command_at(&self, i: usize) -> Option<CommandId> {
        match self.entries.get(i) {
            Some(BarEntry::Item(it)) => Some(it.id),
            _ => None,
        }
    }

    fn folded_sorted(&self) -> Vec<usize> {
        let mut v = self.folded.clone();
        v.sort_unstable();
        v
    }

    fn group_node(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }

    fn node(&self, entry: usize) -> NodeId {
        NodeId::new(self.id, BASE_SLOT + entry as u32)
    }

    fn entry_of(&self, n: NodeId) -> Option<usize> {
        if n.owner() != self.id || n.slot() < BASE_SLOT {
            return None;
        }
        let i = (n.slot() - BASE_SLOT) as usize;
        (i < self.entries.len()).then_some(i)
    }

    /// True when the entry is a button that answers the pointer and the keys.
    fn live(&self, i: usize) -> bool {
        match self.entries.get(i) {
            Some(BarEntry::Item(it)) => it.enabled,
            Some(BarEntry::More) => true,
            _ => false,
        }
    }

    /// The empty state of a band: nothing selected and a text to say so.
    fn empty_state(&self) -> bool {
        self.style == BarStyle::Band && self.selection.is_none() && self.empty_text.is_some()
    }

    /// The row for the entries not in `hidden`: separators collapse to one between two buttons and never lead or trail.
    fn elems(&self, hidden: &[bool]) -> Vec<Elem> {
        let mut out = Vec::new();
        let (mut pending, mut region_has) = (false, false);
        for (i, e) in self.entries.iter().enumerate() {
            match e {
                BarEntry::Item(_) | BarEntry::More => {
                    if hidden[i] {
                        continue;
                    }
                    if pending && region_has {
                        out.push(Elem::Sep);
                    }
                    pending = false;
                    out.push(Elem::Item(i));
                    region_has = true;
                }
                BarEntry::Separator => pending = region_has,
                BarEntry::Spacer => {
                    pending = false;
                    region_has = false;
                    out.push(Elem::Spacer);
                }
            }
        }
        out
    }

    /// The width a row needs, physical px (spacers count nothing).
    fn row_width(&self, elems: &[Elem], cx: &LayoutCx) -> i32 {
        let sep = cx.px(SEP_W) + 2 * cx.px(SEP_SIDE);
        let mut w = 0;
        let mut prev_item = false;
        for e in elems {
            match *e {
                Elem::Item(i) => {
                    if prev_item {
                        w += cx.px(GAP);
                    }
                    w += self.metrics[i].total_w;
                    prev_item = true;
                }
                Elem::Sep => {
                    w += sep;
                    prev_item = false;
                }
                Elem::Spacer => prev_item = false,
            }
        }
        w
    }

    /// The next button to fold: the highest rank among the ones still on the bar, the rightmost of equal ranks.
    fn next_fold(&self, hidden: &[bool]) -> Option<usize> {
        let mut best: Option<(u8, usize)> = None;
        for (i, e) in self.entries.iter().enumerate() {
            if let BarEntry::Item(it) = e {
                if let Fold::Rank(r) = it.fold {
                    if !hidden[i] && best.is_none_or(|(br, _)| r >= br) {
                        best = Some((r, i));
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// The tab stop: the entry that last held the focus if it can still take it, else the first live button.
    fn stop(&self, shown: &[usize]) -> Option<usize> {
        self.cur
            .filter(|c| shown.contains(c) && self.live(*c))
            .or_else(|| shown.iter().copied().find(|i| self.live(*i)))
    }

    fn activate(&self, i: usize) -> Option<CommandBarOut> {
        let rect = self.slots.iter().find(|(e, _)| *e == i).map(|(_, r)| *r)?;
        match self.entries.get(i)? {
            BarEntry::Item(it) if it.enabled => {
                if it.chevron() {
                    Some(CommandBarOut::OpenMenu(it.id, rect))
                } else {
                    Some(CommandBarOut::Command(it.id))
                }
            }
            BarEntry::More => Some(CommandBarOut::OpenMore(rect)),
            _ => None,
        }
    }

    fn opens_menu(&self, i: usize) -> bool {
        match self.entries.get(i) {
            Some(BarEntry::Item(it)) => it.enabled && it.chevron(),
            Some(BarEntry::More) => true,
            _ => false,
        }
    }

    fn item_event(&mut self, cx: &mut EventCx, i: usize, ev: &Event) -> Option<CommandBarOut> {
        match ev {
            Event::FocusIn(_) => {
                if self.cur != Some(i) {
                    self.cur = Some(i);
                    cx.relayout();
                }
                None
            }
            Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => self.activate(i),
            Event::Key { key: Key::ENTER, down: true, .. } => {
                cx.consume();
                self.activate(i)
            }
            Event::Key { key: Key::SPACE, down, .. } => {
                cx.consume();
                if *down {
                    None
                } else {
                    self.activate(i)
                }
            }
            Event::Key { key: Key::DOWN, down: true, .. } if self.opens_menu(i) => {
                cx.consume();
                self.activate(i)
            }
            Event::Key { key, down: true, .. } => {
                let live: Vec<usize> = self.slots.iter().map(|(e, _)| *e).filter(|e| self.live(*e)).collect();
                let at = live.iter().position(|e| *e == i)?;
                let to = match *key {
                    Key::LEFT => at.saturating_sub(1),
                    Key::RIGHT => (at + 1).min(live.len() - 1),
                    Key::HOME => 0,
                    Key::END => live.len() - 1,
                    _ => return None,
                };
                cx.consume();
                cx.set_focus(self.node(live[to]));
                None
            }
            _ => None,
        }
    }
}

/// A folded button as a row of the More menu.
fn folded_row(it: &CommandItem) -> MenuItem {
    if it.chevron() && !it.submenu.is_empty() {
        return MenuItem::Submenu { label: it.label.clone(), glyph: Some(it.glyph), items: it.submenu.clone() };
    }
    MenuItem::Custom {
        id: it.id,
        label: it.label.clone(),
        glyph: Some(it.glyph),
        chord: it.shortcut.clone(),
        enabled: it.enabled,
        checked: (it.kind == ButtonKind::Toggle).then_some(it.on),
        note: if it.enabled || it.tip.is_empty() { None } else { Some(it.tip.clone()) },
        danger: it.kind == ButtonKind::Destructive,
    }
}

impl Widget for CommandBar {
    type Out = CommandBarOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
        self.slots.clear();
        self.seps.clear();
        self.sel = None;
        let n = self.entries.len();
        // Every button at its full label.
        let lang = cx.lang();
        let mut metrics = Vec::with_capacity(n);
        for e in &self.entries {
            metrics.push(match e {
                BarEntry::Item(it) => measure(cx, it.kind, true, it.chevron(), &it.label),
                BarEntry::More => measure(cx, ButtonKind::Command, true, false, &lang.kit(k::KIT_MORE)),
                _ => Metrics::default(),
            });
        }
        self.metrics = metrics;
        let (pad_l, pad_r) = if self.style == BarStyle::Band { BAND_PAD } else { BAR_PAD };
        let (pad_l, pad_r) = (cx.px(pad_l), cx.px(pad_r));
        let h = cx.px(cx.tokens().size.toolbar_h);
        let band = RectP::wh(rect.l, rect.t + (rect.h() - h) / 2, rect.w(), h);
        cx.push(Node::new(self.group_node(), Role::Toolbar, rect).label(self.name.clone()));
        let btn_h = height(cx, ButtonKind::Command);
        let y = band.t + (band.h() - btn_h) / 2;
        let mut x = band.l + pad_l;
        let mut avail = rect.w() - pad_l - pad_r;
        // The selection slot of a band, before the buttons.
        if self.empty_state() {
            self.empty_rect = RectP { l: x, t: band.t, r: band.r - pad_r, b: band.b };
            self.folded.clear();
            return;
        }
        if let (BarStyle::Band, Some(sel)) = (self.style, self.selection.as_ref()) {
            let icon = cx.px(cx.tokens().size.icon_s);
            let (name_f, count_f) = (cx.font(TypeRole::BodyStrong), cx.font(TypeRole::Caption));
            let name_w = cx.text().width(&sel.name, name_f).min(cx.px(NAME_MAX));
            let count_w = sel.count.as_ref().map(|c| cx.text().width(c, count_f));
            let icon_r = RectP::wh(x, band.t + (band.h() - icon) / 2, icon, icon);
            let name_r = RectP::wh(icon_r.r + cx.px(SEL_GAP), band.t, name_w, band.h());
            let mut end = name_r.r;
            let count = count_w.map(|w| {
                let r = RectP::wh(end + cx.px(COUNT_GAP), band.t, w, band.h());
                end = r.r;
                r
            });
            let sep_x = end + cx.px(SEP_SIDE);
            let sep = RectP::wh(sep_x, band.t + (band.h() - cx.px(SEP_H)) / 2, cx.px(SEP_W).max(1), cx.px(SEP_H));
            let slot_end = sep.r + cx.px(SEP_SIDE);
            avail -= slot_end - x;
            x = slot_end;
            self.sel = Some(SelLayout { icon: icon_r, name: name_r, count, sep });
        }
        // Which buttons stay: bring back what fits with the margin, then fold until the rest fits.
        let mut hidden = vec![false; n];
        for &i in &self.folded {
            if i < n {
                hidden[i] = true;
            }
        }
        while let Some(&last) = self.folded.last() {
            hidden[last] = false;
            let w = self.row_width(&self.elems(&hidden), cx);
            if w + cx.px(HYSTERESIS) <= avail {
                self.folded.pop();
            } else {
                hidden[last] = true;
                break;
            }
        }
        loop {
            let w = self.row_width(&self.elems(&hidden), cx);
            if w <= avail {
                break;
            }
            let Some(next) = self.next_fold(&hidden) else { break };
            hidden[next] = true;
            self.folded.push(next);
        }
        self.folded.retain(|i| *i < n);
        // Place the row.
        let elems = self.elems(&hidden);
        let free = (avail - self.row_width(&elems, cx)).max(0);
        let spacers = elems.iter().filter(|e| **e == Elem::Spacer).count() as i32;
        let shown: Vec<usize> =
            elems.iter().filter_map(|e| if let Elem::Item(i) = e { Some(*i) } else { None }).collect();
        let stop = self.stop(&shown);
        let mut prev_item = false;
        for e in &elems {
            match *e {
                Elem::Item(i) => {
                    if prev_item {
                        x += cx.px(GAP);
                    }
                    let w = self.metrics[i].total_w;
                    let r = RectP::wh(x, y, w, btn_h);
                    x += w;
                    prev_item = true;
                    self.slots.push((i, r));
                    let (label, flags, desc, enabled) = match &self.entries[i] {
                        BarEntry::Item(it) => {
                            let mut f = NodeFlags::HOVER_FADE;
                            if !it.enabled {
                                f = f | NodeFlags::DISABLED;
                            }
                            if it.kind == ButtonKind::Toggle && it.on {
                                f = f | NodeFlags::CHECKED;
                            }
                            if it.chevron() {
                                f = f | NodeFlags::EXPANDABLE;
                                if self.open == Some(it.id) {
                                    f = f | NodeFlags::EXPANDED;
                                }
                            }
                            (it.label.clone(), f, it.description(), it.enabled)
                        }
                        _ => {
                            let mut f = NodeFlags::HOVER_FADE | NodeFlags::EXPANDABLE;
                            if self.more_open {
                                f = f | NodeFlags::EXPANDED;
                            }
                            (lang.kit(k::KIT_MORE), f, None, true)
                        }
                    };
                    let focus = if !enabled {
                        Focusable::No
                    } else if Some(i) == stop {
                        Focusable::Tab
                    } else {
                        Focusable::Roving
                    };
                    let mut node = Node::new(self.node(i), Role::Button, r)
                        .parent(self.group_node())
                        .flags(flags)
                        .focus(focus)
                        .label(label)
                        .actions(Actions::CLICK | Actions::FOCUS);
                    if let Some(d) = desc {
                        node = node.description(d);
                    }
                    cx.push(node);
                }
                Elem::Sep => {
                    x += cx.px(SEP_SIDE);
                    let sep_h = cx.px(SEP_H);
                    self.seps.push(RectP::wh(x, band.t + (band.h() - sep_h) / 2, cx.px(SEP_W).max(1), sep_h));
                    x += cx.px(SEP_W) + cx.px(SEP_SIDE);
                    prev_item = false;
                }
                Elem::Spacer => {
                    x += free / spacers.max(1);
                    prev_item = false;
                }
            }
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        let c = cx.tokens().color.clone();
        let hc = cx.tokens().high_contrast;
        let h = cx.px(cx.tokens().size.toolbar_h);
        let band = RectP::wh(self.rect.l, self.rect.t + (self.rect.h() - h) / 2, self.rect.w(), h);
        match self.style {
            BarStyle::Band => {
                let radius = cx.px(cx.tokens().radius.m);
                cx.fill(band, radius, c.fill_band);
                cx.stroke(band, radius, cx.px(1).max(1), c.rim_band);
            }
            BarStyle::Bar if self.rule => {
                let line = cx.px(1).max(1);
                cx.fill(RectP { l: band.l, t: band.b - line, r: band.r, b: band.b }, 0, c.separator);
            }
            BarStyle::Bar => {}
        }
        // Under high contrast the band is a Highlight plate: everything on it is HighlightText.
        let (name_ink, quiet_ink) =
            if hc && self.style == BarStyle::Band { (c.fg_hot, c.fg_hot) } else { (c.fg_primary, c.fg_tertiary) };
        if self.empty_state() {
            if let Some(t) = &self.empty_text {
                cx.text_in(t, TypeRole::Caption, self.empty_rect, Align::Start, Trim::End, quiet_ink);
            }
            return;
        }
        if let (Some(sel), Some(l)) = (self.selection.as_ref(), self.sel.as_ref()) {
            match &self.selection_icon {
                Some(bmp) => cx.image(bmp, PointP { x: l.icon.l, y: l.icon.t }, l.icon.w(), 255),
                None => cx.glyph(l.icon, sel.glyph, name_ink),
            }
            cx.text_in(&sel.name, TypeRole::BodyStrong, l.name, Align::Start, Trim::End, name_ink);
            if let (Some(count), Some(r)) = (sel.count.as_ref(), l.count) {
                cx.text_in(count, TypeRole::Caption, r, Align::Start, Trim::End, quiet_ink);
            }
            cx.fill(l.sep, 0, if hc { name_ink } else { c.separator.with_a(RULE_ALPHA) });
        }
        for r in &self.seps {
            cx.fill(*r, 0, if hc { name_ink } else { c.separator.with_a(RULE_ALPHA) });
        }
        let lang = cx.lang();
        let more_label = lang.kit(k::KIT_MORE);
        for (i, r) in &self.slots {
            let face = match &self.entries[*i] {
                BarEntry::Item(it) => Face {
                    kind: it.kind,
                    label: &it.label,
                    glyph: Some(it.glyph),
                    chevron: it.chevron(),
                    enabled: it.enabled,
                    on: it.on,
                    open: self.open == Some(it.id),
                    danger: false,
                    busy: false,
                    show: it.show,
                    on_band: self.style == BarStyle::Band,
                    metrics: self.metrics[*i],
                },
                _ => Face {
                    kind: ButtonKind::Command,
                    label: &more_label,
                    glyph: Some(Glyph::LineMore),
                    chevron: false,
                    enabled: true,
                    on: false,
                    open: self.more_open,
                    danger: false,
                    busy: false,
                    show: self.show_more,
                    on_band: self.style == BarStyle::Band,
                    metrics: self.metrics[*i],
                },
            };
            paint_face(cx, self.node(*i), *r, &face);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<CommandBarOut> {
        let i = cx.target().and_then(|t| self.entry_of(t))?;
        self.item_event(cx, i, ev)
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        SizeP { w: 0, h: cx.px(cx.tokens().size.toolbar_h) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::SizeL;
    use crate::harness::Harness;
    use crate::theme::Tokens;
    use crate::widgets::paint::Host;

    fn bar() -> CommandBar {
        let copy = CommandItem::new(CommandId(1), Glyph::CmdCopy, Text::from("Copy"), ButtonKind::Command)
            .tip(Text::from("Copy the selection"))
            .shortcut(Text::from("Ctrl+C"));
        let paste = CommandItem::new(CommandId(2), Glyph::CmdPaste, Text::from("Paste"), ButtonKind::Command)
            .tip(Text::from("The clipboard is empty"))
            .shortcut(Text::from("Ctrl+V"))
            .enabled(false);
        let bare = CommandItem::new(CommandId(3), Glyph::CmdRename, Text::from("Rename"), ButtonKind::Command);
        let mut b = CommandBar::new(
            WidgetId(3),
            BarStyle::Bar,
            vec![BarEntry::Item(copy), BarEntry::Item(paste), BarEntry::Item(bare)],
        );
        b.set_name(Text::from("Commands"));
        b
    }

    #[test]
    fn the_tooltip_is_what_it_does_and_its_shortcut_or_the_reason_it_is_disabled() {
        let b = bar();
        assert_eq!(b.description_of(CommandId(1)).as_deref(), Some("Copy the selection \u{b7} Ctrl+C"));
        assert_eq!(b.description_of(CommandId(2)).as_deref(), Some("The clipboard is empty"));
        assert_eq!(b.description_of(CommandId(3)), None);
        let mut h = Harness::new(Host::new(b, (0, 0, 600, 44)), SizeL { w: 600, h: 44 }, 96, Tokens::oled());
        h.render();
        let nodes: Vec<_> = h.dispatcher().frame.iter().cloned().collect();
        let node = |slot: u32| nodes.iter().find(|n| n.id.slot() == slot).unwrap().clone();
        assert_eq!(node(100).description.as_deref(), Some("Copy the selection \u{b7} Ctrl+C"));
        let paste = node(101);
        assert!(paste.flags.contains(NodeFlags::DISABLED), "a disabled button keeps its node so its reason can show");
        assert_eq!(paste.description.as_deref(), Some("The clipboard is empty"));
        assert_eq!(node(0).role, Role::Toolbar);
    }
}
