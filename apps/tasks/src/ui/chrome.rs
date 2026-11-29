//! The frame around the page: the left bar, the page head and the status line. The bar and the head have their own files
//! (rail.rs, head.rs); this one holds what they share (the page, the counts, the paused look) and the status line.

use oled_sysmon::fmt::{self, Cell, NumFmt};
use oled_ui::model::{Align, FgRole};
use oled_ui::text::Trim;
use oled_ui::widgets::{Button, ButtonKind, ButtonOut};
use oled_ui::{
    Chord, CommandId, Event, EventCx, Glyph, Ink, LayoutCx, Node, NodeId, PaintCx, PointP, RectP, Role, TypeRole,
    UiLang, Widget, WidgetId,
};

use super::commands::{
    MORE, PAGE_DETAILS, PAGE_PERFORMANCE, PAGE_PROCESSES, PAUSE, RAIL_TOGGLE, VIEW_GROUPED, VIEW_LIST, VIEW_TREE,
};
pub use super::head::SEARCH;
use super::head::{Head, HeadOut, HEIGHT as HEAD_H, VIEW_MENU, VIEW_SEG};
use super::rail::{self, Rail, RailOut, RAIL, RAIL_TOGGLE_BUTTON};
use super::screen::{TasksScreen, CHROME, STATUS_H};
use super::{more_menu, pages};
use crate::app::options::RailMode;
use crate::app::sampling::Status;
use crate::model::view::{Page, ViewMode};
use crate::strings::{k, t};

/// The status line's pause button.
pub const STATUS_PAUSE: WidgetId = WidgetId(0x14);

/// The status line's padding, the button's height and the gaps between its parts, logical px.
const STATUS_PAD: i32 = 14;
const PAUSE_H: i32 = 24;
const PART_GAP: i32 = 12;
const HELD_GLYPH: i32 = 14;
const HELD_GAP: i32 = 6;
/// The slot of the status line's node among the nodes of CHROME.
const STATUS_SLOT: u32 = 2;

/// What the frame tells the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChromeOut {
    Command(CommandId),
    /// The search field's text changed.
    Query(String),
    /// The menu button of a narrow head: the plate to open the view menu under.
    ViewMenu(RectP),
}

/// What the lists hold: the apps (known while the grouped list is built), the processes and their threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub apps: Option<usize>,
    pub procs: usize,
    pub threads: u64,
}

#[derive(Default)]
pub struct Chrome {
    rail: Rail,
    head: Head,
    page: Page,
    status: Option<Status>,
    /// (matching, all) while a query stands: it replaces the head's count.
    count: Option<(usize, usize)>,
    totals: Totals,
    held: bool,
    /// The bar as the last layout had it: collapsed (by the saved choice or by a narrow window).
    collapsed: bool,
    pause: Option<Button>,
    pause_paused: bool,
    /// The language the status line was written in.
    lang: UiLang,
    line: StatusParts,
}

/// The status line's places, from the last layout.
#[derive(Default)]
struct StatusParts {
    rect: RectP,
    left: String,
    left_rect: RectP,
    held_glyph: RectP,
    held: String,
    held_rect: RectP,
    right: String,
    right_fg: Option<FgRole>,
    right_rect: RectP,
}

/// "2", "0.5" (decimal comma in Italian).
fn seconds(ms: u32, lang: UiLang) -> String {
    let sign = if lang.italian { ',' } else { '.' };
    if ms.is_multiple_of(1000) {
        (ms / 1000).to_string()
    } else {
        format!("{}{sign}{}", ms / 1000, (ms % 1000) / 100)
    }
}

/// The status words and their colour.
pub fn status_text(lang: UiLang, s: Status) -> (String, FgRole) {
    let every = |key, ms| oled_sys::i18n::subst(&t(lang, key), &[("s", &seconds(ms, lang))]);
    match s {
        Status::Every { period_ms } => (every(k::TASKS_STATUS_EVERY, period_ms), FgRole::Secondary),
        Status::EveryIdle { period_ms } => (every(k::TASKS_STATUS_EVERY_IDLE, period_ms), FgRole::Secondary),
        Status::Paused => (t(lang, k::TASKS_STATUS_PAUSED).into_owned(), FgRole::Attention),
    }
}

/// "3 of 41".
pub fn count_text(lang: UiLang, matching: usize, total: usize) -> String {
    oled_sys::i18n::subst(
        &t(lang, k::TASKS_SEARCH_COUNT),
        &[("n", &matching.to_string()), ("total", &total.to_string())],
    )
}

fn number(n: u64, nf: NumFmt) -> String {
    let mut c = Cell::EMPTY;
    fmt::count(n, nf, &mut c);
    c.text().to_string()
}

fn num_fmt(lang: UiLang) -> NumFmt {
    if lang.italian {
        NumFmt::IT
    } else {
        NumFmt::EN
    }
}

/// "7 apps · 142 processes", or "142 processes" while the apps are not counted.
pub fn totals_count(lang: UiLang, t_: Totals) -> String {
    let nf = num_fmt(lang);
    let procs = number(t_.procs as u64, nf);
    match t_.apps {
        Some(apps) => oled_sys::i18n::subst(
            &t(lang, k::TASKS_HEAD_COUNT),
            &[("apps", &number(apps as u64, nf)), ("procs", &procs)],
        ),
        None => oled_sys::i18n::subst(&t(lang, k::TASKS_HEAD_COUNT_PROCS), &[("procs", &procs)]),
    }
}

/// "142 processes · 2,318 threads".
pub fn totals_line(lang: UiLang, t_: Totals) -> String {
    let nf = num_fmt(lang);
    oled_sys::i18n::subst(
        &t(lang, k::TASKS_STATUS_TOTALS),
        &[("procs", &number(t_.procs as u64, nf)), ("threads", &number(t_.threads, nf))],
    )
}

fn ink_of(role: FgRole, cx: &PaintCx) -> Ink {
    let t = cx.tokens();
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

impl Chrome {
    /// The sampler's status changed (T1.4).
    pub fn set_status(&mut self, cx: &mut EventCx, s: Status) {
        if self.status == Some(s) {
            return;
        }
        self.status = Some(s);
        cx.relayout();
    }

    pub fn status(&self) -> Option<Status> {
        self.status
    }

    /// The search's count changed: it stands in the head's count place while a query stands (T5.1).
    pub fn set_count(&mut self, cx: &mut EventCx, count: Option<(usize, usize)>) {
        if self.count == count {
            return;
        }
        self.count = count;
        cx.relayout();
    }

    /// The lists' totals changed (at most every sample): the head's count and the status line say them, and only they
    /// are repainted.
    pub fn set_totals(&mut self, cx: &mut EventCx, totals: Totals) {
        if self.totals == totals {
            return;
        }
        self.totals = totals;
        cx.relayout_nodes();
        cx.damage(self.head.rect());
        cx.damage(self.line.rect);
    }

    /// The order is held (the status line says so).
    pub fn set_held(&mut self, cx: &mut EventCx, held: bool) {
        if self.held != held {
            self.held = held;
            // Only the status line says it: its parts are laid out again and only it is repainted.
            cx.relayout_nodes();
            cx.damage(self.line.rect);
        }
    }

    pub fn totals(&self) -> Totals {
        self.totals
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// The page the bar shows as current.
    pub fn page(&self) -> Page {
        self.page
    }

    pub fn set_page(&mut self, cx: &mut EventCx, page: Page) {
        if self.page != page {
            self.page = page;
            cx.relayout();
        }
    }

    /// True while the bar is collapsed to icons (by the saved choice or by a narrow window).
    pub fn rail_collapsed(&self) -> bool {
        self.collapsed
    }

    /// The Settings entry's plate, for the menu that opens above it.
    pub fn settings_rect(&self) -> RectP {
        self.rail.settings_rect()
    }

    /// The rect of Run new task's button in the head (empty where the head has none).
    pub fn run_button_rect(&self) -> RectP {
        self.head.run_rect()
    }

    /// The head, as laid out.
    pub fn head(&self) -> &Head {
        &self.head
    }

    /// The head, for a page that adds a button at its right end.
    pub fn head_mut(&mut self) -> &mut Head {
        &mut self.head
    }

    /// The node an F6 into the bar lands on, and into the head.
    pub fn rail_node(&self) -> NodeId {
        self.rail.focus_node()
    }

    pub fn head_node(&self) -> NodeId {
        self.head.focus_node()
    }

    fn field(&mut self) -> Option<&mut oled_ui::widgets::TextField> {
        self.head.field()
    }

    /// Whether an IME composition is open in the field.
    pub fn composing(&mut self) -> bool {
        self.field().is_some_and(|f| f.is_composing())
    }

    /// Whether the field holds the keyboard focus.
    pub fn field_focused(&mut self, cx: &EventCx) -> bool {
        let id = self.field().map(|f| f.node_id());
        id.is_some() && cx.focused() == id
    }

    /// The field takes the focus (T5.3); false before the first layout.
    pub fn focus_field(&mut self, cx: &mut EventCx) -> bool {
        self.head.open_search(cx);
        let Some(f) = self.field() else { return false };
        cx.set_focus(f.node_id());
        true
    }

    /// The field takes the focus with its text selected, as Ctrl+F does.
    pub fn select_field(&mut self, cx: &mut EventCx) {
        self.head.open_search(cx);
        let Some(f) = self.field() else { return };
        let text = f.text().to_string();
        f.set_text(cx, &text, true);
        cx.set_focus(f.node_id());
    }

    /// Empties the field.
    pub fn clear_field(&mut self, cx: &mut EventCx) {
        self.head.set_typed("");
        if let Some(f) = self.field() {
            f.set_text(cx, "", false);
        }
        // A narrow head's field closes with its query, unless the keyboard is still in it.
        if !self.field_focused(cx) && self.head.close_search() {
            cx.relayout();
        }
    }

    /// The field takes the focus and gets one more character at the end; its new text.
    pub fn type_into_field(&mut self, cx: &mut EventCx, c: char) -> Option<String> {
        self.head.open_search(cx);
        let mut text = self.head.query().to_string();
        text.push(c);
        let f = self.head.field()?;
        f.set_text(cx, &text, false);
        cx.set_focus(f.node_id());
        self.head.set_typed(&text);
        Some(text)
    }

    /// The text in the search field.
    pub fn query(&self) -> &str {
        self.head.query()
    }

    /// (matching, all) while the count stands in the head.
    pub fn counted(&self) -> Option<(usize, usize)> {
        self.count
    }

    /// Lays the left bar out against the left edge of a window `w` x `h` (physical px); returns its width.
    pub fn layout_rail(
        &mut self,
        cx: &mut LayoutCx,
        (w, h): (i32, i32),
        saved: RailMode,
        chord_of: &dyn Fn(CommandId) -> Option<Chord>,
    ) -> i32 {
        self.collapsed = rail::collapsed(saved == RailMode::Icons, w, |v| cx.px(v));
        let width = rail::width(self.collapsed, |v| cx.px(v));
        self.rail.layout(cx, RectP::wh(0, 0, width, h), self.collapsed, self.page, chord_of);
        width
    }

    /// Lays the page head out in `rect` (its height is the head's own).
    pub fn layout_head(&mut self, cx: &mut LayoutCx, rect: RectP, mode: ViewMode) -> i32 {
        // The Performance page has no head: its pane starts at the top.
        if self.page == Page::Performance {
            return 0;
        }
        let h = cx.px(HEAD_H);
        let lang = cx.lang();
        let count = match self.count {
            Some((n, total)) => count_text(lang, n, total),
            None => totals_count(lang, self.totals),
        };
        let title = t(lang, pages::entry(self.page).name).into_owned();
        self.head.layout(cx, RectP { b: rect.t + h, ..rect }, mode, title, count);
        h
    }

    /// Lays the status line out in `rect` (its height is the line's own); returns it.
    pub fn layout_status(&mut self, cx: &mut LayoutCx, rect: RectP) -> i32 {
        let lang = cx.lang();
        let h = cx.px(STATUS_H);
        let r = RectP { b: rect.t + h, ..rect };
        let paused = matches!(self.status, Some(Status::Paused));
        if self.pause.is_none() || self.lang != lang || self.pause_paused != paused {
            self.lang = lang;
            self.pause_paused = paused;
            let (label, glyph) = if paused {
                (k::TASKS_STATUS_RESUME, Glyph::CmdResume)
            } else {
                (k::TASKS_STATUS_PAUSE, Glyph::CmdPause)
            };
            self.pause = Some(Button::new(STATUS_PAUSE, t(lang, label), ButtonKind::Command).with_glyph(glyph));
        }
        let pad = cx.px(STATUS_PAD);
        let gap = cx.px(PART_GAP);
        let mut right = r.r - pad;
        if let Some(b) = self.pause.as_mut() {
            let (w, bh) = (b.preferred(cx).w, cx.px(PAUSE_H));
            b.layout(cx, RectP::wh(right - w, r.t + (h - bh) / 2, w, bh));
            right -= w + gap;
        }
        let font = cx.font(TypeRole::Caption);
        let (text, fg) = match self.status {
            Some(s) => {
                let (t_, fg) = status_text(lang, s);
                (t_, Some(fg))
            }
            None => (String::new(), None),
        };
        // The Performance page says what its charts show, beside the refresh rate, on the left.
        let (text, fg, graphs) = if self.page == Page::Performance {
            (String::new(), None, Some(format!("{text} \u{b7} {}", t(lang, k::TASKS_PERF_STATUS_WINDOW))))
        } else {
            (text, fg, None)
        };
        let rw = cx.text().width(&text, font).min((right - r.l).max(0));
        self.line.right_rect = RectP { l: right - rw, ..RectP { r: right, ..r } };
        self.line.right = text;
        self.line.right_fg = fg;
        let left = match graphs {
            Some(g) => g,
            None if self.totals.procs > 0 => totals_line(lang, self.totals),
            None => String::new(),
        };
        let mut x = r.l + pad;
        let room = self.line.right_rect.l - gap;
        let lw = cx.text().width(&left, font).min((room - x).max(0));
        self.line.left_rect = RectP { l: x, r: x + lw, ..r };
        self.line.left = left;
        x += lw + gap;
        self.line.held_glyph = RectP::EMPTY;
        self.line.held_rect = RectP::EMPTY;
        self.line.held = String::new();
        if self.held {
            let text = t(lang, k::TASKS_STATUS_HELD).into_owned();
            let (g, ggap) = (cx.px(HELD_GLYPH), cx.px(HELD_GAP));
            let tw = cx.text().width(&text, font);
            // Whole or not at all: a cut sentence reads as another one.
            if x + g + ggap + tw <= room {
                self.line.held_glyph = RectP::wh(x, r.t + (h - g) / 2, g, g);
                self.line.held_rect = RectP { l: x + g + ggap, r: x + g + ggap + tw, ..r };
                self.line.held = text;
            }
        }
        self.line.rect = r;
        let label = [self.line.left.as_str(), self.line.right.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        cx.push(Node::new(NodeId::new(CHROME, STATUS_SLOT), Role::Status, r).label(label.into()));
        h
    }

    pub fn paint_status(&self, cx: &mut PaintCx) {
        let p = &self.line;
        if p.rect.is_empty() {
            return;
        }
        let sep = cx.tokens().color.separator;
        cx.fill(RectP { b: p.rect.t + cx.px(1).max(1), ..p.rect }, 0, sep);
        let c = cx.tokens().color.clone();
        cx.text_in(&p.left, TypeRole::Caption, p.left_rect, Align::Start, Trim::End, c.fg_secondary);
        if !p.held_glyph.is_empty() {
            cx.glyph(p.held_glyph, Glyph::HeldOrder, c.fg_tertiary);
            cx.text_in(&p.held, TypeRole::Caption, p.held_rect, Align::Start, Trim::End, c.fg_tertiary);
        }
        if let Some(fg) = p.right_fg {
            let ink = ink_of(fg, cx);
            cx.text_in(&p.right, TypeRole::Caption, p.right_rect, Align::End, Trim::End, ink);
        }
        if let Some(b) = &self.pause {
            b.paint(cx);
        }
    }

    pub fn paint(&self, cx: &mut PaintCx) {
        self.rail.paint(cx);
        if self.page != Page::Performance {
            self.head.paint(cx);
        }
    }

    /// An event for the bar, the head or the status line's button.
    pub fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<ChromeOut> {
        if let Some(out) = self.rail.event(cx, ev) {
            let id = match out {
                RailOut::Page(p) => pages::entry(p).command?,
                RailOut::Settings => MORE,
                RailOut::Toggle => RAIL_TOGGLE,
            };
            return Some(ChromeOut::Command(id));
        }
        if let Some(out) = self.head.event(cx, ev) {
            return Some(match out {
                HeadOut::Query(q) => ChromeOut::Query(q),
                HeadOut::View(m) => ChromeOut::Command(match m {
                    ViewMode::Grouped => VIEW_GROUPED,
                    ViewMode::Tree => VIEW_TREE,
                    ViewMode::List => VIEW_LIST,
                }),
                HeadOut::ViewMenu(r) => ChromeOut::ViewMenu(r),
                HeadOut::Run => ChromeOut::Command(super::commands::RUN_NEW),
            });
        }
        if let Some(ButtonOut::Clicked) = self.pause.as_mut().and_then(|b| b.event(cx, ev)) {
            return Some(ChromeOut::Command(PAUSE));
        }
        None
    }
}

/// Whether a widget id is one of the frame's: the bar, the head or the status line's button.
pub fn is_frame(id: WidgetId) -> bool {
    let own = [super::head::RUN, super::head::SEARCH_BTN, STATUS_PAUSE];
    [CHROME, SEARCH, RAIL, RAIL_TOGGLE_BUTTON, VIEW_SEG, VIEW_MENU].contains(&id) || own.contains(&id)
}

/// The point a menu opens at under a plate's left edge.
pub fn below(r: RectP) -> PointP {
    PointP { x: r.l, y: r.b }
}

/// PAGE_*, MORE, RAIL_TOGGLE.
pub fn on_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    match id {
        PAGE_PROCESSES | PAGE_PERFORMANCE | PAGE_DETAILS => {
            // A page that is not built has no entry and no chord.
            if let Some(p) = pages::page_of_command(id) {
                s.chrome.set_page(cx, p);
            }
        }
        MORE => more_menu::open(s, cx),
        RAIL_TOGGLE => {
            let to = if s.deps.options.get().rail == RailMode::Icons { RailMode::Names } else { RailMode::Icons };
            more_menu::set_option(s, |o| o.rail = to);
            cx.relayout();
        }
        _ => {}
    }
}

/// Ctrl+Tab and Ctrl+Shift+Tab: the next or previous built page.
pub fn cycle_page(s: &mut TasksScreen, cx: &mut EventCx, back: bool) {
    let to = pages::cycle(&pages::built(), s.chrome.page(), back);
    s.chrome.set_page(cx, to);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_words() {
        assert_eq!(seconds(2000, UiLang::EN), "2");
        assert_eq!(seconds(500, UiLang::EN), "0.5");
        assert_eq!(seconds(500, UiLang::IT), "0,5");
        let (text, fg) = status_text(UiLang::EN, Status::Every { period_ms: 2000 });
        assert_eq!((text.as_str(), fg), ("Refreshing every 2 s", FgRole::Secondary));
        let (text, _) = status_text(UiLang::IT, Status::Every { period_ms: 1000 });
        assert_eq!(text, "Aggiornamento ogni 1 s");
        let (text, _) = status_text(UiLang::EN, Status::EveryIdle { period_ms: 2000 });
        assert_eq!(text, "Refreshing every 2 s \u{b7} idle");
        let (text, fg) = status_text(UiLang::EN, Status::Paused);
        assert_eq!((text.as_str(), fg), ("Paused", FgRole::Attention));
    }

    #[test]
    fn counts_read_in_both_languages() {
        let t_ = Totals { apps: Some(7), procs: 142, threads: 2318 };
        assert_eq!(totals_count(UiLang::IT, t_), "7 app \u{b7} 142 processi");
        assert_eq!(totals_count(UiLang::EN, Totals { apps: None, ..t_ }), "142 processes");
        assert_eq!(totals_line(UiLang::IT, t_), "142 processi \u{b7} 2.318 thread");
        assert_eq!(totals_line(UiLang::EN, t_), "142 processes \u{b7} 2,318 threads");
    }
}
