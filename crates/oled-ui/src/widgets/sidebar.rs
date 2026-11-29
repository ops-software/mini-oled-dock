//! SidebarList (F-K1, P2-kit 2.6): the Settings nav's rows pixel for pixel (R1: settings_view.rs paint_nav_entry and
//! Surface::plate), plus the tree, sections, trailing text and drop target the files app needs (SPEC-files 5.2.4).

use super::paint::{fg_ink, lerp_ink, paint_plate, paint_select_bar, PlateState};
use super::progress::{paint_capacity, CAPACITY_H};
use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{PointP, RectP, SizeP};
use crate::glyph::Glyph;
use crate::model::{Align, FgRole};
use crate::node::{Actions, Cursor, Focusable, Node, NodeFlags, NodeId, NodeValue, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::text::Trim;
use crate::theme::{Ink, TypeRole};
use crate::tokens::TYPEAHEAD_RESET;
use crate::w3::IconBitmap;
use std::rc::Rc;

/// One entry of a sidebar.
pub struct SidebarItem {
    pub key: u64,
    pub label: Text,
    pub glyph: Option<Glyph>,
    pub icon: Option<Rc<IconBitmap>>,
    pub depth: u16,
    pub expandable: bool,
    pub expanded: bool,
    pub section: bool,
    pub trailing: Option<(Text, FgRole)>,
    pub disabled: bool,
    pub busy: bool,
}

/// A sidebar's row height and inset, logical px.
pub struct SidebarStyle {
    /// 36 = today's Settings nav, 28 = files.
    pub row_h: i32,
    /// 8.
    pub inset: i32,
}

/// A sidebar entry's height, logical px (Folio's sidebar), and a section label's.
pub const ENTRY_H: i32 = 32;
pub const SECTION_H: i32 = 30;
/// A drive entry's height: its name line and its capacity bar.
pub const DRIVE_H: i32 = 46;
/// A rail entry's height and the width of one in the collapsed rail.
pub const RAIL_H: i32 = 36;
pub const RAIL_COLLAPSED_W: i32 = 32;

/// The style of a sidebar of entries (use with `NavLook::Entries`) and of a rail (with `NavLook::Rail`).
pub const ENTRIES_STYLE: SidebarStyle = SidebarStyle { row_h: ENTRY_H, inset: 8 };
pub const RAIL_STYLE: SidebarStyle = SidebarStyle { row_h: RAIL_H, inset: 8 };

/// How a list draws its entries. The default keeps the old look and geometry; the others are opt-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NavLook {
    /// The rows of the Settings nav and the files tree, as before.
    #[default]
    Classic,
    /// Sidebar entries: art or glyph 16, 32 high, sections 30 high, drive entries 46 high.
    Entries,
    /// A rail: 36 high entries 2 apart, the current glyph in the accent; collapsed, 32 wide entries with the glyph only.
    Rail { collapsed: bool },
}

/// The action at the right end of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    /// A pin shown while the entry is under the pointer: its own hit target, with the entry's tooltip text for it.
    Pin,
    /// An arrow always shown: the entry hands off to another program (the entry itself is the target).
    External,
}

/// The second line of a drive entry: its free space and how full it is.
#[derive(Clone, Debug)]
pub struct DriveLine {
    pub free: Text,
    /// 0.0 to 1.0; over 0.9 the bar and the free space take the attention colour.
    pub used: f32,
}

/// What an entry has beyond a SidebarItem, keyed by the item's key (see `SidebarList::set_entry`).
#[derive(Clone, Debug, Default)]
pub struct NavEntry {
    /// The entry's tooltip; a collapsed rail shows the label when there is none.
    pub tip: Option<Text>,
    /// The trailing action and, for a pin, its tooltip.
    pub action: Option<(NavAction, Text)>,
    /// Makes it a drive entry.
    pub drive: Option<DriveLine>,
    /// The drive is not ready: art at half opacity, the text off and this note at the right.
    pub not_ready: Option<Text>,
    /// Placed at the bottom of the list, in order (a rail's foot).
    pub foot: bool,
}

/// What a list of entries tells its screen: what a plain list tells, or a click on an entry's pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavOut {
    Entry(SidebarOut),
    Action(u64),
}

/// What a sidebar tells its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarOut {
    Activated(u64),
    Expand(u64, bool),
    ContextMenu(u64, PointP),
}

/// The glyph's size, its left offset and the label's offset after a glyph, logical px (paint_nav_entry).
const ICON: i32 = 16;
const GLYPH_X: i32 = 12;
const LABEL_X: i32 = 40;
/// The right margin of the label and of the trailing text.
const RIGHT: i32 = 8;
const TRAIL_RIGHT: i32 = 12;
/// One depth level's indent and the expander's box.
const INDENT: i32 = 16;
const EXPANDER: i32 = 12;
/// The right padding of an entry, the top of a drive's capacity bar and the share of a drive that counts as full.
const NAV_RIGHT: i32 = 10;
const DRIVE_BAR_TOP: i32 = 33;
const FULL: f32 = 0.9;
const ELLIPSIS: &str = "\u{2026}"; // lint: not UI
/// The nav bar's width and, off the 36 px rows, its height.
const BAR_W: i32 = 3;
const BAR_H: i32 = 16;
/// The drop target's rim, in logical px times two.
const DROP_RIM_X2: i32 = 3;

/// A navigation list with sections, a tree and a current entry.
pub struct SidebarList {
    id: WidgetId,
    style: SidebarStyle,
    items: Vec<SidebarItem>,
    current: Option<u64>,
    drop_target: Option<u64>,
    look: NavLook,
    entries: Vec<(u64, NavEntry)>,
    /// An entry drawn as if the pointer were over it (the gallery's still scenes).
    shown_hot: Option<u64>,
    rect: RectP,
    /// The scale of the last layout.
    scale: crate::geom::Scale,
    /// The rows' plates (inset in the rect), set by layout.
    rows: Vec<RectP>,
    /// The type-ahead text and when its last character came.
    typeahead: (String, u64),
}

impl SidebarList {
    pub fn new(id: WidgetId, style: SidebarStyle) -> SidebarList {
        SidebarList {
            id,
            style,
            items: Vec::new(),
            current: None,
            drop_target: None,
            look: NavLook::Classic,
            entries: Vec::new(),
            shown_hot: None,
            rect: RectP::EMPTY,
            scale: Default::default(),
            rows: Vec::new(),
            typeahead: (String::new(), 0),
        }
    }

    /// The entries; the focused one stays focused by its key, and the list is laid out again.
    pub fn set_items(&mut self, cx: &mut EventCx, items: Vec<SidebarItem>) {
        let kept = cx.focused().and_then(|n| self.index_of(n)).map(|i| self.items[i].key);
        self.items = items;
        if let Some(i) = kept.and_then(|k| self.items.iter().position(|it| it.key == k)) {
            cx.set_focus(self.row_node(i));
        }
        cx.relayout();
    }

    /// The entries before any window exists (a screen's constructor has no EventCx to give set_items).
    pub fn with_items(mut self, items: Vec<SidebarItem>) -> SidebarList {
        self.items = items;
        self
    }

    /// The look (default: Classic).
    pub fn with_look(mut self, look: NavLook) -> SidebarList {
        self.look = look;
        self
    }

    pub fn set_look(&mut self, look: NavLook) {
        self.look = look;
    }

    /// What the entry `key` has beyond its item (replaces an earlier one).
    pub fn with_entry(mut self, key: u64, entry: NavEntry) -> SidebarList {
        self.put_entry(key, entry);
        self
    }

    pub fn set_entry(&mut self, key: u64, entry: NavEntry) {
        self.put_entry(key, entry);
    }

    /// Draws the entry `key` as if the pointer were over it, its pin showing: for a still scene.
    pub fn show_hot(&mut self, key: Option<u64>) {
        self.shown_hot = key;
    }

    /// Forgets every entry's extras.
    pub fn clear_entries(&mut self) {
        self.entries.clear();
    }

    fn put_entry(&mut self, key: u64, entry: NavEntry) {
        match self.entries.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = entry,
            None => self.entries.push((key, entry)),
        }
    }

    fn entry(&self, key: u64) -> Option<&NavEntry> {
        self.entries.iter().find(|(k, _)| *k == key).map(|(_, e)| e)
    }

    /// An entry's plate as the last layout placed it (physical px).
    pub fn entry_rect(&self, key: u64) -> Option<RectP> {
        self.items.iter().position(|it| it.key == key).and_then(|i| self.rows.get(i).copied())
    }

    /// The hit target of an entry's pin (physical px), when it has one.
    pub fn action_rect(&self, key: u64) -> Option<RectP> {
        let i = self.items.iter().position(|it| it.key == key)?;
        self.pin_rect(i, &|v| self.scale.px(v))
    }

    /// The tooltip an entry shows: its own text, or its label in a collapsed rail.
    pub fn tooltip(&self, key: u64) -> Option<Text> {
        let it = self.items.iter().find(|it| it.key == key)?;
        self.entry(key)
            .and_then(|e| e.tip.clone())
            .or_else(|| matches!(self.look, NavLook::Rail { collapsed: true }).then(|| it.label.clone()))
    }

    pub fn set_current(&mut self, key: Option<u64>) {
        self.current = key;
    }

    /// The entry a drag would drop on.
    pub fn set_drop_target(&mut self, key: Option<u64>) {
        self.drop_target = key;
    }

    /// The list's node (slot 0); the rows are slots 1 and up.
    pub fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }

    fn row_node(&self, i: usize) -> NodeId {
        NodeId::new(self.id, i as u32 + 1)
    }

    fn index_of(&self, n: NodeId) -> Option<usize> {
        (n.owner() == self.id && n.slot() >= 1).then(|| n.slot() as usize - 1).filter(|i| *i < self.items.len())
    }

    /// True for the rows that take the focus and the pointer.
    fn live(it: &SidebarItem) -> bool {
        !it.section && !it.disabled
    }

    /// The Tab stop: the current entry, else the first live one.
    fn stop(&self) -> Option<usize> {
        let cur = self.current.and_then(|k| self.items.iter().position(|it| it.key == k && Self::live(it)));
        cur.or_else(|| self.items.iter().position(Self::live))
    }

    /// The nearest live row from i in direction d (not i itself).
    fn step(&self, i: usize, d: isize) -> Option<usize> {
        let mut j = i as isize + d;
        while j >= 0 && (j as usize) < self.items.len() {
            if Self::live(&self.items[j as usize]) {
                return Some(j as usize);
            }
            j += d;
        }
        None
    }

    fn go(&self, cx: &mut EventCx, to: Option<usize>) {
        if let Some(j) = to {
            cx.set_focus(self.row_node(j));
            cx.consume();
        }
    }

    fn nav(&self) -> bool {
        self.look != NavLook::Classic
    }

    fn collapsed(&self) -> bool {
        self.look == NavLook::Rail { collapsed: true }
    }

    fn is_drive(&self, it: &SidebarItem) -> bool {
        self.nav() && self.entry(it.key).is_some_and(|e| e.drive.is_some())
    }

    /// The pin's hit target of row `i`: 24 square at the right end of the first line.
    fn pin_rect(&self, i: usize, px: &dyn Fn(i32) -> i32) -> Option<RectP> {
        let it = self.items.get(i)?;
        let on = !it.section
            && !self.collapsed()
            && matches!(self.entry(it.key)?.action, Some((NavAction::Pin, _)))
            && self.nav();
        let row = *self.rows.get(i)?;
        on.then(|| {
            let cy = self.line_centre(it, row, px);
            let side = px(24);
            RectP::wh(row.r - px(6) - side, cy - side / 2, side, side)
        })
    }

    /// The vertical centre of an entry's first line.
    fn line_centre(&self, it: &SidebarItem, row: RectP, px: &dyn Fn(i32) -> i32) -> i32 {
        if self.is_drive(it) {
            row.t + px(18)
        } else {
            (row.t + row.b) / 2
        }
    }

    fn pin_node(&self, i: usize) -> NodeId {
        NodeId::new(self.id, (self.items.len() + 1 + i) as u32)
    }

    fn action_index(&self, n: NodeId) -> Option<usize> {
        let base = self.items.len() + 1;
        (n.owner() == self.id && n.slot() as usize >= base)
            .then(|| n.slot() as usize - base)
            .filter(|i| *i < self.items.len())
    }

    /// Every row's plate and the bottom of the list, physical px. Classic: equal rows. Entries and rails: sections,
    /// drives and entries of their own heights, the foot entries at the bottom.
    fn plan(&self, rect: RectP, px: &dyn Fn(i32) -> i32) -> (Vec<RectP>, i32, i32) {
        let (inset, rh) = (px(self.style.inset), px(self.style.row_h));
        let (l, r) = (rect.l + inset, rect.r - inset);
        if !self.nav() {
            let rows = (0..self.items.len())
                .map(|i| RectP { l, t: rect.t + rh * i as i32, r, b: rect.t + rh * (i as i32 + 1) })
                .collect();
            let used = rh * self.items.len() as i32;
            return (rows, rect.t + used, used);
        }
        let gap = if matches!(self.look, NavLook::Rail { .. }) { px(2) } else { 0 };
        let height = |it: &SidebarItem| {
            if it.section {
                px(SECTION_H)
            } else if self.is_drive(it) {
                px(DRIVE_H)
            } else {
                rh
            }
        };
        let r = if self.collapsed() { (l + px(RAIL_COLLAPSED_W)).min(r.max(l)) } else { r };
        let foot = |it: &SidebarItem| self.entry(it.key).is_some_and(|e| e.foot);
        let mut rows = vec![RectP::EMPTY; self.items.len()];
        let (mut y, mut used) = (rect.b, 0);
        for (i, it) in self.items.iter().enumerate().rev().filter(|(_, it)| foot(it)) {
            let h = height(it);
            rows[i] = RectP { l, t: y - h, r, b: y };
            y -= h + gap;
            used += h + gap;
        }
        let mut top = rect.t;
        for (i, it) in self.items.iter().enumerate().filter(|(_, it)| !foot(it)) {
            let h = height(it);
            rows[i] = RectP { l, t: top, r, b: top + h };
            top += h + gap;
            used += h + gap;
        }
        let bottom = if self.items.iter().any(foot) { rect.b } else { top };
        (rows, bottom, (used - gap).max(0))
    }

    /// The expander's box of a row, physical px.
    fn expander(&self, row: RectP, depth: u16, px: &dyn Fn(i32) -> i32) -> RectP {
        let side = px(EXPANDER);
        RectP::wh(row.l + px(INDENT) * i32::from(depth), (row.t + row.b) / 2 - side / 2, side, side)
    }

    fn type_ahead(&mut self, cx: &mut EventCx, i: usize, c: char) {
        if c.is_control() || self.items.is_empty() {
            return;
        }
        let now = cx.now_ms();
        if now.saturating_sub(self.typeahead.1) > u64::from(TYPEAHEAD_RESET) {
            self.typeahead.0.clear();
        }
        if c.is_whitespace() && self.typeahead.0.is_empty() {
            return;
        }
        self.typeahead.0.extend(c.to_lowercase());
        self.typeahead.1 = now;
        let len = self.items.len();
        let start = if self.typeahead.0.chars().count() > 1 { i } else { (i + 1) % len };
        let found = (0..len)
            .map(|k| (start + k) % len)
            .find(|&r| Self::live(&self.items[r]) && self.items[r].label.to_lowercase().starts_with(&self.typeahead.0));
        self.go(cx, found);
    }
}

impl Widget for SidebarList {
    type Out = SidebarOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
        self.scale = cx.scale();
        let (rows, bottom, _) = self.plan(rect, &|v| cx.px(v));
        self.rows = rows;
        cx.push(Node::new(self.node_id(), Role::Tree, RectP { b: bottom, ..rect }));
        let stop = self.stop();
        for (i, it) in self.items.iter().enumerate() {
            let row = self.rows[i];
            if it.section {
                let node = Node::new(self.row_node(i), Role::Label, row).parent(self.node_id()).label(it.label.clone());
                cx.push(node);
                continue;
            }
            let mut flags = NodeFlags::HOVER_FADE;
            if self.current == Some(it.key) {
                flags = flags | NodeFlags::SELECTED;
            }
            if it.expandable {
                flags = flags | NodeFlags::EXPANDABLE;
            }
            if it.expanded {
                flags = flags | NodeFlags::EXPANDED;
            }
            if it.busy {
                flags = flags | NodeFlags::BUSY;
            }
            if it.disabled {
                flags = flags | NodeFlags::DISABLED;
            }
            let focus = if it.disabled {
                Focusable::No
            } else if Some(i) == stop {
                Focusable::Tab
            } else {
                Focusable::Roving
            };
            let mut actions = Actions::CLICK | Actions::FOCUS | Actions::CONTEXT_MENU;
            if it.expandable {
                actions = actions | if it.expanded { Actions::COLLAPSE } else { Actions::EXPAND };
            }
            let mut node = Node::new(self.row_node(i), Role::TreeItem, row)
                .parent(self.node_id())
                .flags(flags)
                .focus(focus)
                .label(it.label.clone())
                .value(NodeValue::Level(it.depth + 1))
                .actions(actions);
            if let Some(tip) = self.tooltip(it.key) {
                node = node.description(tip);
            }
            cx.push(node);
            if let Some(pin) = self.pin_rect(i, &|v| cx.px(v)) {
                let tip = self.entry(it.key).and_then(|e| e.action.as_ref()).map(|(_, t)| t.clone());
                let mut n = Node::new(self.pin_node(i), Role::Button, pin)
                    .parent(self.row_node(i))
                    .flags(NodeFlags::HOVER_FADE)
                    .actions(Actions::CLICK)
                    .cursor(Cursor::Arrow);
                if let Some(t) = tip {
                    n = n.label(t.clone()).description(t);
                }
                cx.push(n);
            }
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        if self.nav() {
            self.paint_nav(cx);
            return;
        }
        let c = cx.tokens().color.clone();
        let radius = cx.px(cx.tokens().radius.s);
        let icon = cx.px(ICON);
        for (i, (it, row)) in self.items.iter().zip(&self.rows).enumerate() {
            if !cx.visible(*row) {
                continue;
            }
            let (id, row) = (self.row_node(i), *row);
            let indent = cx.px(INDENT) * i32::from(it.depth);
            if it.section {
                let room = RectP { l: row.l + cx.px(GLYPH_X), r: row.r - cx.px(RIGHT), ..row };
                cx.text_in(&it.label, TypeRole::Section, room, Align::Start, Trim::End, c.fg_secondary);
                continue;
            }
            let current = self.current == Some(it.key);
            let live = !it.disabled;
            let t = if live { cx.hover_t(id) } else { 0.0 };
            let hot = t > 0.0;
            if live && (current || hot) {
                // Surface::plate: the fill, and a 1 px rim at 18 x min(a, 20) / 20.
                let top = if cx.pressed(id) { c.fill_press } else { c.fill_hover };
                let fill = if current { top } else { lerp_ink(Ink { a: 0, ..top }, top, t) };
                let rim_a = c.rim_hover.a * fill.a.min(c.fill_hover.a) / c.fill_hover.a.max(1);
                cx.fill(row, radius, fill);
                cx.stroke(row, radius, cx.px(1).max(1), Ink { a: rim_a, ..c.rim_hover });
            }
            if live && self.drop_target == Some(it.key) {
                cx.fill(row, radius, c.fill_hover);
                cx.stroke(row, radius, (cx.px(DROP_RIM_X2) + 1) / 2, c.rim_focus);
            }
            if current && live {
                // The 3 px bar on the left edge: 10 px in on the 36 px rows, else 16 px tall and centred.
                let (top, bottom) = if self.style.row_h == 36 {
                    (row.t + cx.px(10), row.b - cx.px(10))
                } else {
                    let h = cx.px(BAR_H);
                    (row.t + (row.h() - h) / 2, row.t + (row.h() - h) / 2 + h)
                };
                cx.fill(RectP { l: row.l, t: top, r: row.l + cx.px(BAR_W), b: bottom }, cx.px(1), c.nav_bar);
            }
            // Text and glyph: the current entry at full alpha, the others at FG_SECONDARY, lifted 25 on hover.
            let ink = if !live {
                c.fg_disabled
            } else if current {
                c.fg_hot
            } else {
                Ink { a: (c.fg_secondary.a + (25.0 * t).round() as u32).min(255), ..c.fg_secondary }
            };
            if it.expandable && (hot || it.expanded) && live {
                let g = if it.expanded { Glyph::ChevronDown } else { Glyph::ChevronRight };
                cx.glyph(self.expander(row, it.depth, &|v| cx.px(v)), g, c.fg_secondary);
            }
            let has_icon = it.glyph.is_some() || it.icon.is_some();
            let gx = row.l + cx.px(GLYPH_X) + indent;
            let gy = row.t + (row.h() - icon) / 2;
            if let Some(g) = it.glyph {
                cx.glyph(RectP::wh(gx, gy, icon, icon), g, ink);
            } else if let Some(bmp) = &it.icon {
                // Colour art is data, never an ink: whole at rest and on hover, half alpha on a disabled entry.
                cx.image(bmp, PointP { x: gx, y: gy }, icon, if live { 255 } else { 128 });
            }
            let lx = if has_icon { row.l + cx.px(LABEL_X) + indent } else { gx };
            let mut right = row.r - cx.px(RIGHT);
            let trailing = it.trailing.as_ref().map(|(t, role)| (t, fg_ink(*role, cx.tokens())));
            if let Some((text, tink)) = trailing {
                let room = RectP { l: lx, r: row.r - cx.px(TRAIL_RIGHT), ..row };
                let w = cx.text_in(
                    text,
                    TypeRole::Caption,
                    room,
                    Align::End,
                    Trim::End,
                    if live { tink } else { c.fg_disabled },
                );
                right = right.min(row.r - cx.px(TRAIL_RIGHT) - w - cx.px(RIGHT));
            } else if it.busy {
                let room = RectP { l: lx, r: row.r - cx.px(TRAIL_RIGHT), ..row };
                let w = cx.text_in("\u{2026}", TypeRole::Caption, room, Align::End, Trim::End, c.fg_tertiary); // lint: not UI
                right = right.min(row.r - cx.px(TRAIL_RIGHT) - w - cx.px(RIGHT));
            }
            let role = if current { TypeRole::BodyStrong } else { TypeRole::Body };
            cx.text_in(&it.label, role, RectP { l: lx, r: right, ..row }, Align::Start, Trim::End, ink);
            if cx.focused(id) {
                cx.focus_ring(row, radius, true);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<SidebarOut> {
        let i = self.index_of(cx.target()?)?;
        let key = self.items[i].key;
        if !Self::live(&self.items[i]) {
            return None;
        }
        match ev {
            Event::Click { button: MouseButton::Left, pos, .. } => {
                let it = &self.items[i];
                let exp = self.expander(self.rows[i], it.depth, &|v| cx.px(v));
                if it.expandable && exp.inset(-cx.px(2), 0).contains(*pos) {
                    Some(SidebarOut::Expand(key, !it.expanded))
                } else {
                    Some(SidebarOut::Activated(key))
                }
            }
            Event::Click { button: MouseButton::Right, pos, .. } => Some(SidebarOut::ContextMenu(key, *pos)),
            Event::A11y(_, A11yAction::Click) => Some(SidebarOut::Activated(key)),
            Event::A11y(_, A11yAction::ShowContextMenu) => {
                let r = self.rows[i];
                Some(SidebarOut::ContextMenu(key, PointP { x: r.l, y: r.b }))
            }
            Event::A11y(_, A11yAction::Expand) if self.items[i].expandable => Some(SidebarOut::Expand(key, true)),
            Event::A11y(_, A11yAction::Collapse) if self.items[i].expandable => Some(SidebarOut::Expand(key, false)),
            Event::Text(c) => {
                self.type_ahead(cx, i, *c);
                None
            }
            Event::Key { key: k, down: true, .. } => {
                let it = &self.items[i];
                match *k {
                    Key::UP => self.go(cx, self.step(i, -1)),
                    Key::DOWN => self.go(cx, self.step(i, 1)),
                    Key::HOME => self.go(cx, self.items.iter().position(Self::live)),
                    Key::END => self.go(cx, self.items.iter().rposition(Self::live)),
                    Key::ENTER => {
                        cx.consume();
                        return Some(SidebarOut::Activated(key));
                    }
                    Key::LEFT => {
                        if it.expandable && it.expanded {
                            cx.consume();
                            return Some(SidebarOut::Expand(key, false));
                        }
                        let parent =
                            (0..i).rev().find(|&j| self.items[j].depth < it.depth && Self::live(&self.items[j]));
                        self.go(cx, parent);
                    }
                    Key::RIGHT if it.expandable => {
                        if !it.expanded {
                            cx.consume();
                            return Some(SidebarOut::Expand(key, true));
                        }
                        let child =
                            self.items.get(i + 1).filter(|n| n.depth > it.depth && Self::live(n)).map(|_| i + 1);
                        self.go(cx, child);
                    }
                    Key::APPS => {
                        cx.consume();
                        let r = self.rows[i];
                        return Some(SidebarOut::ContextMenu(key, PointP { x: r.l, y: r.b }));
                    }
                    _ => {}
                }
                None
            }
            _ => None,
        }
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        let w = if self.collapsed() {
            cx.px(RAIL_COLLAPSED_W + 2 * self.style.inset)
        } else {
            cx.px(cx.tokens().size.nav_w)
        };
        let (_, _, used) = self.plan(RectP::wh(0, 0, w, 0), &|v| cx.px(v));
        SizeP { w, h: used }
    }
}

impl SidebarList {
    /// The event of a list of entries: a click on a pin is NavOut::Action, anything else is what a plain list tells.
    pub fn event_nav(&mut self, cx: &mut EventCx, ev: &Event) -> Option<NavOut> {
        if let Some(i) = cx.target().and_then(|n| self.action_index(n)) {
            let key = self.items[i].key;
            return match ev {
                Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => {
                    Some(NavOut::Action(key))
                }
                _ => None,
            };
        }
        self.event(cx, ev).map(NavOut::Entry)
    }

    /// Paints the entries, drives and rail entries (NavLook::Entries and Rail).
    fn paint_nav(&self, cx: &mut PaintCx) {
        let c = cx.tokens().color.clone();
        let radius = cx.px(cx.tokens().radius.s);
        let icon = cx.px(ICON);
        let active = cx.window_active();
        let high_contrast = cx.tokens().high_contrast;
        let rail = matches!(self.look, NavLook::Rail { .. });
        let collapsed = self.collapsed();
        let scale = self.scale;
        let px = |v: i32| scale.px(v);
        for (i, (it, row)) in self.items.iter().zip(&self.rows).enumerate() {
            // The focus ring reaches past the row: a band that holds only the ring's edge paints the row too.
            if !cx.visible_ringed(*row) {
                continue;
            }
            let (id, row) = (self.row_node(i), *row);
            if it.section {
                let room = RectP { l: row.l + px(12), r: row.r - px(12), t: row.b - px(6) - px(16), b: row.b - px(6) };
                cx.text_in(&it.label, TypeRole::Section, room, Align::Start, Trim::End, c.fg_tertiary);
                continue;
            }
            let entry = self.entry(it.key);
            let (current, live) = (self.current == Some(it.key), !it.disabled);
            let pin = self.pin_rect(i, &px);
            let pin_hot = pin.map_or(0.0, |_| cx.hover_t(self.pin_node(i)));
            let shown = if self.shown_hot == Some(it.key) { 1.0 } else { 0.0 };
            let t = if live { cx.hover_t(id).max(pin_hot).max(shown) } else { 0.0 };
            if live {
                if cx.pressed(id) {
                    paint_plate(cx, row, radius, PlateState::Pressed);
                } else if current {
                    let fill = if active { c.fill_nav_selected } else { c.fill_row_selected_inactive };
                    cx.fill(row, radius, fill);
                    if t > 0.0 {
                        cx.stroke(row, radius, cx.px(1).max(1), c.rim_hover.faded(t));
                    }
                } else if t > 0.0 {
                    paint_plate(cx, row, radius, PlateState::Hover(t));
                }
                if self.drop_target == Some(it.key) {
                    cx.fill(row, radius, c.fill_hover);
                    cx.stroke(row, radius, (cx.px(DROP_RIM_X2) + 1) / 2, c.rim_focus);
                }
                if current {
                    paint_select_bar(cx, row, active);
                }
            }
            let not_ready = entry.is_some_and(|e| e.not_ready.is_some());
            // Under high contrast a current, hovered or pressed entry sits on a Highlight plate: its inks are HighlightText.
            let on_plate = high_contrast && live && (current || t > 0.0);
            let top = if high_contrast { c.fg_hot } else { c.fg_primary };
            let tertiary = if on_plate { c.fg_hot } else { c.fg_tertiary };
            let ink = if !live || not_ready {
                c.fg_disabled
            } else if current {
                top
            } else {
                lerp_ink(c.fg_secondary, top, t)
            };
            let glyph_ink = if rail && current && live && !high_contrast { c.accent_ui } else { ink };
            let cy = self.line_centre(it, row, &px);
            let indent = px(INDENT) * i32::from(it.depth);
            if it.expandable && (t > 0.0 || it.expanded) && live {
                let g = if it.expanded { Glyph::ChevronDown } else { Glyph::ChevronRight };
                cx.glyph(self.expander(row, it.depth, &px), g, tertiary);
            }
            let has_icon = it.glyph.is_some() || it.icon.is_some();
            let gx = if collapsed { row.l + (row.w() - icon) / 2 } else { row.l + px(GLYPH_X) + indent };
            let gy = cy - icon / 2;
            if let Some(g) = it.glyph {
                cx.glyph(RectP::wh(gx, gy, icon, icon), g, glyph_ink);
            } else if let Some(bmp) = &it.icon {
                cx.image(bmp, PointP { x: gx, y: gy }, icon, if !live || not_ready { 128 } else { 255 });
            }
            if collapsed {
                if cx.focused(id) {
                    cx.focus_ring(row, radius, false);
                }
                continue;
            }
            let lx = if has_icon { row.l + px(LABEL_X) + indent } else { gx };
            let edge = row.r - px(NAV_RIGHT);
            let line = RectP { t: cy - px(12), b: cy + px(12), ..row };
            let mut right = edge;
            if let Some(action) = entry.and_then(|e| e.action.as_ref()).map(|(a, _)| *a) {
                let g = if action == NavAction::Pin { Glyph::LinePin } else { Glyph::LineExternal };
                let shown = action == NavAction::External || t > 0.0 || cx.focused(id);
                if shown {
                    let on = if pin.is_some() && pin_hot > 0.0 { top } else { tertiary };
                    let at = RectP::wh(edge - icon, cy - icon / 2, icon, icon);
                    cx.glyph(at, g, if live { on } else { c.fg_disabled });
                }
                right = edge - icon - px(8);
            }
            let note = entry.and_then(|e| e.not_ready.as_ref());
            let drive = entry.and_then(|e| e.drive.as_ref());
            if let Some(note) = note {
                let w = cx.text_in(
                    note,
                    TypeRole::Caption,
                    RectP { l: lx, r: edge, ..line },
                    Align::End,
                    Trim::End,
                    tertiary,
                );
                right = right.min(edge - w - px(8));
            } else if let Some(d) = drive {
                let free = if d.used > FULL && !on_plate { c.accent_attention } else { tertiary };
                let w = cx.text_in(
                    &d.free,
                    TypeRole::Caption,
                    RectP { l: lx, r: edge, ..line },
                    Align::End,
                    Trim::End,
                    free,
                );
                right = right.min(edge - w - px(8));
            } else if let Some((text, role)) = &it.trailing {
                let tink = if !live {
                    c.fg_disabled
                } else if on_plate {
                    c.fg_hot
                } else {
                    fg_ink(*role, cx.tokens())
                };
                let w =
                    cx.text_in(text, TypeRole::Caption, RectP { l: lx, r: edge, ..line }, Align::End, Trim::End, tink);
                right = right.min(edge - w - px(8));
            } else if it.busy {
                let w = cx.text_in(
                    ELLIPSIS,
                    TypeRole::Caption,
                    RectP { l: lx, r: edge, ..line },
                    Align::End,
                    Trim::End,
                    tertiary,
                );
                right = right.min(edge - w - px(8));
            }
            let role = if current { TypeRole::BodyStrong } else { TypeRole::Body };
            cx.text_in(&it.label, role, RectP { l: lx, r: right, ..line }, Align::Start, Trim::End, ink);
            if let Some(d) = drive.filter(|_| note.is_none()) {
                let bar = RectP::wh(lx, row.t + px(DRIVE_BAR_TOP), (edge - lx).max(0), px(CAPACITY_H));
                let fill = if d.used > FULL { c.accent_attention } else { c.res_disk };
                paint_capacity(cx, bar, d.used, fill);
            }
            if cx.focused(id) {
                cx.focus_ring(row, radius, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{PointL, SizeL};
    use crate::gfx::scale::Scale;
    use crate::harness::Harness;
    use crate::text::{LayoutOpts, TextEngine};
    use crate::theme::Tokens;
    use crate::w3::Canvas;
    use crate::widgets::paint::Host;
    use crate::widgets::toggle::r1;
    use windows::Win32::Foundation::RECT;

    const SIZE: SizeL = SizeL { w: 200, h: 120 };

    fn item(key: u64, label: &'static str, depth: u16) -> SidebarItem {
        SidebarItem {
            key,
            label: Text::from(label),
            glyph: None,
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

    fn list(row_h: i32, items: Vec<SidebarItem>) -> SidebarList {
        let mut l = SidebarList::new(WidgetId(1), SidebarStyle { row_h, inset: 8 });
        l.items = items;
        l
    }

    fn harness(dpi: u32, l: SidebarList) -> Harness<Host<SidebarList>> {
        Harness::new(Host::new(l, (0, 0, 200, 120)), SIZE, dpi, Tokens::oled())
    }

    fn nav_items() -> Vec<SidebarItem> {
        let mut v = vec![item(1, "Display", 0), item(2, "Sound", 0), item(3, "Power", 0)];
        for (it, g) in v.iter_mut().zip([Glyph::Monitor, Glyph::Gear, Glyph::Power]) {
            it.glyph = Some(g);
        }
        v
    }

    /// The Settings nav's drawing (settings_view.rs paint_nav_entry and Surface::plate for one entry, no badge), Canvas
    /// and the text engine for Surface; same literals.
    fn dock_nav(dpi: u32, current: usize, hot: Option<usize>) -> Vec<u32> {
        let size = Scale { dpi }.size(SIZE);
        let mut eng = crate::text::engine::GdiTextEngine::new().unwrap();
        r1::buffer(size.w, size.h, dpi, |cv: &mut Canvas, m| {
            let p = |v: i32| m.px(v);
            let titles = ["Display", "Sound", "Power"];
            let glyphs = [Glyph::Monitor, Glyph::Gear, Glyph::Power];
            for (i, (title, glyph)) in titles.iter().zip(glyphs).enumerate() {
                let rc =
                    RECT { left: p(8), top: p(36) * i as i32, right: p(200) - p(8), bottom: p(36) * (i as i32 + 1) };
                let is_cur = i == current;
                let is_hot = hot == Some(i);
                if is_cur || is_hot {
                    cv.fill_rr(rc, p(7), (255, 255, 255), 26);
                    cv.stroke_rr(rc, p(7), p(1).max(1), 46);
                }
                if is_cur {
                    cv.fill_rr(
                        RECT { left: rc.left, top: rc.top + p(10), right: rc.left + p(3), bottom: rc.bottom - p(10) },
                        p(1),
                        (255, 255, 255),
                        255,
                    );
                }
                let a = if is_cur {
                    255
                } else if is_hot {
                    195
                } else {
                    170
                };
                let icon = p(16);
                let shape = glyph.shape();
                cv.glyph(rc.left + p(12), rc.top + (rc.bottom - rc.top - icon) / 2, icon, (255, 255, 255), a, &shape);
                let role = if is_cur { TypeRole::BodyStrong } else { TypeRole::Body };
                let font = eng.font(role, None, m, 1.0);
                let lx = rc.left + p(40);
                let room = rc.right - p(8) - lx;
                let l = eng.layout(title, font, &LayoutOpts { max_width: Some(room), trim: Trim::End, wrap: false });
                let at = PointP { x: lx, y: rc.top + ((rc.bottom - rc.top) - l.height) / 2 };
                eng.draw(cv, &l, at, Ink::white(a));
            }
        })
    }

    #[test]
    fn current_entry_matches_settings_nav() {
        for dpi in [96, 144] {
            let mut l = list(36, nav_items());
            l.set_current(Some(1));
            let mut h = harness(dpi, l);
            h.hover(PointL { x: 100, y: 36 + 18 });
            h.advance(300);
            let img = h.render();
            let want = dock_nav(dpi, 0, Some(1));
            assert_eq!(r1::first_diff(&img.px, &want, img.w as i32), None, "current and hot at {dpi}");
        }
    }

    fn tree_items() -> Vec<SidebarItem> {
        let mut places = item(10, "Places", 0);
        places.section = true;
        let mut a = item(1, "Alpha", 0);
        a.expandable = true;
        a.expanded = true;
        let mut b = item(4, "Beta", 0);
        b.expandable = true;
        vec![places, a, item(2, "Alpha one", 1), item(3, "Alpha two", 1), b]
    }

    fn focused_index(h: &Harness<Host<SidebarList>>) -> Option<usize> {
        h.focused().map(|n| n.slot() as usize - 1)
    }

    #[test]
    fn tree_keys() {
        let mut h = harness(96, list(28, tree_items()));
        h.key("Tab");
        assert_eq!(focused_index(&h), Some(1), "the section is skipped");
        h.key("Down");
        assert_eq!(focused_index(&h), Some(2));
        h.key("Left");
        assert_eq!(focused_index(&h), Some(1), "Left on a leaf goes to the parent");
        h.key("Left");
        assert_eq!(h.screen().outs, [SidebarOut::Expand(1, false)], "Left on an expanded node collapses");
        h.key("Right");
        assert_eq!(focused_index(&h), Some(2), "Right on an expanded node enters it");
        h.key("End");
        assert_eq!(focused_index(&h), Some(4));
        h.key("Right");
        assert_eq!(h.screen().outs.last(), Some(&SidebarOut::Expand(4, true)));
        h.key("Up").key("Up").key("Up").key("Up");
        assert_eq!(focused_index(&h), Some(1), "Up stops at the first live row");
        h.key("Home");
        assert_eq!(focused_index(&h), Some(1));
        h.key("Enter");
        assert_eq!(h.screen().outs.last(), Some(&SidebarOut::Activated(1)));
        let dump = h.a11y_dump();
        assert!(dump.starts_with("Tree\n"), "{dump}");
        assert!(dump.contains("TreeItem \"Alpha one\"") && dump.contains("level 2"), "{dump}");
    }

    #[test]
    fn clicks_and_context() {
        let mut h = harness(96, list(28, tree_items()));
        // Row 2 (Alpha one) spans y 56..84; the expander of row 1 is at x 8..20, y 28..56.
        h.click(PointL { x: 100, y: 70 });
        assert_eq!(h.screen().outs, [SidebarOut::Activated(2)]);
        h.click(PointL { x: 14, y: 42 });
        assert_eq!(h.screen().outs.last(), Some(&SidebarOut::Expand(1, false)));
        h.right_click(PointL { x: 100, y: 70 });
        assert!(matches!(h.screen().outs.last(), Some(SidebarOut::ContextMenu(2, _))));
        h.click(PointL { x: 100, y: 14 });
        assert_eq!(h.screen().outs.len(), 3, "a section header does nothing");
    }

    fn typeahead_items() -> Vec<SidebarItem> {
        vec![item(1, "Alpha", 0), item(2, "Beta", 0), item(3, "Bravo", 0), item(4, "Charlie", 0)]
    }

    #[test]
    fn typeahead_resets_after_1000_ms() {
        let mut h = harness(96, list(28, typeahead_items()));
        h.key("Tab");
        h.type_text("b");
        assert_eq!(focused_index(&h), Some(1));
        h.type_text("r");
        assert_eq!(focused_index(&h), Some(2), "the text grows: br");
        h.advance(1000);
        h.type_text("a");
        assert_eq!(focused_index(&h), Some(2), "1000 ms is not yet a reset: bra");
        h.advance(1001);
        h.type_text("c");
        assert_eq!(focused_index(&h), Some(3), "a reset: c");
        h.advance(1001);
        h.type_text("b");
        assert_eq!(focused_index(&h), Some(1), "b again from after Charlie wraps to Beta");
    }

    #[test]
    fn disabled_rows_are_skipped_and_inert() {
        let mut items = typeahead_items();
        items[1].disabled = true;
        let mut h = harness(96, list(28, items));
        h.key("Tab").key("Down");
        assert_eq!(focused_index(&h), Some(2));
        h.click(PointL { x: 100, y: 42 });
        assert!(h.screen().outs.is_empty());
    }

    #[test]
    fn trailing_busy_and_drop_target_draw() {
        let mut items = typeahead_items();
        items[0].trailing = Some((Text::from("12"), FgRole::Attention));
        items[1].busy = true;
        let mut l = list(28, items);
        l.set_drop_target(Some(3));
        let mut h = harness(96, l);
        let img = h.render();
        // The trailing text sits at the right of its row, the busy chip too; the drop target is a plate with a rim.
        let ink = |y0: i32, y1: i32, x0: i32, x1: i32| {
            img.crop(RectP::wh(x0, y0, x1 - x0, y1 - y0)).px.iter().any(|p| p & 0xFFFFFF != 0)
        };
        assert!(ink(0, 28, 150, 192), "trailing text");
        assert!(ink(28, 56, 150, 192), "busy chip");
        assert!(ink(56, 84, 8, 12), "drop target plate");
    }
}
