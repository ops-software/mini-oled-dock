//! The page states over the list (P3-files-app 2.2; FA-WIN, F1a.9; 6.5.10): empty, denied, offline, loading, nothing
//! found and the rest, each a centred block at a third of the list's height: a glyph, a title, a hint and the buttons
//! of the state.

use oled_trust::frame::files::Location;
use oled_ui::model::{FgRole, ListModel};
use oled_ui::node::Text;
use oled_ui::theme::TypeRole;
use oled_ui::widgets::{Button, ButtonKind, ButtonOut, Progress, TextLabel};
use oled_ui::{Event, EventCx, Glyph, LayoutCx, PaintCx, RectP, Reply, Widget, WidgetId};

use crate::keys::Cmd;
use crate::nav::Page;
use crate::tr::{k, t, tf};
use crate::window::{self, FilesScreen};
use crate::{open, tab};

const ID_TEXT: WidgetId = WidgetId(40);
const ID_HINT: WidgetId = WidgetId(41);
const ID_LOADING: WidgetId = WidgetId(45);
const ID_SWEEP: WidgetId = WidgetId(46);
/// The state's two buttons, left to right (tests walk the focus to them).
pub const ID_FIRST: WidgetId = WidgetId(43);
pub const ID_SECOND: WidgetId = WidgetId(44);

/// Logical px.
const GLYPH: i32 = 32;
const BTN_H: i32 = 32;
const GAP: i32 = 8;
const AFTER_GLYPH: i32 = 12;
const AFTER_TITLE: i32 = 4;
const BEFORE_BUTTONS: i32 = 16;
/// The block's centre, as a share of the list's height (percent).
const BLOCK_AT: i32 = 33;
/// The sweep under the header.
const SWEEP_H: i32 = 2;

/// What a button of a state does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    OpenInExplorer,
    Back,
    Retry,
    /// The search (or, with no text, the families) is cleared.
    ClearSearch,
}

/// Which state the last layout built: a change of it needs a new layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Nothing,
    Block,
    Loading,
}

/// A state's glyph, title, hint and buttons.
type Block = (Option<Glyph>, Text, Option<Text>, Vec<(Text, Act, ButtonKind)>);

/// A narrowed list with no row left: the text searched for, and whether families are on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NoMatch {
    query: String,
    families: bool,
}

fn shown_of(p: &Page) -> Shown {
    match p {
        Page::Empty
        | Page::StillLoading
        | Page::TooLong
        | Page::Unsupported
        | Page::Connecting
        | Page::Denied
        | Page::Offline => Shown::Block,
        Page::Busy => Shown::Loading,
        _ => Shown::Nothing,
    }
}

/// The widgets of the page state the last layout built.
pub struct States {
    shown: Shown,
    page: Page,
    no_match: Option<NoMatch>,
    glyph: Option<Glyph>,
    glyph_r: RectP,
    text: TextLabel,
    hint: Option<TextLabel>,
    buttons: Vec<(Button, Act)>,
    sweep: Progress,
    /// The sweep was started (it needs an EventCx to run).
    sweeping: bool,
    sweep_r: RectP,
}

impl std::fmt::Debug for States {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("States")
    }
}

impl Default for States {
    fn default() -> States {
        States::new()
    }
}

impl States {
    pub fn new() -> States {
        States {
            shown: Shown::Nothing,
            page: Page::Home,
            no_match: None,
            glyph: None,
            glyph_r: RectP::EMPTY,
            text: TextLabel::new(ID_TEXT, Text::Borrowed(""), TypeRole::BodyStrong, FgRole::Primary),
            hint: None,
            buttons: Vec::new(),
            sweep: Progress::new(ID_SWEEP).with_value(None, true),
            sweeping: false,
            sweep_r: RectP::EMPTY,
        }
    }

    /// For the tests: the glyph of the state shown, and the label of each of its buttons.
    pub fn glyph(&self) -> Option<Glyph> {
        self.glyph
    }

    /// For the tests: whether a narrowed list with no row shows its state.
    pub fn shows_no_match(&self) -> bool {
        self.no_match.is_some()
    }
}

/// A narrowed list with no row left shows its state once the folder has been read to its end.
fn no_match_of(s: &FilesScreen) -> Option<NoMatch> {
    let t = s.tabs.active();
    if *t.nav.page() != Page::Listing || !t.search.is_on() {
        return None;
    }
    let m = t.table.model();
    (ListModel::len(m) == 0 && m.listing().done())
        .then(|| NoMatch { query: t.search.applied.query.to_string(), families: !t.search.applied.families.is_empty() })
}

/// True when the page or the nothing-found state changed since the last layout, so the state must be laid out
/// again.
pub fn refresh(s: &FilesScreen) -> bool {
    s.states.page != *s.tabs.active().nav.page() || s.states.no_match != no_match_of(s)
}

/// The Home page shows no page state: what a folder left behind goes, and the page it records is Home.
pub fn on_home(s: &mut FilesScreen) {
    let me = &mut s.states;
    me.page = Page::Home;
    me.shown = Shown::Nothing;
    me.no_match = None;
    me.glyph = None;
    me.hint = None;
    me.buttons.clear();
}

/// Starts the loading sweep once (it needs an EventCx), stops it when the state goes.
pub fn drive_sweep(s: &mut FilesScreen, cx: &mut EventCx) {
    let want = s.states.shown == Shown::Loading;
    if want != s.states.sweeping {
        s.states.sweeping = want;
        s.states.sweep.set(cx, None, want);
    }
}

/// The state's widgets in the list's rect.
pub fn layout(s: &mut FilesScreen, cx: &mut LayoutCx, body: RectP) {
    let lang = s.shared.lang.get();
    let page = s.tabs.active().nav.page().clone();
    let no_match = no_match_of(s);
    let top = s.tabs.active().table.viewport().t.max(body.t);
    let path = match s.tabs.active().nav.location() {
        Location::Fs(p) => p.to_string_lossy(),
        _ => String::new(),
    };
    let sc = cx.scale();
    let me = &mut s.states;
    me.page = page.clone();
    me.shown = if no_match.is_some() { Shown::Block } else { shown_of(&page) };
    me.hint = None;
    me.buttons.clear();
    me.glyph = None;
    me.glyph_r = RectP::EMPTY;
    me.sweep_r = RectP::EMPTY;
    // The block's centre is a third of the way down the list.
    let centre = top + (body.b - top) * BLOCK_AT / 100;
    let shown = me.shown;
    match shown {
        Shown::Nothing => {}
        Shown::Loading => {
            let line = sc.px(TypeRole::Body.spec().line);
            me.text = TextLabel::new(ID_LOADING, t(k::FILES_STATE_LOADING, lang), TypeRole::Body, FgRole::Tertiary);
            let w = me.text.preferred(cx).w.min(body.w());
            let x = body.l + (body.w() - w) / 2;
            me.text.layout(cx, RectP { l: x, t: centre - line / 2, r: x + w, b: centre - line / 2 + line });
            me.sweep_r = RectP { l: body.l, t: top, r: body.r, b: top + sc.px(SWEEP_H) };
            me.sweep.layout(cx, me.sweep_r);
        }
        Shown::Block => {
            let (glyph, title, hint, acts): Block = match (&no_match, &page) {
                (Some(m), _) if !m.query.is_empty() => (
                    Some(Glyph::NavSearch),
                    tf(k::FILES_SEARCH_NO_MATCH, lang, &[("query", &m.query)]),
                    None,
                    vec![(t(k::FILES_SEARCH_CLEAR, lang), Act::ClearSearch, ButtonKind::Dialog)],
                ),
                (Some(_), _) => (
                    Some(Glyph::NavSearch),
                    t(k::FILES_FILTER_NO_MATCH, lang),
                    None,
                    vec![(t(k::FILES_FILTER_SHOW_ALL, lang), Act::ClearSearch, ButtonKind::Dialog)],
                ),
                (None, Page::Empty) => (
                    Some(Glyph::LineFolder),
                    t(k::FILES_STATE_EMPTY, lang),
                    Some(t(k::FILES_STATE_EMPTY_HINT, lang)),
                    Vec::new(),
                ),
                (None, Page::Denied) => (
                    Some(Glyph::LineLock),
                    t(k::FILES_STATE_DENIED, lang),
                    None,
                    vec![
                        (t(k::FILES_ACTION_OPEN_EXPLORER, lang), Act::OpenInExplorer, ButtonKind::Dialog),
                        (t(k::FILES_ACTION_BACK, lang), Act::Back, ButtonKind::Dialog),
                    ],
                ),
                (None, Page::Offline) => (
                    Some(Glyph::Disk),
                    t(k::FILES_STATE_OFFLINE, lang),
                    None,
                    vec![(t(k::FILES_STATE_RETRY, lang), Act::Retry, ButtonKind::Primary)],
                ),
                (None, Page::StillLoading) => {
                    (Some(Glyph::Clock), t(k::FILES_STATE_STILL_LOADING, lang), None, Vec::new())
                }
                (None, Page::TooLong) => (Some(Glyph::LineInfo), t(k::FILES_STATE_TOO_LONG, lang), None, Vec::new()),
                (None, Page::Unsupported) => {
                    (Some(Glyph::LineInfo), t(k::FILES_STATE_UNSUPPORTED, lang), None, Vec::new())
                }
                (None, _) => {
                    (Some(Glyph::Globe), tf(k::FILES_STATE_CONNECTING, lang, &[("path", &path)]), None, Vec::new())
                }
            };
            let (g, line, cap) =
                (sc.px(GLYPH), sc.px(TypeRole::BodyStrong.spec().line), sc.px(TypeRole::Caption.spec().line));
            let bh = sc.px(BTN_H);
            let mut height = line;
            if glyph.is_some() {
                height += g + sc.px(AFTER_GLYPH);
            }
            if hint.is_some() {
                height += sc.px(AFTER_TITLE) + cap;
            }
            if !acts.is_empty() {
                height += sc.px(BEFORE_BUTTONS) + bh;
            }
            let mut y = (centre - height / 2).max(body.t + sc.px(8));
            let mid = body.l + body.w() / 2;
            if let Some(gl) = glyph {
                me.glyph = Some(gl);
                me.glyph_r = RectP::wh(mid - g / 2, y, g, g);
                y += g + sc.px(AFTER_GLYPH);
            }
            me.text = TextLabel::new(ID_TEXT, title, TypeRole::BodyStrong, FgRole::Primary);
            let w = me.text.preferred(cx).w.min(body.w());
            me.text.layout(cx, RectP { l: mid - w / 2, t: y, r: mid - w / 2 + w, b: y + line });
            y += line;
            if let Some(h) = hint {
                y += sc.px(AFTER_TITLE);
                let mut label = TextLabel::new(ID_HINT, h, TypeRole::Caption, FgRole::Secondary);
                let hw = label.preferred(cx).w.min(body.w());
                label.layout(cx, RectP { l: mid - hw / 2, t: y, r: mid - hw / 2 + hw, b: y + cap });
                me.hint = Some(label);
                y += cap;
            }
            if !acts.is_empty() {
                y += sc.px(BEFORE_BUTTONS);
                let mut built: Vec<(Button, Act, i32)> = Vec::new();
                for (i, (label, act, kind)) in acts.into_iter().enumerate() {
                    let id = if i == 0 { ID_FIRST } else { ID_SECOND };
                    let mut b = Button::new(id, label, kind);
                    let w = b.preferred(cx).w;
                    built.push((b, act, w));
                }
                let total: i32 = built.iter().map(|b| b.2).sum::<i32>() + sc.px(GAP) * (built.len() as i32 - 1);
                let mut x = mid - total / 2;
                for (mut b, act, w) in built {
                    b.layout(cx, RectP { l: x, t: y, r: x + w, b: y + bh });
                    x += w + sc.px(GAP);
                    me.buttons.push((b, act));
                }
            }
        }
    }
    me.no_match = no_match;
}

/// The state over the (empty) list.
pub fn paint_state(s: &FilesScreen, page: &Page, r: RectP, cx: &mut PaintCx) {
    let _ = (page, r);
    let me = &s.states;
    match me.shown {
        Shown::Nothing => {}
        Shown::Loading => {
            me.sweep.paint(cx);
            me.text.paint(cx);
        }
        Shown::Block => {
            if let Some(g) = me.glyph {
                let ink = cx.tokens().color.fg_tertiary;
                cx.glyph(me.glyph_r, g, ink);
            }
            me.text.paint(cx);
            if let Some(h) = &me.hint {
                h.paint(cx);
            }
            for (b, _) in &me.buttons {
                b.paint(cx);
            }
        }
    }
}

/// The state's buttons: Retry navigates again, Back goes back, Open in File Explorer hands the folder off, Clear
/// takes the search (or the families) away.
pub fn state_event(s: &mut FilesScreen, cx: &mut EventCx, ev: &Event) -> Option<Reply> {
    let mut hit = None;
    for (b, act) in s.states.buttons.iter_mut() {
        if let Some(ButtonOut::Clicked) = b.event(cx, ev) {
            hit = Some(*act);
            break;
        }
    }
    Some(match hit? {
        Act::Retry => window::cmd(s, cx, Cmd::Refresh),
        Act::Back => window::cmd(s, cx, Cmd::Back),
        Act::OpenInExplorer => open::hand_off_current(s, cx),
        Act::ClearSearch => {
            if s.tabs.active().search.text.is_empty() {
                tab::show_all_families(s, cx);
            } else {
                tab::clear_search(s, cx);
            }
            Reply::Relayout
        }
    })
}
