//! Run new task: a modal sheet over the window, like the kit's Dialog but with a field. The field is "Open" with a
//! drop-down of the last ten entries; "Browse..." asks the launcher for the system's open-file dialog; OK (or Enter)
//! hands the text to the launcher and remembers it; nothing runs before that.

use oled_ui::cx::Anchor;
use oled_ui::model::Align;
use oled_ui::text::{LayoutOpts, Trim};
use oled_ui::widgets::{Button, ButtonKind, ButtonOut, FieldKind, FieldOut, IconButton, TextField};
use oled_ui::{
    A11yAction, CommandId, Event, EventCx, Glyph, Key, LayoutCx, MenuId, Node, NodeId, PaintCx, PointP, RectP, Role,
    TypeRole, UiLang, Widget, WidgetId,
};

use super::commands::RUN_NEW;
use super::screen::{TasksScreen, TABLE};
use crate::app::state;
use crate::strings::{k, t};

/// The widget ids of the sheet: the field, its drop-down button, the panel, and the three buttons.
pub const FIELD: WidgetId = WidgetId(0x90);
pub const DROP: WidgetId = WidgetId(0x91);
pub const PANEL: WidgetId = WidgetId(0x92);
pub const BROWSE: WidgetId = WidgetId(0x93);
pub const CANCEL: WidgetId = WidgetId(0x94);
pub const OK: WidgetId = WidgetId(0x95);

/// The gaps of the sheet, logical px: under the title, under the label, between the field and its drop-down, above the
/// buttons, between two buttons.
const TITLE_GAP: i32 = 16;
const LABEL_GAP: i32 = 6;
const LABEL_H: i32 = 16;
const DROP_GAP: i32 = 4;
const BUTTON_ROW_GAP: i32 = 20;
const BUTTON_GAP: i32 = 8;

/// What the sheet tells the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Out {
    Cancel,
    Browse,
    Run(String),
}

/// The sheet while it is open.
struct Sheet {
    field: TextField,
    drop: IconButton,
    browse: Button,
    cancel: Button,
    ok: Button,
    /// The entries of the drop-down, newest first, and the list that shows them.
    history: Vec<String>,
    list: Option<MenuId>,
    highlight: Option<usize>,
    /// What the field holds (a mirror: the kit's field is only reachable with a mutable borrow).
    typed: String,
    /// Where the focus was before the sheet opened.
    back: Option<NodeId>,
    client: RectP,
    panel: RectP,
    title_at: PointP,
    title: String,
    label: String,
    label_rect: RectP,
    field_rect: RectP,
}

/// The sheet's state on the screen.
#[derive(Default)]
pub struct RunState {
    sheet: Option<Sheet>,
}

impl RunState {
    pub fn is_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// What the field holds now.
    pub fn text(&self) -> Option<&str> {
        self.sheet.as_ref().map(|s| s.typed.as_str())
    }

    /// The entries of the drop-down.
    pub fn history(&self) -> Vec<String> {
        self.sheet.as_ref().map_or_else(Vec::new, |s| s.history.clone())
    }

    /// The entry the list's highlight stands on.
    pub fn highlight(&self) -> Option<usize> {
        self.sheet.as_ref().and_then(|s| s.highlight)
    }

    /// Whether the drop-down list is open.
    pub fn list_open(&self) -> bool {
        self.sheet.as_ref().is_some_and(|s| s.list.is_some())
    }

    /// The nodes of the buttons, for tests.
    pub fn node(&self, id: WidgetId) -> NodeId {
        NodeId::new(id, 0)
    }

    /// Types into the field as if the person had (scenes).
    pub fn preset(&mut self, cx: &mut EventCx, text: &str) {
        if let Some(s) = self.sheet.as_mut() {
            s.field.set_text(cx, text, false);
            s.typed = text.to_string();
            s.ok.set_enabled(!text.trim().is_empty());
            cx.damage_ringed(s.ok.rect());
        }
    }

    /// Opens the drop-down list (scenes).
    pub fn show_list(&mut self, cx: &mut EventCx) {
        if let Some(s) = self.sheet.as_mut() {
            s.toggle_list(cx);
        }
    }
}

/// Whether a widget id is one of the sheet's.
pub fn owns(id: WidgetId) -> bool {
    [FIELD, DROP, PANEL, BROWSE, CANCEL, OK].contains(&id)
}

impl Sheet {
    fn new(lang: UiLang, history: Vec<String>, back: Option<NodeId>) -> Sheet {
        let mut field = TextField::new(FIELD, FieldKind::Plain);
        field.set_label(t(lang, k::TASKS_RUN_OPEN));
        field.set_placeholder(t(lang, k::TASKS_RUN_PLACEHOLDER));
        let drop = IconButton::new(DROP, Glyph::LineChevronDown, t(lang, k::TASKS_RUN_HISTORY_TIP));
        let browse = Button::new(BROWSE, t(lang, k::TASKS_RUN_BROWSE), ButtonKind::Dialog);
        let cancel = Button::new(CANCEL, t(lang, k::TASKS_RUN_CANCEL), ButtonKind::Dialog);
        let mut ok = Button::new(OK, t(lang, k::TASKS_RUN_OK), ButtonKind::Primary);
        ok.set_enabled(false);
        Sheet {
            field,
            drop,
            browse,
            cancel,
            ok,
            history,
            list: None,
            highlight: None,
            typed: String::new(),
            back,
            client: RectP::EMPTY,
            panel: RectP::EMPTY,
            title_at: PointP { x: 0, y: 0 },
            title: t(lang, k::TASKS_RUN_TITLE).into_owned(),
            label: t(lang, k::TASKS_RUN_OPEN).into_owned(),
            label_rect: RectP::EMPTY,
            field_rect: RectP::EMPTY,
        }
    }

    fn tab_order(&self) -> Vec<NodeId> {
        let mut v = vec![self.field.node_id(), NodeId::new(DROP, 0), NodeId::new(BROWSE, 0), NodeId::new(CANCEL, 0)];
        if !self.typed.trim().is_empty() {
            v.push(NodeId::new(OK, 0));
        }
        v
    }

    fn cycle(&self, cx: &mut EventCx, back: bool) {
        let order = self.tab_order();
        let at = cx.focused().and_then(|f| order.iter().position(|n| *n == f));
        let n = order.len();
        let to = match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        cx.set_focus(order[to]);
    }

    fn items(&self) -> Vec<oled_ui::Text> {
        self.history.iter().map(|e| e.clone().into()).collect()
    }

    fn close_list(&mut self, cx: &mut EventCx) {
        if self.list.take().is_some() {
            cx.close_menus();
        }
        self.highlight = None;
    }

    fn toggle_list(&mut self, cx: &mut EventCx) {
        if self.list.is_some() {
            self.close_list(cx);
        } else if !self.history.is_empty() {
            let items = self.items();
            self.list = Some(cx.open_list(items, Anchor::Below(self.field_rect), None));
        }
    }

    fn move_highlight(&mut self, cx: &mut EventCx, down: bool) {
        let n = self.history.len();
        if n == 0 {
            return;
        }
        let next = match (self.highlight, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1).min(n - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.highlight = Some(next);
        if let Some(id) = self.list {
            cx.update_list(id, self.items(), self.highlight);
        }
    }

    /// An entry of the drop-down becomes the text, selected, and the focus goes to the field.
    fn take(&mut self, cx: &mut EventCx, text: &str) {
        self.close_list(cx);
        self.field.set_text(cx, text, true);
        self.typed = text.to_string();
        self.ok.set_enabled(!text.trim().is_empty());
        cx.damage_ringed(self.ok.rect());
        cx.set_focus(self.field.node_id());
    }

    fn run_out(&self) -> Option<Out> {
        let text = self.typed.trim();
        (!text.is_empty()).then(|| Out::Run(text.to_string()))
    }

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.client = rect;
        let size = cx.tokens().size.clone();
        let pad = cx.px(cx.tokens().space.s6);
        let w = cx.px(size.dialog_w).min((rect.w() - 2 * cx.px(cx.tokens().space.s4)).max(0));
        let inner = (w - 2 * pad).max(1);
        let title_f = cx.font(TypeRole::Title);
        let title = cx.text().layout(
            &oled_ui::Text::from(self.title.clone()),
            title_f,
            &LayoutOpts { max_width: Some(inner), trim: Trim::End, wrap: false },
        );
        let bh = cx.px(size.click_h);
        let h = pad
            + title.height
            + cx.px(TITLE_GAP)
            + cx.px(LABEL_H)
            + cx.px(LABEL_GAP)
            + bh
            + cx.px(BUTTON_ROW_GAP)
            + bh
            + pad;
        let (l, t) = (rect.l + (rect.w() - w) / 2, rect.t + (rect.h() - h) / 2);
        self.panel = RectP::wh(l, t, w, h);
        self.title_at = PointP { x: l + pad, y: t + pad };
        let mut y = t + pad + title.height + cx.px(TITLE_GAP);
        self.label_rect = RectP::wh(l + pad, y, inner, cx.px(LABEL_H));
        y += cx.px(LABEL_H) + cx.px(LABEL_GAP);
        self.field_rect = RectP::wh(l + pad, y, inner - bh - cx.px(DROP_GAP), bh);
        let drop_rect = RectP::wh(l + pad + inner - bh, y, bh, bh);
        y += bh + cx.px(BUTTON_ROW_GAP);
        // The scrim takes every pointer press outside the panel.
        cx.push(Node::new(NodeId::new(PANEL, u32::MAX), Role::Group, rect));
        cx.push(Node::new(NodeId::new(PANEL, 0), Role::Dialog, self.panel).label(self.title.clone().into()));
        self.field.layout(cx, self.field_rect);
        self.drop.layout(cx, drop_rect);
        // "Browse..." at the left, "Cancel" and the primary "OK" at the right.
        let (bw_browse, bw_cancel, bw_ok) =
            (self.browse.preferred(cx).w, self.cancel.preferred(cx).w, self.ok.preferred(cx).w);
        let right = self.panel.r - pad;
        let ok = RectP::wh(right - bw_ok, y, bw_ok, bh);
        let cancel = RectP::wh(ok.l - cx.px(BUTTON_GAP) - bw_cancel, y, bw_cancel, bh);
        self.ok.layout(cx, ok);
        self.cancel.layout(cx, cancel);
        self.browse.layout(cx, RectP::wh(l + pad, y, bw_browse, bh));
    }

    fn paint(&self, cx: &mut PaintCx) {
        let c = cx.tokens().color.clone();
        cx.fill(self.client, 0, c.scrim);
        let radius = cx.px(cx.tokens().radius.l);
        cx.fill(self.panel, radius, c.bg);
        cx.stroke(self.panel, radius, cx.px(1).max(1), c.rim_surface);
        let title_rect = RectP {
            l: self.title_at.x,
            t: self.title_at.y,
            r: self.panel.r - (self.title_at.x - self.panel.l),
            b: self.label_rect.t - cx.px(TITLE_GAP),
        };
        cx.text_in(&self.title, TypeRole::Title, title_rect, Align::Start, Trim::End, c.fg_primary);
        cx.text_in(&self.label, TypeRole::Caption, self.label_rect, Align::Start, Trim::End, c.fg_secondary);
        self.field.paint(cx);
        self.drop.paint(cx);
        self.browse.paint(cx);
        self.cancel.paint(cx);
        self.ok.paint(cx);
    }

    /// One event: what the sheet asks of the screen, if anything.
    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<Out> {
        match ev {
            Event::ListPicked { menu, index } if Some(*menu) == self.list => {
                self.list = None;
                self.highlight = None;
                if let Some(e) = self.history.get(*index).cloned() {
                    self.take(cx, &e);
                }
                return None;
            }
            Event::MenuClosed(id) if Some(*id) == self.list => {
                self.list = None;
                self.highlight = None;
                return None;
            }
            Event::Key { key, down: true, mods, .. } => {
                let in_field = cx.focused() == Some(self.field.node_id());
                match *key {
                    Key::ESC => {
                        cx.consume();
                        if self.list.is_some() {
                            self.close_list(cx);
                            return None;
                        }
                        return Some(Out::Cancel);
                    }
                    Key::TAB if !mods.ctrl() && !mods.alt() => {
                        cx.consume();
                        self.close_list(cx);
                        self.cycle(cx, mods.shift());
                        return None;
                    }
                    Key::DOWN | Key::UP if in_field && (self.list.is_some() || (*key == Key::DOWN && mods.alt())) => {
                        cx.consume();
                        if self.list.is_none() {
                            self.toggle_list(cx);
                        }
                        self.move_highlight(cx, *key == Key::DOWN);
                        return None;
                    }
                    Key::ENTER if self.list.is_some() && self.highlight.is_some() => {
                        cx.consume();
                        if let Some(e) = self.highlight.and_then(|i| self.history.get(i)).cloned() {
                            self.take(cx, &e);
                        }
                        return None;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if let Some(ButtonOut::Clicked) = self.drop.event(cx, ev) {
            self.toggle_list(cx);
            return None;
        }
        if let Some(ButtonOut::Clicked) = self.browse.event(cx, ev) {
            return Some(Out::Browse);
        }
        if let Some(ButtonOut::Clicked) = self.cancel.event(cx, ev) {
            return Some(Out::Cancel);
        }
        if let Some(ButtonOut::Clicked) = self.ok.event(cx, ev) {
            return self.run_out();
        }
        if let Some(out) = self.field.event(cx, ev) {
            match out {
                FieldOut::Changed => {
                    self.typed = self.field.text().to_string();
                    self.ok.set_enabled(!self.typed.trim().is_empty());
                    cx.damage_ringed(self.ok.rect());
                    self.close_list(cx);
                }
                FieldOut::Committed(_) => return self.run_out(),
                _ => {}
            }
        }
        // An accessibility click on the scrim does nothing; Enter on a button was the button's.
        let _ = A11yAction::Click;
        None
    }
}

// ---- the screen's hooks

/// RUN_NEW (the button and Ctrl+N): opens the sheet on Processes and Details when nothing else is open.
pub fn on_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    if id != RUN_NEW || s.p.run.sheet.is_some() || s.notices.dialog_open() {
        return;
    }
    if !super::details::hosts_band(s.chrome.page()) {
        return;
    }
    let sheet = Sheet::new(cx.lang(), s.deps.state.run_history(), cx.focused());
    cx.set_focus(sheet.field.node_id());
    s.p.run.sheet = Some(sheet);
    cx.relayout();
}

/// Laid out over the whole client, after the window and the other dialog.
pub fn layout(s: &mut TasksScreen, cx: &mut LayoutCx, client: RectP) {
    if let Some(sheet) = s.p.run.sheet.as_mut() {
        sheet.layout(cx, client);
    }
}

pub fn paint(s: &TasksScreen, cx: &mut PaintCx) {
    if let Some(sheet) = &s.p.run.sheet {
        sheet.paint(cx);
    }
}

/// Whether the sheet takes this event: every input while it is open, and what its drop-down list sends.
pub fn takes(s: &TasksScreen, ev: &Event) -> bool {
    s.p.run.sheet.is_some()
        && (super::screen::is_input(ev)
            || matches!(ev, Event::A11y(..) | Event::ListPicked { .. } | Event::MenuClosed(_)))
}

/// An event for the open sheet. OK or Enter runs the text; Cancel or Esc closes without running.
pub fn event(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) {
    let Some(mut sheet) = s.p.run.sheet.take() else { return };
    match sheet.event(cx, ev) {
        None => s.p.run.sheet = Some(sheet),
        Some(Out::Browse) => {
            // The system's dialog opens over this window; its answer comes back as a message.
            if let Err(code) = s.deps.launcher.browse_program(0) {
                super::band::open_failed(s, cx, code);
            }
            s.p.run.sheet = Some(sheet);
        }
        Some(Out::Cancel) => close(s, cx, sheet),
        Some(Out::Run(text)) => {
            close(s, cx, sheet);
            s.deps.state.push_run(&text);
            state::note_change(cx, &s.deps.state);
            if let Err(code) = s.deps.launcher.run_command(&text) {
                super::band::open_failed(s, cx, code);
            }
        }
    }
}

fn close(s: &mut TasksScreen, cx: &mut EventCx, mut sheet: Sheet) {
    sheet.close_list(cx);
    cx.relayout();
    let _ = s;
    cx.set_focus(sheet.back.unwrap_or(NodeId::new(TABLE, 0)));
}

/// The open-file dialog ended: the path chosen goes into the field, selected; a cancel changes nothing.
pub fn on_browsed(s: &mut TasksScreen, cx: &mut EventCx, path: Option<String>) {
    let Some(sheet) = s.p.run.sheet.as_mut() else { return };
    if let Some(p) = path.filter(|p| !p.is_empty()) {
        // A path with a space is quoted so it runs as one file.
        let text = if p.contains(char::is_whitespace) { format!("\"{p}\"") } else { p };
        sheet.take(cx, &text);
    } else {
        cx.set_focus(sheet.field.node_id());
    }
}