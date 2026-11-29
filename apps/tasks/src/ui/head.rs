//! The page head (52 px): the page's title, the count beside it, the search field and the choice of view. The right end
//! can be reserved for a button a page adds (the head lays out with or without it).

use oled_ui::model::Align;
use oled_ui::text::Trim;
use oled_ui::widgets::{
    icon_button::IconSize, Button, ButtonKind, ButtonOut, FieldKind, FieldOut, IconButton, SegOut, Segmented, TextField,
};
use oled_ui::{
    Event, EventCx, Glyph, LayoutCx, Node, NodeId, PaintCx, RectP, Role, TypeRole, UiLang, Widget, WidgetId,
};

use super::keys::chord_label;
use super::screen::CHROME;
use crate::model::view::ViewMode;
use crate::strings::{k, t};

/// The search field's widget id.
pub const SEARCH: WidgetId = WidgetId(5);
/// The segmented choice of view and, in a narrow head, its menu button.
pub const VIEW_SEG: WidgetId = WidgetId(0x12);
pub const VIEW_MENU: WidgetId = WidgetId(0x13);
/// The plate button that opens Run new task (Processes only).
pub const RUN: WidgetId = WidgetId(0x15);
/// The icon-only search button of a head too narrow for the field.
pub const SEARCH_BTN: WidgetId = WidgetId(0x16);

/// The head's height, the search field's widths and the pane widths under which the field narrows and the choice of view
/// becomes a menu, logical px.
pub const HEIGHT: i32 = 52;
const FIELD_W: i32 = 300;
const FIELD_W_NARROW: i32 = 200;
const NARROW_FIELD_BELOW: i32 = 1000;
/// The narrowest the field gets before it becomes an icon, logical px.
const FIELD_MIN: i32 = 160;
const MENU_BELOW: i32 = 820;
const PAD_L: i32 = 20;
const PAD_R: i32 = 16;
const GAP: i32 = 10;
const COUNT_GAP: i32 = 6;
/// The slot of the title's node among the nodes of CHROME.
const TITLE_SLOT: u32 = 3;
/// The menu button's height (the control height of the click language).
const MENU_H: i32 = 32;

/// What the head tells the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadOut {
    /// The search field's text changed.
    Query(String),
    /// A view was chosen in the segmented control.
    View(ViewMode),
    /// The menu button of a narrow head was pressed: the plate to open the menu under.
    ViewMenu(RectP),
    /// The Run new task button was pressed.
    Run,
}

const MODES: [ViewMode; 3] = [ViewMode::Grouped, ViewMode::Tree, ViewMode::List];

fn index_of(m: ViewMode) -> usize {
    MODES.iter().position(|x| *x == m).unwrap_or(0)
}

fn mode_name(lang: UiLang, m: ViewMode) -> String {
    let key = match m {
        ViewMode::Grouped => k::TASKS_VIEW_GROUPED,
        ViewMode::Tree => k::TASKS_VIEW_TREE,
        ViewMode::List => k::TASKS_VIEW_LIST,
    };
    t(lang, key).into_owned()
}

pub struct Head {
    field: Option<TextField>,
    seg: Option<Segmented>,
    menu: Option<Button>,
    /// Run new task, at the right end of the head.
    run: Option<Button>,
    run_rect: RectP,
    /// The icon-only search button, and where it was laid out (empty while the field shows or no room is left).
    search_btn: Option<IconButton>,
    btn_rect: RectP,
    /// The head is too narrow for the field: it is an icon until opened over the title.
    icon: bool,
    /// The field is open over the head (an icon head only).
    open: bool,
    /// The title's width as measured, physical px.
    title_w: i32,
    /// The field's place in the last layout (empty while it is only an icon).
    field_rect: RectP,
    view_rect: RectP,
    /// What the controls were written in: the language and the view whose name the menu button carries.
    built: Option<(UiLang, ViewMode)>,
    /// What the search field holds (a mirror: the kit's field is only reachable with a mutable borrow).
    typed: String,
    title: String,
    count: String,
    title_rect: RectP,
    count_rect: RectP,
    rect: RectP,
    /// Physical px kept free at the right end for a button of the page.
    trailing: i32,
    narrow_view: bool,
    menu_plate: RectP,
    /// The choice of view shows (Processes has one; Details is one flat list).
    views: bool,
}

impl Default for Head {
    fn default() -> Head {
        Head {
            field: None,
            seg: None,
            menu: None,
            run: None,
            run_rect: RectP::EMPTY,
            search_btn: None,
            btn_rect: RectP::EMPTY,
            icon: false,
            open: false,
            title_w: 0,
            field_rect: RectP::EMPTY,
            view_rect: RectP::EMPTY,
            built: None,
            typed: String::new(),
            title: String::new(),
            count: String::new(),
            title_rect: RectP::EMPTY,
            count_rect: RectP::EMPTY,
            rect: RectP::EMPTY,
            trailing: 0,
            narrow_view: false,
            menu_plate: RectP::EMPTY,
            views: true,
        }
    }
}

impl Head {
    fn build(&mut self, lang: UiLang, mode: ViewMode) {
        self.built = Some((lang, mode));
        let mut field = TextField::new(SEARCH, FieldKind::Search);
        field.set_click_style(true);
        field.set_placeholder(t(lang, k::TASKS_SEARCH_PLACEHOLDER).into_owned().into());
        field.set_label(t(lang, k::TASKS_SEARCH_LABEL).into_owned().into());
        field.set_clear_button(true);
        field.set_keycap(Some(chord_label("Ctrl+F", lang).into()));
        field.set_width(FIELD_W);
        if !self.typed.is_empty() {
            // A language switch keeps what was typed (there is no event context here to set it the usual way).
            field.preview(&self.typed, false, None, None, None);
        }
        self.field = Some(field);
        let names: Vec<_> = MODES.iter().map(|m| mode_name(lang, *m).into()).collect();
        self.seg = Some({
            let mut s = Segmented::new(VIEW_SEG, t(lang, k::TASKS_HEAD_VIEW), names, Some(index_of(mode)));
            s.set_click_style(true);
            s
        });
        let label = oled_sys::i18n::subst(&t(lang, k::TASKS_HEAD_VIEW_MENU), &[("name", &mode_name(lang, mode))]);
        self.menu = Some(Button::new(VIEW_MENU, label.into(), ButtonKind::Menu));
        let mut run = Button::new(RUN, t(lang, k::TASKS_RUN_TITLE), ButtonKind::Plate).with_glyph(Glyph::CmdRun);
        run.set_tip(Some(format!("{}  {}", t(lang, k::TASKS_RUN_TITLE), chord_label("Ctrl+N", lang)).into()));
        self.run = Some(run);
        let tip = format!("{} \u{b7} {}", t(lang, k::TASKS_SEARCH_ICON_TIP), chord_label("Ctrl+F", lang));
        let mut btn = IconButton::new(SEARCH_BTN, Glyph::Search, tip.into());
        btn.set_size(IconSize::Large);
        self.search_btn = Some(btn);
    }

    /// The head shows the search as an icon and the field is not open: it is opened before it takes the focus.
    pub fn open_search(&mut self, cx: &mut EventCx) {
        if self.icon && !self.open {
            self.open = true;
            cx.relayout();
        }
    }

    /// An icon head's field closes (only while it holds no query: a filter is never invisible).
    pub fn close_search(&mut self) -> bool {
        let was = self.open;
        if self.typed.is_empty() {
            self.open = false;
        }
        was && !self.open
    }

    /// Whether the search is an icon in this head, and whether the field is open over the head.
    pub fn search_icon(&self) -> (bool, bool) {
        (self.icon, self.open || (self.icon && !self.typed.is_empty()))
    }

    /// The title's rect and the width its text measured (physical px).
    pub fn title(&self) -> (RectP, i32) {
        (self.title_rect, self.title_w)
    }

    /// The head's own rect.
    pub fn rect(&self) -> RectP {
        self.rect
    }

    /// The search field's rect (empty while it is only an icon).
    pub fn field_rect(&self) -> RectP {
        self.field_rect
    }

    /// The count's rect (empty when it is left out).
    pub fn count_rect(&self) -> RectP {
        self.count_rect
    }

    /// The search icon's rect (empty while the field shows).
    pub fn icon_rect(&self) -> RectP {
        self.btn_rect
    }

    /// Every child of the head as laid out, by name, with the empty ones left out.
    pub fn children(&self) -> Vec<(&'static str, RectP)> {
        let all = [
            ("title", self.title_rect),
            ("count", self.count_rect),
            ("field", self.field_rect),
            ("icon", self.btn_rect),
            ("view", self.view_rect),
            ("run", self.run_rect),
        ];
        all.into_iter().filter(|(_, r)| !r.is_empty()).collect()
    }

    /// Run new task's button, as laid out (empty on a page without it).
    pub fn run_rect(&self) -> RectP {
        self.run_rect
    }

    /// Whether the head offers the choice of view.
    pub fn set_view_choice(&mut self, on: bool) {
        self.views = on;
    }

    /// Reserves `px` physical px at the right end of the head for a button of the page.
    pub fn reserve_right(&mut self, px: i32) {
        self.trailing = px.max(0);
    }

    /// The reserved place at the right end (physical px), once laid out.
    pub fn trailing_rect(&self) -> RectP {
        RectP { l: self.rect.r - self.trailing, ..self.rect }
    }

    /// Lays the head out in `rect`; `count` is the text beside the title.
    pub fn layout(&mut self, cx: &mut LayoutCx, rect: RectP, mode: ViewMode, title: String, count: String) {
        self.rect = rect;
        let lang = cx.lang();
        if self.built.map(|b| b.0) != Some(lang) || self.built.map(|b| b.1) != Some(mode) {
            self.build(lang, mode);
        }
        self.title = title;
        self.count = count;
        let (Some(field), Some(seg), Some(menu)) = (self.field.as_mut(), self.seg.as_mut(), self.menu.as_mut()) else {
            return;
        };
        seg.set_selected(Some(index_of(mode)));
        let mut right = rect.r - cx.px(PAD_R) - self.trailing;
        let gap = cx.px(GAP);
        // Run new task sits at the right end of the Processes head; the rest moves left of it.
        // Its node is pushed last (reading order: the field, the view, then this button).
        self.run_rect = RectP::EMPTY;
        if let (true, Some(run)) = (self.views, self.run.as_mut()) {
            let size = run.preferred(cx);
            self.run_rect = RectP::wh(right - size.w, rect.t + (rect.h() - size.h) / 2, size.w, size.h);
            right = self.run_rect.l - gap;
        }
        self.narrow_view = self.views && rect.w() < cx.px(MENU_BELOW);
        // The view control's place first (the field sits to its left), then the nodes in reading order: field, view.
        let view_w = match (self.views, self.narrow_view) {
            (false, _) => 0,
            (true, true) => menu.preferred(cx).w,
            (true, false) => seg.width(cx),
        };
        let view_l = right - view_w;
        let title_font = cx.font(TypeRole::Title);
        let caption_font = cx.font(TypeRole::Caption);
        let left = rect.l + cx.px(PAD_L);
        // The title is measured first and keeps its whole width at every size.
        let tw = cx.text().width(&self.title, title_font);
        self.title_w = tw;
        let region_r = if self.views { view_l - gap } else { right };
        let target = cx.px(if rect.w() < cx.px(NARROW_FIELD_BELOW) { FIELD_W_NARROW } else { FIELD_W });
        let room_for_field = region_r - (left + tw + gap);
        self.icon = room_for_field < cx.px(FIELD_MIN);
        if !self.icon {
            self.open = false;
        }
        let shows_query = self.icon && (self.open || !self.typed.is_empty());
        self.field_rect = RectP::EMPTY;
        self.btn_rect = RectP::EMPTY;
        let band = |l: i32, r: i32| RectP { l, t: rect.t, r, b: rect.b };
        if shows_query {
            // The field covers the title and the count, from the left padding to the view control.
            self.field_rect = band(left, region_r.max(left));
        } else if self.icon {
            let side = cx.px(cx.tokens().size.click_h);
            if room_for_field >= side {
                let at = RectP::wh(region_r - side, rect.t + (rect.h() - side) / 2, side, side);
                self.btn_rect = at;
            }
        } else {
            let fw = room_for_field.min(target);
            self.field_rect = band(region_r - fw, region_r);
        }
        field.layout(cx, self.field_rect);
        if let Some(btn) = self.search_btn.as_mut() {
            if !self.btn_rect.is_empty() {
                btn.layout(cx, self.btn_rect);
            }
        }
        self.view_rect = RectP::EMPTY;
        if !self.views {
            // No choice of view on this page.
        } else if self.narrow_view {
            let h = cx.px(MENU_H);
            self.menu_plate = RectP::wh(view_l, rect.t + (rect.h() - h) / 2, view_w, h);
            self.view_rect = self.menu_plate;
            menu.layout(cx, self.menu_plate);
        } else {
            self.view_rect = RectP::wh(view_l, rect.t, view_w, rect.h());
            seg.layout(cx, RectP { l: view_l, t: rect.t, r: right, b: rect.b });
        }
        if let (true, Some(run)) = (self.views, self.run.as_mut()) {
            run.layout(cx, self.run_rect);
        }
        self.title_rect = RectP::EMPTY;
        self.count_rect = RectP::EMPTY;
        if shows_query {
            return;
        }
        self.title_rect = RectP { l: left, t: rect.t, r: left + tw, b: rect.b };
        let count_l = left + tw + cx.px(COUNT_GAP);
        let count_r = if self.field_rect.is_empty() { region_r } else { self.field_rect.l - gap };
        let cw = cx.text().width(&self.count, caption_font);
        // The count shows whole or not at all: a cut count reads as a wrong number.
        if count_r - count_l >= cw && cw > 0 {
            self.count_rect = RectP { l: count_l, t: rect.t, r: count_l + cw, b: rect.b };
        }
        cx.push(
            Node::new(NodeId::new(CHROME, TITLE_SLOT), Role::Label, self.title_rect).label(self.title.clone().into()),
        );
    }

    pub fn paint(&self, cx: &mut PaintCx) {
        let c = cx.tokens().color.clone();
        let hot = if cx.tokens().high_contrast { c.fg_primary } else { c.fg_hot };
        if !self.title_rect.is_empty() {
            cx.text_in(&self.title, TypeRole::Title, self.title_rect, Align::Start, Trim::End, hot);
        }
        if !self.count_rect.is_empty() {
            cx.text_in(&self.count, TypeRole::Caption, self.count_rect, Align::Start, Trim::End, c.fg_tertiary);
        }
        if let Some(f) = &self.field {
            if !self.field_rect.is_empty() {
                f.paint(cx);
            }
        }
        if let (false, Some(b)) = (self.btn_rect.is_empty(), &self.search_btn) {
            b.paint(cx);
        }
        if let (true, Some(run)) = (self.views, &self.run) {
            run.paint(cx);
        }
        if !self.views {
            // No choice of view on this page.
        } else if self.narrow_view {
            if let Some(b) = &self.menu {
                b.paint(cx);
            }
        } else if let Some(s) = &self.seg {
            s.paint(cx);
        }
    }

    pub fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<HeadOut> {
        let node = self.field.as_ref().map(|f| f.node_id());
        if self.icon {
            if matches!(ev, Event::FocusOut) && node.is_some() && cx.target() == node && self.close_search() {
                cx.relayout();
            }
            if !self.btn_rect.is_empty() {
                if let Some(ButtonOut::Clicked) = self.search_btn.as_mut().and_then(|b| b.event(cx, ev)) {
                    self.open = true;
                    cx.relayout();
                    if let Some(n) = node {
                        cx.set_focus(n);
                    }
                    return None;
                }
            }
        }
        if let Some(f) = self.field.as_mut().filter(|_| !self.field_rect.is_empty()) {
            if let Some(out) = f.event(cx, ev) {
                if out == FieldOut::Changed {
                    self.typed = f.text().to_string();
                    return Some(HeadOut::Query(self.typed.clone()));
                }
                return None;
            }
        }
        if !self.views {
            return None;
        }
        if let Some(ButtonOut::Clicked) = self.run.as_mut().and_then(|b| b.event(cx, ev)) {
            return Some(HeadOut::Run);
        }
        if let Some(SegOut::Selected(i)) = self.seg.as_mut().and_then(|s| s.event(cx, ev)) {
            return MODES.get(i).map(|m| HeadOut::View(*m));
        }
        if let Some(ButtonOut::Clicked) = self.menu.as_mut().and_then(|b| b.event(cx, ev)) {
            return Some(HeadOut::ViewMenu(self.menu_rect()));
        }
        None
    }

    fn menu_rect(&self) -> RectP {
        self.menu_plate
    }

    pub fn field(&mut self) -> Option<&mut TextField> {
        self.field.as_mut()
    }

    /// The text the search field holds.
    pub fn query(&self) -> &str {
        &self.typed
    }

    pub fn set_typed(&mut self, s: &str) {
        self.typed.clear();
        self.typed.push_str(s);
    }

    /// The node an F6 into the head lands on: the search field.
    pub fn focus_node(&self) -> NodeId {
        NodeId::new(SEARCH, 0)
    }
}
