//! The click-states board: every element of the click language (spec table 5.2) in every state, left to right rest,
//! hover, pressed, on or open or selected, focus and disabled. Where a kit widget can be forced into a state for a still
//! picture it is the real widget; a state that has no such hook (a table row, a header cell, a strip cell, a
//! resource item, an inline action, a pressed tab or entry) is painted with the same tokens and the same ring geometry by
//! the page's own Tile, so the board reads as one table. The page also carries the board and art helpers the mock
//! pages share.

use std::rc::Rc;

use super::{s, Page};
use oled_ui::art::{compose, Art};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{self, RectP, SizeL, SizeP};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::{Align, FgRole};
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::text::Trim;
use oled_ui::theme::{ColorTokens, Ink, TypeRole};
use oled_ui::widgets::icon_button::{IconSize, PreviewState};
use oled_ui::widgets::line_chart::{ChartStyle, LineChart, LineScale, LineSeries};
use oled_ui::widgets::sidebar::{DriveLine, NavEntry, NavLook, ENTRIES_STYLE, RAIL_STYLE};
use oled_ui::widgets::{
    Button, ButtonKind, ButtonShow, Checkbox, FieldKind, IconButton, PathBar, PathSegment, Segmented, SidebarItem,
    SidebarList, TabSpec, TabStrip, TextField, TextLabel, TextLink, Toggle,
};
use oled_ui::Glyph;

/// The columns: rest, hover, pressed, on or open or selected, focus, disabled.
pub const STATES: usize = 6;
const LABEL_X: i32 = 16;
const X0: i32 = 216;
const PITCH: i32 = 152;
const Y0: i32 = 40;
const SIZE_W: i32 = X0 + PITCH * STATES as i32 + 8;

/// The side an art is composed at for the mock pages: the canvas shrinks it by area average, so one bitmap serves every
/// DPI and every size of the page.
const ART_PX: u32 = 64;

/// An art as a shared bitmap (the mock pages hold them for tabs, sidebar entries and rows).
pub(super) fn art_rc(art: Art) -> Rc<IconBitmap> {
    Rc::new(compose(art, ART_PX, None))
}

/// A widget and where it goes, logical px.
pub(super) struct Placed {
    w: Box<dyn Widget<Out = ()>>,
    rect: (i32, i32, i32, i32),
}

/// Adapts a widget with another output to Out = (): a still page ignores what the widgets say.
pub(super) struct Silent<W: Widget>(pub W);

impl<W: Widget> Widget for Silent<W> {
    type Out = ();

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.0.layout(cx, rect);
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.0.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<()> {
        self.0.event(cx, ev).map(|_| ())
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        self.0.preferred(cx)
    }
}

/// A screen of widgets at fixed logical rects, painted in the order they were added.
pub(super) struct Board {
    pub items: Vec<Placed>,
    commands: CommandTable,
}

impl Board {
    pub(super) fn new() -> Board {
        Board { items: Vec::new(), commands: CommandTable::new() }
    }

    pub(super) fn add<W: Widget + 'static>(&mut self, w: W, rect: (i32, i32, i32, i32)) {
        self.items.push(Placed { w: Box::new(Silent(w)), rect });
    }
}

impl Screen for Board {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for p in &mut self.items {
            let (x, y, w, h) = p.rect;
            p.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for p in &self.items {
            p.w.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for p in &mut self.items {
            p.w.event(cx, ev);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

/// The ink of a text role (the kit's own mapping: fg_hot is HighlightText under high contrast, so on the plain window
/// the primary ink stands in for it).
pub(super) fn fg_of(role: FgRole, t: &oled_ui::theme::Tokens) -> Ink {
    let c = &t.color;
    match role {
        FgRole::Primary => c.fg_primary,
        FgRole::Hot if t.high_contrast => c.fg_primary,
        FgRole::Hot => c.fg_hot,
        FgRole::Secondary => c.fg_secondary,
        FgRole::Tertiary => c.fg_tertiary,
        FgRole::Disabled => c.fg_disabled,
        FgRole::Attention => c.accent_attention,
        FgRole::Danger => c.accent_danger,
    }
}

/// One run of text with an alignment: the mock pages' labels (the kit's TextLabel is left-aligned only).
pub(super) struct Words {
    text: Text,
    role: TypeRole,
    fg: FgRole,
    align: Align,
    rect: RectP,
}

impl Words {
    pub(super) fn new(text: Text, role: TypeRole, fg: FgRole) -> Words {
        Words { text, role, fg, align: Align::Start, rect: RectP::EMPTY }
    }

    pub(super) fn right(mut self) -> Words {
        self.align = Align::End;
        self
    }
}

impl Widget for Words {
    type Out = ();

    fn layout(&mut self, _cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
    }

    fn paint(&self, cx: &mut PaintCx) {
        let ink = fg_of(self.fg, cx.tokens());
        cx.text_in(&self.text, self.role, self.rect, self.align, Trim::End, ink);
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Option<()> {
        None
    }
}

/// What a still shape of the mock pages is.
#[derive(Clone, Copy)]
pub(super) enum Shape {
    /// A 1 px line along the rect's left edge (vertical) or top edge, in the separator ink.
    VRule,
    HRule,
    /// The attention dot.
    Dot,
    /// A rim only, white alpha 20, radius 7 (the card of the details pane).
    Card,
    /// A capacity bar: the track and a fill of this share, in the disk hue, attention above 0.9.
    Capacity(f32),
}

pub(super) struct Still {
    shape: Shape,
    rect: RectP,
}

impl Still {
    pub(super) fn new(shape: Shape) -> Still {
        Still { shape, rect: RectP::EMPTY }
    }
}

impl Widget for Still {
    type Out = ();

    fn layout(&mut self, _cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
    }

    fn paint(&self, cx: &mut PaintCx) {
        let (r, c) = (self.rect, cx.tokens().color.clone());
        match self.shape {
            Shape::VRule => cx.vline(r.l, r.t, r.b, c.separator),
            Shape::HRule => cx.hline(r.l, r.r, r.t, c.separator),
            Shape::Dot => cx.fill(r, r.w() / 2, c.accent_attention),
            Shape::Card => cx.stroke(r, cx.px(7), cx.px(1), Ink::white(20)),
            Shape::Capacity(used) => {
                let rad = r.h() / 2;
                cx.fill(r, rad, Ink::white(26));
                let w = ((r.w() as f32) * used.clamp(0.0, 1.0)).round() as i32;
                let fill = if used > 0.9 { c.accent_attention } else { c.res_disk };
                cx.fill(RectP { r: r.l + w, ..r }, rad, fill);
            }
        }
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Option<()> {
        None
    }
}

/// A glyph in an ink (a resource hue, or the secondary ink), or an art image at an opacity.
pub(super) enum Picture {
    Glyph(Glyph, Option<Ink>),
    Art(Rc<IconBitmap>, u32),
}

pub(super) struct Pic {
    pic: Picture,
    rect: RectP,
}

impl Pic {
    pub(super) fn new(pic: Picture) -> Pic {
        Pic { pic, rect: RectP::EMPTY }
    }
}

impl Widget for Pic {
    type Out = ();

    fn layout(&mut self, _cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
    }

    fn paint(&self, cx: &mut PaintCx) {
        match &self.pic {
            Picture::Glyph(g, hue) => {
                let ink = hue.unwrap_or(cx.tokens().color.fg_secondary);
                cx.glyph(self.rect, *g, ink);
            }
            Picture::Art(a, opacity) => {
                let side = self.rect.w();
                cx.image(a, geom::PointP { x: self.rect.l, y: self.rect.t }, side, *opacity);
            }
        }
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Option<()> {
        None
    }
}

/// A state of the board's columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Rest,
    Hover,
    Pressed,
    On,
    Focus,
    Disabled,
}

impl State {
    const ALL: [State; STATES] = [State::Rest, State::Hover, State::Pressed, State::On, State::Focus, State::Disabled];
}

/// What a tile draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// A list row: art 16, name; selected shows the bar.
    ListRow,
    /// A section row: chevron, name, count.
    Section,
    /// A column header cell with its hue square; hover shows the ghost chevron, on is the sorted one.
    Header,
    /// A resource strip cell: glyph in the hue, label, figure.
    Strip,
    /// A Performance resource item.
    Resource,
    /// The inline action of a row.
    Inline,
    /// A Folio tab.
    Tab,
    /// A sidebar entry.
    Entry,
    /// A rail entry.
    Rail,
    /// A field at the pointer.
    Field,
    /// Only the ring of the focus state, drawn round a widget.
    Ring,
    /// Nothing at this state.
    Dash,
}

/// A state painted with the tokens where no widget can be forced into it.
pub(super) struct Tile {
    look: Look,
    state: State,
    label: Text,
    detail: Text,
    art: Option<Rc<IconBitmap>>,
    glyph: Option<Glyph>,
    hue: Option<Ink>,
    rect: RectP,
}

impl Tile {
    fn new(look: Look, state: State, label: Text) -> Tile {
        Tile { look, state, label, detail: Text::from(""), art: None, glyph: None, hue: None, rect: RectP::EMPTY }
    }

    fn detail(mut self, t: Text) -> Tile {
        self.detail = t;
        self
    }

    fn art(mut self, a: Art) -> Tile {
        self.art = Some(art_rc(a));
        self
    }

    fn glyph(mut self, g: Glyph) -> Tile {
        self.glyph = Some(g);
        self
    }

    fn hue(mut self, h: Ink) -> Tile {
        self.hue = Some(h);
        self
    }

    /// The plate's radius, logical px.
    fn radius(&self) -> i32 {
        match self.look {
            Look::Inline => 4,
            _ => 7,
        }
    }

    fn plate(&self, cx: &mut PaintCx, c: &ColorTokens) {
        let (r, rad) = (self.rect, cx.px(self.radius()));
        let rim = cx.px(1);
        let nav = matches!(self.look, Look::Entry | Look::Rail | Look::Resource);
        let bar = |cx: &mut PaintCx| {
            let (w, h) = (cx.px(3), cx.px(16));
            let y = r.t + (r.h() - h) / 2;
            cx.fill(RectP::wh(r.l, y, w, h), cx.px(2), c.nav_bar);
        };
        if self.look == Look::Inline {
            let (fill, edge) = match self.state {
                State::Hover => (c.fill_inline_hot, Some(c.rim_inline_hot)),
                State::Pressed => (c.fill_inline_press, None),
                _ => (c.fill_inline, Some(c.rim_inline)),
            };
            cx.fill(r, rad, fill);
            if let Some(e) = edge {
                cx.stroke(r, rad, rim, e);
            }
        } else {
            match self.state {
                State::Hover => {
                    cx.fill(r, rad, c.fill_hover);
                    cx.stroke(r, rad, rim, c.rim_hover);
                }
                State::Pressed => cx.fill(r, rad, c.fill_press),
                State::On if self.look == Look::Tab => {
                    cx.fill(r, rad, c.fill_tab_active);
                    cx.stroke(r, rad, rim, c.rim_tab_active);
                }
                State::On if self.look == Look::Field => {}
                State::On if matches!(self.look, Look::ListRow | Look::Entry | Look::Rail | Look::Resource) => {
                    cx.fill(r, rad, if nav { c.fill_nav_selected } else { c.fill_row_selected });
                    bar(cx);
                }
                _ => {}
            }
        }
        if self.state == State::Focus {
            let ring = if self.look == Look::ListRow {
                geom::focus_ring_inset(r, rad, cx.scale())
            } else {
                geom::focus_ring(r, rad, cx.scale())
            };
            cx.stroke(ring.rect, ring.radius, ring.width, c.rim_focus);
        }
    }
}

impl Widget for Tile {
    type Out = ();

    fn layout(&mut self, _cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
    }

    fn paint(&self, cx: &mut PaintCx) {
        let mut c = cx.tokens().color.clone();
        let r = self.rect;
        // Under high contrast a filled plate is the Highlight colour: the text on it is HighlightText (fg_hot), and
        // fg_hot is only readable there.
        let plated = (matches!(self.state, State::Hover | State::Pressed) && self.look != Look::Field)
            || (self.state == State::On
                && matches!(self.look, Look::ListRow | Look::Entry | Look::Rail | Look::Resource | Look::Tab))
            || self.look == Look::Inline;
        let hot_ink = if cx.tokens().high_contrast && !plated { c.fg_primary } else { c.fg_hot };
        if cx.tokens().high_contrast && plated {
            c.fg_primary = c.fg_hot;
            c.fg_secondary = c.fg_hot;
            c.fg_tertiary = c.fg_hot;
        }
        if self.look == Look::Dash {
            let at = RectP { l: r.l + cx.px(4), ..r };
            cx.text_in("\u{2013}", TypeRole::Body, at, Align::Start, Trim::End, c.fg_disabled);
            return;
        }
        self.plate(cx, &c);
        let off = self.state == State::Disabled;
        let at = |cx: &PaintCx, x: i32| RectP { l: r.l + cx.px(x), r: r.r - cx.px(8), ..r };
        let icon = cx.px(16);
        let art_at = |cx: &mut PaintCx, x: i32| {
            if let Some(a) = &self.art {
                let y = r.t + (r.h() - icon) / 2;
                cx.image(a, geom::PointP { x: r.l + cx.px(x), y }, icon, if off { 128 } else { 255 });
            }
        };
        let glyph_at = |cx: &mut PaintCx, x: i32, size: i32, ink: Ink| {
            if let Some(g) = self.glyph {
                let side = cx.px(size);
                cx.glyph(RectP::wh(r.l + cx.px(x), r.t + (r.h() - side) / 2, side, side), g, ink);
            }
        };
        let on = self.state == State::On;
        let hot = matches!(self.state, State::Hover | State::Pressed);
        match self.look {
            Look::ListRow => {
                art_at(cx, 12);
                let ink = if off { c.fg_primary.with_a(128) } else { c.fg_primary };
                cx.text_in(&self.label, TypeRole::Body, at(cx, 40), Align::Start, Trim::End, ink);
            }
            Look::Entry | Look::Rail | Look::Tab => {
                let ink = if off {
                    c.fg_disabled
                } else if on || hot {
                    c.fg_primary
                } else {
                    c.fg_secondary
                };
                let gink = if self.look == Look::Rail && on { c.accent_ui } else { ink };
                art_at(cx, 12);
                glyph_at(cx, 12, 16, gink);
                let role = if on && self.look != Look::Tab { TypeRole::BodyStrong } else { TypeRole::Body };
                let right = if self.look == Look::Tab { 34 } else { 8 };
                let text = RectP { l: r.l + cx.px(40), r: r.r - cx.px(right), ..r };
                cx.text_in(&self.label, role, text, Align::Start, Trim::End, ink);
                if self.look == Look::Tab && (on || hot || self.state == State::Focus) {
                    let side = cx.px(12);
                    let close = RectP::wh(r.r - cx.px(22), r.t + (r.h() - side) / 2, side, side);
                    cx.glyph(close, Glyph::LineClose, c.fg_secondary);
                }
            }
            Look::Section => {
                glyph_at(cx, 8, 16, c.fg_tertiary);
                let w =
                    cx.text_in(&self.label, TypeRole::BodyStrong, at(cx, 32), Align::Start, Trim::End, c.fg_primary);
                let count = RectP { l: r.l + cx.px(32) + w + cx.px(8), r: r.r, ..r };
                cx.text_in(&self.detail, TypeRole::Caption, count, Align::Start, Trim::End, c.fg_tertiary);
            }
            Look::Header => {
                if let Some(h) = self.hue {
                    let side = cx.px(7);
                    cx.fill(RectP::wh(r.l + cx.px(12), r.t + (r.h() - side) / 2, side, side), cx.px(2), h);
                }
                let ink = if on || self.state == State::Pressed { c.fg_primary } else { c.fg_secondary };
                let w = cx.text_in(&self.label, TypeRole::Caption, at(cx, 25), Align::Start, Trim::End, ink);
                let chev_x = 25 + (w + cx.px(1) - 1) / cx.px(1) + 4;
                if on {
                    glyph_at_logical(cx, r, chev_x, Glyph::LineChevronDown, c.fg_primary);
                } else if self.state == State::Hover {
                    glyph_at_logical(cx, r, chev_x, Glyph::LineChevronUp, c.fg_tertiary);
                }
            }
            Look::Strip => {
                let side = cx.px(12);
                if let (Some(g), Some(h)) = (self.glyph, self.hue) {
                    cx.glyph(RectP::wh(r.l + cx.px(12), r.t + cx.px(8), side, side), g, h);
                }
                let top = RectP { l: r.l + cx.px(30), t: r.t + cx.px(6), b: r.t + cx.px(22), ..r };
                cx.text_in(&self.label, TypeRole::Caption, top, Align::Start, Trim::End, c.fg_secondary);
                let fig = RectP { l: r.l + cx.px(12), t: r.t + cx.px(24), b: r.b - cx.px(4), ..r };
                cx.text_in(&self.detail, TypeRole::Figure, fig, Align::Start, Trim::End, hot_ink);
            }
            Look::Resource => {
                if let (Some(g), Some(h)) = (self.glyph, self.hue) {
                    let side = cx.px(12);
                    cx.glyph(RectP::wh(r.l + cx.px(14), r.t + cx.px(12), side, side), g, h);
                }
                let name = RectP { l: r.l + cx.px(32), t: r.t + cx.px(8), b: r.t + cx.px(26), ..r };
                let ink = if off { c.fg_tertiary } else { c.fg_primary };
                cx.text_in(&self.label, TypeRole::BodyStrong, name, Align::Start, Trim::End, ink);
                let det = RectP { l: r.l + cx.px(32), t: r.t + cx.px(28), b: r.t + cx.px(44), ..r };
                cx.text_in(&self.detail, TypeRole::Caption, det, Align::Start, Trim::End, c.fg_secondary);
            }
            Look::Inline => {
                glyph_at(cx, 8, 16, c.fg_primary);
                let text = RectP { l: r.l + cx.px(30), r: r.r - cx.px(10), ..r };
                cx.text_in(&self.label, TypeRole::Caption, text, Align::Start, Trim::End, c.fg_primary);
            }
            Look::Field => {
                let rad = cx.px(7);
                cx.fill(r, rad, c.fill_control);
                cx.stroke(r, rad, cx.px(1), if hot { c.rim_field_hot } else { c.rim_control });
                glyph_at(cx, 10, 16, c.fg_secondary);
                cx.text_in(&self.label, TypeRole::Body, at(cx, 34), Align::Start, Trim::End, c.fg_tertiary);
            }
            Look::Ring | Look::Dash => {}
        }
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Option<()> {
        None
    }
}

fn glyph_at_logical(cx: &mut PaintCx, r: RectP, x: i32, g: Glyph, ink: Ink) {
    let side = cx.px(12);
    cx.glyph(RectP::wh(r.l + cx.px(x), r.t + (r.h() - side) / 2, side, side), g, ink);
}

/// Where a cell's widgets go on the board: a rect in logical px.
type Rect4 = (i32, i32, i32, i32);

/// What adds a cell's widgets to the board.
type Adder = Box<dyn FnOnce(&mut Board, Rect4)>;

/// A widget of the board with its size in logical px.
enum Cell {
    Put(Adder, (i32, i32)),
}

fn put<W: Widget + 'static>(w: W, size: (i32, i32)) -> Cell {
    Cell::Put(Box::new(move |b, r| b.add(w, r)), size)
}

/// A button of the grid in a column's state; None where the kind has no such state.
fn button(
    lang: UiLang,
    kind: ButtonKind,
    label: Text,
    glyph: Option<Glyph>,
    chevron: bool,
    id: u32,
    c: usize,
) -> Option<Cell> {
    let on_exists = chevron || kind == ButtonKind::Toggle;
    if c == 3 && !on_exists {
        return None;
    }
    let _ = lang;
    let mut b = Button::new(WidgetId(id), label, kind);
    if let Some(g) = glyph {
        b = b.with_glyph(g);
    }
    if chevron && kind != ButtonKind::Menu {
        b = b.with_chevron();
    }
    match c {
        1 => b.show(ButtonShow::Hover),
        2 => b.show(ButtonShow::Pressed),
        3 if chevron => b.show(ButtonShow::Open),
        4 => b.show(ButtonShow::Focus),
        _ => {}
    }
    if c == 3 && kind == ButtonKind::Toggle {
        b.set_on(true);
    }
    b.set_enabled(c != 5);
    let w = match kind {
        ButtonKind::Primary | ButtonKind::Dialog => 104,
        _ => 112,
    };
    Some(put(b, (w, 32)))
}

fn state_of(c: usize) -> State {
    State::ALL[c]
}

fn tile(t: Tile, size: (i32, i32)) -> Cell {
    put(t, size)
}

fn dash(c: usize) -> Cell {
    tile(Tile::new(Look::Dash, state_of(c), Text::from("")), (40, 32))
}

fn nav_list(
    id: u32,
    look: NavLook,
    item: SidebarItem,
    entry: Option<NavEntry>,
    hot: bool,
    current: bool,
) -> SidebarList {
    let key = item.key;
    let style = if matches!(look, NavLook::Rail { .. }) { RAIL_STYLE } else { ENTRIES_STYLE };
    let mut l = SidebarList::new(WidgetId(id), style).with_look(look).with_items(vec![item]);
    if let Some(e) = entry {
        l.set_entry(key, e);
    }
    if hot {
        l.show_hot(Some(key));
    }
    if current {
        l.set_current(Some(key));
    }
    l
}

fn entry_item(key: u64, label: Text, art: Option<Art>, glyph: Option<Glyph>) -> SidebarItem {
    SidebarItem {
        key,
        label,
        glyph,
        icon: art.map(art_rc),
        depth: 0,
        expandable: false,
        expanded: false,
        section: false,
        trailing: None,
        disabled: false,
        busy: false,
    }
}

const RES_CPU: Ink = Ink::solid(0x4E, 0xA4, 0xE8);

/// One element of table 5.2: its name (en, it), the height of its row and its cell for every state.
struct Element {
    name: (&'static str, &'static str),
    h: i32,
    cell: fn(UiLang, usize, u32) -> Option<Cell>,
}

fn pr(show: ButtonShow) -> Option<(usize, PreviewState)> {
    match show {
        ButtonShow::Hover => Some((0, PreviewState::Hover)),
        ButtonShow::Pressed => Some((0, PreviewState::Pressed)),
        ButtonShow::Focus => Some((0, PreviewState::Focus)),
        _ => None,
    }
}

fn preview_of(c: usize) -> Option<PreviewState> {
    match c {
        1 => Some(PreviewState::Hover),
        2 => Some(PreviewState::Pressed),
        4 => Some(PreviewState::Focus),
        _ => None,
    }
}

fn series() -> Vec<f32> {
    (0..60).map(|i| 45.0 + 25.0 * (i as f32 / 7.0).sin()).collect()
}

const ELEMENTS: [Element; 27] = [
    Element {
        name: ("Command button", "Pulsante con etichetta"),
        h: 48,
        cell: |lang, c, id| {
            button(lang, ButtonKind::Command, s(lang, "Copy", "Copia"), Some(Glyph::CmdCopy), false, id, c)
        },
    },
    Element {
        name: ("Menu button", "Comando con menu"),
        h: 48,
        cell: |lang, c, id| {
            button(lang, ButtonKind::Menu, s(lang, "Sort", "Ordina"), Some(Glyph::CmdSort), true, id, c)
        },
    },
    Element {
        name: ("Plate button", "Pulsante a piastra"),
        h: 48,
        cell: |lang, c, id| {
            button(lang, ButtonKind::Plate, s(lang, "New", "Nuovo"), Some(Glyph::LinePlus), true, id, c)
        },
    },
    Element {
        name: ("Destructive command", "Comando che cancella"),
        h: 48,
        cell: |lang, c, id| {
            button(lang, ButtonKind::Destructive, s(lang, "Delete", "Elimina"), Some(Glyph::CmdDelete), false, id, c)
        },
    },
    Element {
        name: ("Toggle command", "Comando a interruttore"),
        h: 48,
        cell: |lang, c, id| {
            button(lang, ButtonKind::Toggle, s(lang, "Details", "Dettagli"), Some(Glyph::CmdDetailsPane), false, id, c)
        },
    },
    Element {
        name: ("Icon-only button", "Pulsante solo icona"),
        h: 48,
        cell: |lang, c, id| {
            if c == 3 {
                return None;
            }
            let mut b = IconButton::new(WidgetId(id), Glyph::NavBack, s(lang, "Back", "Indietro"));
            b.set_size(IconSize::Large);
            b.preview(preview_of(c));
            b.set_enabled(c != 5);
            Some(put(b, (32, 32)))
        },
    },
    Element {
        name: ("Primary button", "Pulsante principale"),
        h: 48,
        cell: |lang, c, id| button(lang, ButtonKind::Primary, s(lang, "Open", "Apri"), None, false, id, c),
    },
    Element {
        name: ("Dialog button", "Pulsante di dialogo"),
        h: 48,
        cell: |lang, c, id| button(lang, ButtonKind::Dialog, s(lang, "Cancel", "Annulla"), None, false, id, c),
    },
    Element {
        name: ("Segmented", "Segmentato"),
        h: 48,
        cell: |lang, c, id| {
            let opts = vec![s(lang, "Tree", "Albero"), s(lang, "List", "Elenco")];
            let mut g = Segmented::new(WidgetId(id), s(lang, "View", "Vista"), opts, (c == 3).then_some(1));
            g.set_click_style(true);
            g.set_enabled(c != 5);
            g.preview(pr(match c {
                1 => ButtonShow::Hover,
                2 => ButtonShow::Pressed,
                4 => ButtonShow::Focus,
                _ => ButtonShow::Live,
            }));
            Some(put(g, (132, 32)))
        },
    },
    Element {
        name: ("Tab", "Scheda"),
        h: 48,
        cell: |lang, c, id| match c {
            2 | 4 => {
                let t = Tile::new(Look::Tab, state_of(c), s(lang, "Docs", "Doc")).art(Art::Documents);
                Some(tile(t, (140, 32)))
            }
            5 => None,
            _ => {
                let tab = TabSpec {
                    key: 1,
                    label: s(lang, "Docs", "Doc"),
                    tip: None,
                    icon: Some(art_rc(Art::Documents)),
                    busy: false,
                    error: false,
                };
                let mut st =
                    TabStrip::new(WidgetId(id)).with_click_look().with_tabs(vec![tab], if c == 3 { 1 } else { 99 });
                if c == 1 {
                    st.preview_hot_tab(Some(0));
                }
                Some(put(st, (140, 32)))
            }
        },
    },
    Element {
        name: ("Path segment", "Segmento del percorso"),
        h: 48,
        cell: |lang, c, id| {
            let seg = |key, en: &'static str, it: &'static str| PathSegment { key, label: s(lang, en, it), tip: None };
            match c {
                2 | 4 => Some(tile(Tile::new(Look::Entry, state_of(c), s(lang, "Studio", "Studio")), (80, 24))),
                5 => None,
                _ => {
                    let segs = if c == 3 {
                        vec![seg(2, "Q4", "Q4")]
                    } else {
                        vec![seg(1, "Studio", "Studio"), seg(2, "Q4", "Q4")]
                    };
                    let mut p = PathBar::new(WidgetId(id)).with_click_look().with_path(segs, "C:\\Studio".to_string());
                    if c == 1 {
                        p.preview_hot(Some((0, false)));
                    }
                    Some(put(p, (144, 32)))
                }
            }
        },
    },
    Element {
        name: ("Path field", "Campo del percorso"),
        h: 48,
        cell: |lang, c, id| match c {
            0 | 3 => {
                let segs = vec![PathSegment { key: 1, label: s(lang, "Studio", "Studio"), tip: None }];
                let mut p = PathBar::new(WidgetId(id)).with_click_look().with_path(segs, "C:\\Studio".to_string());
                if c == 3 {
                    p.preview_edit("C:\\Studio\\Projects", None);
                }
                Some(put(p, (140, 32)))
            }
            1 => Some(tile(Tile::new(Look::Field, State::Hover, s(lang, "Studio", "Studio")), (140, 32))),
            _ => None,
        },
    },
    Element {
        name: ("Text field", "Campo di testo"),
        h: 48,
        cell: |lang, c, id| {
            if c == 2 {
                return None;
            }
            let mut f = TextField::new(WidgetId(id), FieldKind::Search);
            f.set_click_style(true);
            f.set_clear_button(true);
            f.set_label(s(lang, "Search", "Cerca"));
            f.set_placeholder(s(lang, "Search", "Cerca"));
            f.set_width(140);
            match c {
                0 | 1 => f.set_keycap(Some(Text::from("Ctrl+F"))),
                _ => {}
            }
            match c {
                1 => f.preview_hot(true),
                3 => f.preview(&s(lang, "invoice", "fattura"), false, None, None, None),
                4 => f.preview("", true, None, None, None),
                5 => f.set_enabled(false),
                _ => {}
            }
            Some(put(f, (140, 32)))
        },
    },
    Element {
        name: ("List row", "Riga dell'elenco"),
        h: 48,
        cell: |lang, c, _| {
            let t = Tile::new(Look::ListRow, state_of(c), s(lang, "Contracts", "Contratti")).art(Art::Folder);
            Some(tile(t, (140, 32)))
        },
    },
    Element {
        name: ("Section row", "Riga di sezione"),
        h: 48,
        cell: |lang, c, _| {
            if c == 3 || c == 5 {
                return None;
            }
            let t = Tile::new(Look::Section, state_of(c), s(lang, "Apps", "App"))
                .detail(Text::from("7"))
                .glyph(Glyph::LineChevronDown);
            Some(tile(t, (140, 32)))
        },
    },
    Element {
        name: ("Column header", "Intestazione di colonna"),
        h: 48,
        cell: |lang, c, _| {
            if c == 5 {
                return None;
            }
            let t = Tile::new(Look::Header, state_of(c), s(lang, "CPU", "CPU")).hue(RES_CPU);
            Some(tile(t, (120, 32)))
        },
    },
    Element {
        name: ("Sidebar entry", "Voce della barra laterale"),
        h: 48,
        cell: |lang, c, id| match c {
            2 | 4 => Some(tile(
                Tile::new(Look::Entry, state_of(c), s(lang, "Download", "Download")).art(Art::Downloads),
                (140, 32),
            )),
            _ => {
                let mut item = entry_item(1, s(lang, "Download", "Download"), Some(Art::Downloads), None);
                let mut entry = None;
                if c == 5 {
                    item = entry_item(1, s(lang, "Stick (E:)", "Chiavetta (E:)"), Some(Art::DriveRemovable), None);
                    entry =
                        Some(NavEntry { not_ready: Some(s(lang, "Not ready", "Non pronta")), ..NavEntry::default() });
                }
                Some(put(nav_list(id, NavLook::Entries, item, entry, c == 1, c == 3), (140, 32)))
            }
        },
    },
    Element {
        name: ("Drive entry", "Voce unita"),
        h: 56,
        cell: |lang, c, id| {
            if c == 2 || c == 4 {
                return None;
            }
            let item = entry_item(1, s(lang, "Data", "Dati"), Some(Art::DriveFixed), None);
            let entry = if c == 5 {
                NavEntry { not_ready: Some(s(lang, "Not ready", "Non pronta")), ..NavEntry::default() }
            } else {
                NavEntry {
                    drive: Some(DriveLine { free: s(lang, "37 GB", "37 GB"), used: 0.7 }),
                    ..NavEntry::default()
                }
            };
            Some(put(nav_list(id, NavLook::Entries, item, Some(entry), c == 1, c == 3), (140, 46)))
        },
    },
    Element {
        name: ("Rail entry", "Voce del binario"),
        h: 48,
        cell: |lang, c, id| match c {
            2 | 4 => Some(tile(
                Tile::new(Look::Rail, state_of(c), s(lang, "Details", "Dettagli")).glyph(Glyph::PageDetails),
                (140, 36),
            )),
            5 => None,
            _ => {
                let item = entry_item(1, s(lang, "Details", "Dettagli"), None, Some(Glyph::PageDetails));
                Some(put(nav_list(id, NavLook::Rail { collapsed: false }, item, None, c == 1, c == 3), (140, 36)))
            }
        },
    },
    Element {
        name: ("Resource item", "Voce di risorsa"),
        h: 64,
        cell: |lang, c, _| {
            let t = Tile::new(Look::Resource, state_of(c), s(lang, "CPU", "CPU"))
                .detail(s(lang, "34 % - 3.42 GHz", "34 % - 3,42 GHz"))
                .glyph(Glyph::ResCpu)
                .hue(RES_CPU);
            Some(tile(t, (140, 56)))
        },
    },
    Element {
        name: ("Strip cell", "Cella della striscia"),
        h: 64,
        cell: |lang, c, _| {
            if c == 3 || c == 5 {
                return None;
            }
            let t = Tile::new(Look::Strip, state_of(c), s(lang, "CPU", "CPU"))
                .detail(Text::from("34 %"))
                .glyph(Glyph::ResCpu)
                .hue(RES_CPU);
            Some(tile(t, (140, 56)))
        },
    },
    Element {
        name: ("Inline row action", "Azione sulla riga"),
        h: 48,
        cell: |lang, c, _| {
            if c == 3 || c == 4 || c == 5 {
                return None;
            }
            let t = Tile::new(Look::Inline, state_of(c), s(lang, "Close", "Chiudi")).glyph(Glyph::CmdCloseWindow);
            Some(tile(t, (84, 24)))
        },
    },
    Element {
        name: ("Text link", "Collegamento"),
        h: 48,
        cell: |lang, c, id| {
            if c == 3 || c == 5 {
                return None;
            }
            let mut l = TextLink::new(WidgetId(id), s(lang, "Show the row", "Mostra la riga"));
            l.show(match c {
                1 => ButtonShow::Hover,
                2 => ButtonShow::Pressed,
                4 => ButtonShow::Focus,
                _ => ButtonShow::Live,
            });
            Some(put(l, (120, 20)))
        },
    },
    Element {
        name: ("Chart, focusable", "Grafico con fuoco"),
        h: 96,
        cell: |lang, c, id| {
            if c == 2 || c == 3 || c == 5 {
                return None;
            }
            let values = series();
            let mut ch = LineChart::new(WidgetId(id), s(lang, "CPU", "CPU"), ChartStyle::Main, LineScale::Percent);
            ch.set(&[LineSeries::new(&values, RES_CPU).with_area()]);
            ch.set_labels(|m| format!("{m:.0} %"), s(lang, "60 s ago", "60 s fa"), s(lang, "now", "adesso"));
            let it = lang.italian;
            ch.set_readout(move |age, v| {
                (if it { format!("{age} s fa") } else { format!("{age} s ago") }, format!("{:.0} %", v[0]))
            });
            if c == 1 {
                ch.show_readout(Some(18));
            }
            if c == 4 {
                let ring = Tile::new(Look::Ring, State::Focus, Text::from(""));
                return Some(Cell::Put(
                    Box::new(move |b, r| {
                        b.add(ch, r);
                        b.add(ring, r);
                    }),
                    (132, 76),
                ));
            }
            Some(put(ch, (132, 76)))
        },
    },
    Element {
        name: ("Toggle", "Interruttore"),
        h: 40,
        cell: |lang, c, id| {
            if matches!(c, 1 | 2 | 4) {
                return None;
            }
            let mut t = Toggle::new(WidgetId(id), s(lang, "Efficiency", "Efficienza"), c == 3);
            t.set_enabled(c != 5);
            Some(put(t, (140, 28)))
        },
    },
    Element {
        name: ("Checkbox", "Casella"),
        h: 40,
        cell: |lang, c, id| {
            if matches!(c, 1 | 2 | 4) {
                return None;
            }
            let mut b = Checkbox::new(WidgetId(id), s(lang, "Hidden", "Nascosti"), c == 3);
            b.set_enabled(c != 5);
            Some(put(b, (140, 24)))
        },
    },
    Element {
        name: ("Pinned entry", "Voce fissata"),
        h: 48,
        cell: |lang, c, id| {
            if c == 2 || c == 3 || c == 4 || c == 5 {
                return None;
            }
            let item = entry_item(1, s(lang, "Projects 2026", "Progetti 2026"), Some(Art::Folder), None);
            let entry = NavEntry {
                action: Some((
                    oled_ui::widgets::sidebar::NavAction::Pin,
                    s(lang, "Remove from Quick access", "Togli da Accesso rapido"),
                )),
                ..NavEntry::default()
            };
            Some(put(nav_list(id, NavLook::Entries, item, Some(entry), c == 1, false), (140, 32)))
        },
    },
];

fn caption(lang: UiLang, c: usize) -> Text {
    match c {
        0 => s(lang, "Rest", "A riposo"),
        1 => s(lang, "Hover", "Puntatore sopra"),
        2 => s(lang, "Pressed", "Premuto"),
        3 => s(lang, "On / open / selected", "Scelto / aperto"),
        4 => s(lang, "Focus", "Fuoco da tastiera"),
        _ => s(lang, "Disabled", "Non disponibile"),
    }
}

fn height() -> i32 {
    Y0 + ELEMENTS.iter().map(|e| e.h).sum::<i32>() + 12
}

/// The names of the elements, for tests: (en, it).
pub fn element_names() -> Vec<(&'static str, &'static str)> {
    ELEMENTS.iter().map(|e| e.name).collect()
}

/// The board: a row per element, a column per state.
pub fn page(lang: UiLang) -> Option<Page> {
    let mut b = Board::new();
    let mut id = 0u32;
    let mut next = || {
        id += 1;
        id
    };
    for c in 0..STATES {
        let w = TextLabel::new(WidgetId(next()), caption(lang, c), TypeRole::Caption, FgRole::Tertiary);
        b.add(w, (X0 + PITCH * c as i32, 12, PITCH - 8, 18));
    }
    let mut y = Y0;
    for e in &ELEMENTS {
        let name = TextLabel::new(WidgetId(next()), s(lang, e.name.0, e.name.1), TypeRole::Caption, FgRole::Secondary);
        b.add(name, (LABEL_X, y + (e.h - 18) / 2, X0 - LABEL_X - 8, 18));
        for c in 0..STATES {
            let wid = next();
            let cell = (e.cell)(lang, c, wid).unwrap_or_else(|| dash(c));
            let Cell::Put(add, (w, h)) = cell;
            add(&mut b, (X0 + PITCH * c as i32, y + (e.h - h) / 2, w, h));
        }
        y += e.h;
    }
    Some(Page {
        name: "click_states",
        size: SizeL { w: SIZE_W, h: height() },
        states: STATES as u32,
        screen: Box::new(b),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::harness::Harness;
    use oled_ui::strings::Lang;
    use oled_ui::theme::Tokens;

    #[test]
    fn the_board_has_a_row_for_every_element_of_the_click_language() {
        let names = element_names();
        for want in [
            "Command button",
            "Menu button",
            "Plate button",
            "Destructive command",
            "Toggle command",
            "Icon-only button",
            "Primary button",
            "Dialog button",
            "Segmented",
            "Tab",
            "Path segment",
            "Path field",
            "Text field",
            "List row",
            "Section row",
            "Column header",
            "Sidebar entry",
            "Drive entry",
            "Rail entry",
            "Resource item",
            "Strip cell",
            "Inline row action",
            "Text link",
            "Chart, focusable",
            "Toggle",
            "Checkbox",
        ] {
            assert!(names.iter().any(|(en, _)| *en == want), "no row for {want}");
        }
        let mut en: Vec<&str> = names.iter().map(|n| n.0).collect();
        en.sort_unstable();
        en.dedup();
        assert_eq!(en.len(), names.len(), "a row is named twice");
    }

    #[test]
    fn the_page_names_its_interactive_nodes_in_both_languages() {
        for (lang, l) in [(UiLang::EN, Lang::En), (UiLang::IT, Lang::It)] {
            let p = page(lang).unwrap();
            assert_eq!(p.states, 6);
            let h = Harness::new(p.screen, p.size, 96, Tokens::oled()).lang(l);
            h.assert_named();
            let dump = h.a11y_dump();
            assert!(dump.contains(if lang.italian { "Pulsante con etichetta" } else { "Command button" }), "{dump}");
        }
    }

    #[test]
    fn every_state_column_leaves_ink_in_every_row() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let img = h.render();
        let mut y = Y0;
        for e in &ELEMENTS {
            for c in 0..STATES {
                let r = RectP::wh(X0 + PITCH * c as i32, y, PITCH - 8, e.h);
                // A cell that is only a dash still leaves ink; so every cell of the board does.
                assert!(img.crop(r).px.iter().any(|p| p & 0x00FF_FFFF != 0), "{} column {c} is empty", e.name.0);
            }
            y += e.h;
        }
    }

    #[test]
    fn the_hover_column_differs_from_rest_where_a_state_exists() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let img = h.render();
        let mut y = Y0;
        let mut checked = 0;
        for e in &ELEMENTS {
            if !["Command button", "Destructive command", "List row", "Icon-only button", "Inline row action"]
                .contains(&e.name.0)
            {
                y += e.h;
                continue;
            }
            let rest = img.crop(RectP::wh(X0, y, PITCH - 8, e.h));
            let hover = img.crop(RectP::wh(X0 + PITCH, y, PITCH - 8, e.h));
            assert_ne!(rest.px, hover.px, "{}: hover looks like rest", e.name.0);
            checked += 1;
            y += e.h;
        }
        assert_eq!(checked, 5);
    }
}
