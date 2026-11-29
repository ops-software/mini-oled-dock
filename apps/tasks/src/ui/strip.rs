//! The resource strip of Processes: the verdict, four resource cells with their sparklines (Full), or one row (Line), or
//! nothing (Closed). The samples come from the screen after every frame; the cells are click targets once Performance
//! is built; the close button shows while the pointer is over the strip or the focus is in it.

use oled_sysmon::fmt::{self, NumFmt, Unit};
use oled_sysmon::ring::Ring;
use oled_sysmon::ProcKey;
use oled_trust::frame::tasks::Select;
use oled_ui::model::Align;
use oled_ui::text::{TextEngine, Trim};
use oled_ui::tokens::{RES_CPU, RES_DISK, RES_MEM, RES_NET};
use oled_ui::widgets::icon_button::IconSize;
use oled_ui::widgets::{ButtonOut, ChartStyle, IconButton, LineChart, LineScale, LineSeries, TextLink};
use oled_ui::{
    A11yAction, Actions, Event, EventCx, Focusable, Glyph, Ink, Key, LayoutCx, MouseButton, Node, NodeFlags, NodeId,
    PaintCx, RectP, Role, Scale, TypeRole, UiLang, Widget, WidgetId,
};

use super::commands::{PAGE_PERFORMANCE, STRIP_OFF};
use super::keys::chord_label;
use super::list;
use super::pages;
use super::rows::{group_key, proc_key};
use super::screen::TasksScreen;
use super::view::View;
use crate::app::options::StripMode;
use crate::engine::need::{Strip as Cell, StripCells};
use crate::model::group::{AppKey, Group, IdentityId};
use crate::model::history::SysHistory;
use crate::model::verdict::{self, Averager, Busiest, HungApp, StripVerdict};
use crate::model::view::{ColumnId, Page, ViewMode};
use crate::strings::{k, t};

/// The widget ids: the cells' nodes, the verdict's link, the close button and the four sparklines.
pub const STRIP: WidgetId = WidgetId(2);
pub const LINK: WidgetId = WidgetId(0x31);
pub const CLOSE: WidgetId = WidgetId(0x32);
const SPARKS: [WidgetId; 4] = [WidgetId(0x33), WidgetId(0x34), WidgetId(0x35), WidgetId(0x36)];

/// Heights of the two shown modes and the client height from which Automatic shows the Full one, logical px.
pub const FULL_H: i32 = 76;
pub const LINE_H: i32 = 32;
pub const FULL_FROM_CLIENT_H: i32 = 640;

const PAD_L: i32 = 20;
const PAD_R: i32 = 16;
const PAD_T: i32 = 6;
const PAD_B: i32 = 10;
const VERDICT_W: i32 = 236;
const DOT: i32 = 7;
const DOT_GAP: i32 = 8;
const INDENT: i32 = DOT + DOT_GAP;
const CELL_PAD: (i32, i32, i32) = (4, 12, 14);
const HEAD_H: i32 = 16;
const SPARK_H: i32 = 28;
const SPARK_MAX_W: i32 = 120;
const SPARK_MIN_W: i32 = 24;
const GLYPH: i32 = 12;
const CLOSE_INSET: i32 = 8;
const CLOSE_SIDE: i32 = 24;
const PLATE_RADIUS: i32 = 7;
const SQUARE: i32 = 7;
const SQUARE_GAP: i32 = 6;
/// The narrowest the verdict gets in Full, and the width under which the line's verdict keeps only its dot.
const VERDICT_MIN_W: i32 = 160;
const VERDICT_HIDE_BELOW: i32 = 80;
/// A line cell: room before its square and after its text.
const CELL_LEAD: i32 = 6;
const CELL_AFTER: i32 = 16;
const DASH: &str = "\u{2014}";

/// How the strip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Full,
    Line,
    Closed,
}

/// The mode for the option and the client height (logical px).
pub fn mode_of(opt: StripMode, client_h: i32) -> Mode {
    match opt {
        StripMode::Off => Mode::Closed,
        StripMode::Line => Mode::Line,
        StripMode::Auto if client_h >= FULL_FROM_CLIENT_H => Mode::Full,
        StripMode::Auto => Mode::Line,
    }
}

/// The height a mode takes, logical px.
pub fn height_of(m: Mode) -> i32 {
    match m {
        Mode::Full => FULL_H,
        Mode::Line => LINE_H,
        Mode::Closed => 0,
    }
}

/// The system readings a mode needs: Full shows the speed of the processor, both shown modes the disks, the adapters
/// and the memory; Closed none.
pub fn cells_of(m: Mode) -> StripCells {
    match m {
        Mode::Full => StripCells::NONE.with(Cell::Cpu).with(Cell::Memory).with(Cell::Disk).with(Cell::Network),
        Mode::Line => StripCells::NONE.with(Cell::Memory).with(Cell::Disk).with(Cell::Network),
        Mode::Closed => StripCells::NONE,
    }
}

/// What the strip tells the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripOut {
    /// A resource cell was chosen: 0 CPU, 1 Memory, 2 Disk, 3 Network.
    Open(usize),
    /// The verdict's link.
    Link,
    /// The close button.
    Close,
}

/// What the verdict's link does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkAct {
    None,
    /// Select the row of this process (or its app).
    Row(u32),
    /// Sort by memory, highest first.
    SortMemory,
}

/// The verdict as shown.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    dot: bool,
    line1: String,
    line2: String,
    link: String,
    act: Option<LinkAct>,
}

/// One resource cell as shown.
#[derive(Clone, Debug, Default, PartialEq)]
struct CellData {
    ready: bool,
    figure: String,
    unit: String,
    detail: String,
    values: Vec<f32>,
}

impl CellData {
    /// The value as a single text: "34 %", "↓ 12,4 Mbit/s".
    fn value(&self) -> String {
        if !self.ready {
            DASH.to_string()
        } else if self.unit.is_empty() {
            self.figure.clone()
        } else {
            format!("{} {}", self.figure, self.unit)
        }
    }
}

/// A whole number of percent as text.
pub(super) fn pct_text(v: f32) -> String {
    format!("{}", v.round().clamp(0.0, 999.0) as i64)
}

/// Three significant digits of x: two decimals below 10, one below 100, none from 100.
pub(super) fn three(x: f64, nf: NumFmt) -> String {
    let mut dec: usize = if x >= 100.0 {
        0
    } else if x >= 10.0 {
        1
    } else {
        2
    };
    let mut s = format!("{x:.dec$}");
    // 9.996 rounds to "10.00": one decimal less, as the kit's number format does.
    while dec > 0 && s.chars().filter(char::is_ascii_digit).count() > 3 {
        dec -= 1;
        s = format!("{x:.dec$}");
    }
    if nf.decimal != b'.' {
        s = s.replace('.', &char::from(nf.decimal).to_string());
    }
    s
}

/// "3,42 GHz" without the unit: the clock in GHz with two decimals.
pub(super) fn ghz_text(mhz: f32, nf: NumFmt) -> String {
    let s = format!("{:.2}", mhz / 1000.0);
    if nf.decimal == b'.' {
        s
    } else {
        s.replace('.', &char::from(nf.decimal).to_string())
    }
}

/// Bits per second from bytes per second, as the number and its unit: "12,4" "Mbit/s".
pub(super) fn bits_text(bytes_per_s: f64, nf: NumFmt) -> (String, &'static str) {
    let bits = (bytes_per_s * 8.0).max(0.0);
    if bits < 1.0 {
        return ("0".to_string(), "Kbit/s");
    }
    let mut c = fmt::Cell::EMPTY;
    fmt::bits(bits as u64, nf, &mut c);
    let unit = match c.unit() {
        Unit::Kbps => "Kbit/s",
        Unit::Mbps => "Mbit/s",
        Unit::Gbps => "Gbit/s",
        _ => "bit/s",
    };
    (c.text().to_string(), unit)
}

/// Bytes per second as "48 MB/s"; zero is "0 KB/s".
pub(super) fn rate_text(bytes_per_s: f64, nf: NumFmt) -> String {
    let mut c = fmt::Cell::EMPTY;
    fmt::rate(bytes_per_s.max(0.0) as u64, nf, &mut c);
    if c.is_empty() {
        "0 KB/s".to_string()
    } else {
        format!("{} {}", c.text(), c.unit().as_str())
    }
}

/// "18,6 of 31,8 GB": the used and the total memory in the total's unit.
pub(super) fn memory_text(lang: UiLang, nf: NumFmt, used: u64, total: u64) -> String {
    let mut c = fmt::Cell::EMPTY;
    fmt::bytes(total, nf, &mut c);
    let unit = c.unit();
    let div = match unit {
        Unit::KB => 1024.0,
        Unit::MB => 1024.0 * 1024.0,
        Unit::GB => 1024.0 * 1024.0 * 1024.0,
        Unit::TB => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    let used_s = three(used as f64 / div, nf);
    oled_sys::i18n::subst(
        &t(lang, k::TASKS_STRIP_MEMORY_OF),
        &[("used", used_s.as_str()), ("total", c.text()), ("unit", unit.as_str())],
    )
}

/// The samples of a ring, oldest first.
pub(super) fn values_of(r: &Ring) -> Vec<f32> {
    (0..r.len()).rev().filter_map(|b| r.get(b)).collect()
}

/// A process's place in the averages and in the list of first sights.
fn proc_id(k: ProcKey) -> u64 {
    k.created.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(k.pid)
}

/// One app (or, outside Grouped, one process) with its CPU share of this frame.
struct Act {
    id: u64,
    name: String,
    pid: u32,
    cpu: f32,
}

/// The name an app shows in the list: its group's head when it has a group row, else the process's own.
fn app_name(v: &View, g: Option<&Group>, pk: ProcKey) -> String {
    if let Some(g) = g.filter(|g| !(matches!(g.key, AppKey::Single(_)) && g.members.len() == 1)) {
        let head = v.decor_head(group_key(g.key));
        if !head.is_empty() {
            return head;
        }
    }
    v.shown_name(proc_key(pk), pk)
}

/// One app (or, outside Grouped, one process) with what `usage` summed for it.
pub(super) struct Usage {
    /// The first member: its image tells the program's icon.
    pub key: ProcKey,
    /// The app's identity when the grouped list has one for it.
    pub identity: Option<IdentityId>,
    pub name: String,
    pub value: f64,
}

/// The apps of the frame (or, outside Grouped, the processes) with `of` summed over their members. The names are the
/// ones the list is writing in this pass, or, with `names`, the ones the book gives (for a caller outside the pass).
pub(super) fn usage(
    v: &View,
    grouped: &super::grouped::GroupedState,
    names: Option<&crate::app::resolver::NameBook>,
    of: &dyn Fn(ProcKey) -> f64,
) -> Vec<Usage> {
    let mut rows = Vec::new();
    let procs = &v.frame().procs;
    let own_name = |names: &crate::app::resolver::NameBook, k: ProcKey| {
        let index = procs.index_of(k)?;
        let p = procs.find(k)?;
        Some(list::named_decor(v, names, index, p, &[]).head)
    };
    if v.mode() == ViewMode::Grouped {
        for g in &grouped.grouping().groups {
            let Some(first) = g.members.first().copied() else { continue };
            if g.members.iter().any(|m| m.pid == 0) {
                continue;
            }
            let identity = match g.key {
                AppKey::App(id) => Some(id),
                _ => None,
            };
            let value = g.members.iter().map(|m| of(*m)).sum();
            let name = match names {
                None => app_name(v, Some(g), first),
                Some(n) if matches!(g.key, AppKey::Single(_)) && g.members.len() == 1 => {
                    own_name(n, first).unwrap_or_default()
                }
                Some(n) => super::grouped::group_head(v, n, procs, g),
            };
            rows.push(Usage { key: first, identity, name, value });
        }
    } else {
        for p in &v.procs().rows {
            if p.key.pid == 0 {
                continue;
            }
            let name = match names {
                None => v.shown_name(proc_key(p.key), p.key),
                Some(n) => own_name(n, p.key).unwrap_or_default(),
            };
            rows.push(Usage { key: p.key, identity: None, name, value: of(p.key) });
        }
    }
    rows
}

/// The apps of the frame with their instant CPU, and the apps that do not respond (first process of each).
fn activity(v: &View, grouped: &super::grouped::GroupedState) -> (Vec<Act>, Vec<(ProcKey, String)>) {
    let cpu_of = |k: ProcKey| v.rates().get(k).filter(|r| r.primed).map_or(0.0, |r| r.cpu_raw);
    let rows = usage(v, grouped, None, &|k| f64::from(cpu_of(k)))
        .into_iter()
        .map(|u| Act { id: proc_id(u.key), name: u.name, pid: u.key.pid, cpu: u.value as f32 })
        .collect();
    let group_of = |pk: ProcKey| {
        let i = v.procs().index_of(pk)?;
        let gi = *grouped.grouping().member_of.get(i)? as usize;
        grouped.grouping().groups.get(gi)
    };
    let in_groups = v.mode() == ViewMode::Grouped;
    let hung = list::hung_owners(v)
        .into_iter()
        .map(|k| (k, app_name(v, if in_groups { group_of(k) } else { None }, k)))
        .collect();
    (rows, hung)
}

pub struct Strip {
    hist: SysHistory,
    last_seq: u64,
    mode: Mode,
    /// The client height of the last layout, logical px (0 before the first layout).
    client_h: i32,
    /// Something outside a frame changed what is shown (the mode, the language): the next sync builds again.
    dirty: bool,
    built_lang: Option<UiLang>,
    nf: NumFmt,
    rect: RectP,
    verdict_rect: RectP,
    link_rect: RectP,
    cell_rects: [RectP; 4],
    /// How the last layout drew the strip: the mode asked for, or the line where Full had no room.
    drawn: Mode,
    /// The line's cells show their label word (they drop it where the four do not fit with it).
    labels_shown: bool,
    /// The verdict's text has room (below 80 px only its attention dot is left).
    verdict_text: bool,
    /// The place of each cell's value text, and the width it measured (physical px): the value is never cut.
    text_rects: [RectP; 4],
    text_w: [i32; 4],
    /// What a line cell draws: its label word and value, or the value alone.
    line_text: [String; 4],
    /// Where the hue square of each line cell sits.
    squares: [i32; 4],
    inner: [RectP; 4],
    spark_rects: [RectP; 4],
    labels: [String; 4],
    cells: [CellData; 4],
    shown: Shown,
    /// What the verdict was made of at the last sample: a later build (another mode or language) says it again.
    verdict: StripVerdict,
    /// Widths of the figure, the unit, the label and the detail of every cell (physical px).
    fig_w: [i32; 4],
    unit_w: [i32; 4],
    label_w: [i32; 4],
    detail_w: [i32; 4],
    clickable: bool,
    /// A scene's cells are click targets whether Performance is built or not.
    force_open: bool,
    hover: bool,
    close_on: bool,
    cur: usize,
    link: TextLink,
    close: Option<IconButton>,
    charts: Vec<LineChart>,
    /// The adapters that are connected, from the last read that had a list.
    nics: Vec<u64>,
    wifi: bool,
    since: Vec<(u64, u64)>,
    avg: Averager,
}

impl Default for Strip {
    fn default() -> Strip {
        Strip::new()
    }
}

/// The hue of a cell.
fn hue(i: usize) -> (u32, u32, u32) {
    [RES_CPU, RES_MEM, RES_DISK, RES_NET][i.min(3)]
}

fn glyph_of(i: usize, wifi: bool) -> Glyph {
    match i {
        0 => Glyph::ResCpu,
        1 => Glyph::ResMemory,
        2 => Glyph::ResDisk,
        _ if wifi => Glyph::ResWifi,
        _ => Glyph::ResEthernet,
    }
}

impl Strip {
    pub fn new() -> Strip {
        let charts = (0..4)
            .map(|i| {
                let scale = if i == 3 { LineScale::Rate { floor: 125_000.0 } } else { LineScale::Percent };
                LineChart::new(SPARKS[i], "".into(), ChartStyle::Spark, scale)
            })
            .collect();
        Strip {
            hist: SysHistory::default(),
            last_seq: 0,
            mode: Mode::Full,
            client_h: 0,
            dirty: true,
            built_lang: None,
            nf: NumFmt::EN,
            rect: RectP::EMPTY,
            verdict_rect: RectP::EMPTY,
            link_rect: RectP::EMPTY,
            cell_rects: [RectP::EMPTY; 4],
            drawn: Mode::Full,
            labels_shown: true,
            verdict_text: true,
            text_rects: [RectP::EMPTY; 4],
            text_w: [0; 4],
            line_text: Default::default(),
            squares: [0; 4],
            inner: [RectP::EMPTY; 4],
            spark_rects: [RectP::EMPTY; 4],
            labels: Default::default(),
            cells: Default::default(),
            shown: Shown::default(),
            verdict: StripVerdict::Calm(None),
            fig_w: [0; 4],
            unit_w: [0; 4],
            label_w: [0; 4],
            detail_w: [0; 4],
            clickable: false,
            force_open: false,
            hover: false,
            close_on: false,
            cur: 0,
            link: TextLink::new(LINK, "".into()),
            close: None,
            charts,
            nics: Vec::new(),
            wifi: false,
            since: Vec::new(),
            avg: Averager::new(verdict::BUSIEST_WINDOW_MS),
        }
    }

    /// The mode the option and the height ask for.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// How the last layout drew the strip: Full falls back to the line where its cells have no room.
    pub fn drawn(&self) -> Mode {
        self.drawn
    }

    /// Whether the line's cells carry their label word.
    pub fn labels_shown(&self) -> bool {
        self.labels_shown
    }

    /// Whether the verdict's text shows (under 80 px of room only its attention dot is left).
    pub fn verdict_text_shown(&self) -> bool {
        self.verdict_text
    }

    /// The verdict's rect in the last layout.
    pub fn verdict_rect(&self) -> RectP {
        self.verdict_rect
    }

    /// What cell i draws as its value, where, and the width that text measured: a value is never cut.
    pub fn cell_drawn(&self, i: usize) -> (String, RectP, i32) {
        let text = if self.drawn == Mode::Full { self.cells[i].value() } else { self.line_text[i].clone() };
        (text, self.text_rects[i], self.text_w[i])
    }

    /// The samples behind the cells.
    pub fn history(&self) -> &SysHistory {
        &self.hist
    }

    /// The strip's rect in the last layout (empty while closed).
    pub fn rect(&self) -> RectP {
        self.rect
    }

    /// The close button shows.
    pub fn close_visible(&self) -> bool {
        self.close_on
    }

    /// Makes the cells click targets whatever the page registry says (the scenes show the hover and the focus).
    pub fn set_cells_open_fixture(&mut self, on: bool) {
        self.force_open = on;
    }

    /// The cells are click targets.
    pub fn clickable(&self) -> bool {
        self.clickable
    }

    /// The verdict's first and second line and its link, as shown now.
    pub fn verdict_lines(&self) -> (&str, &str, &str) {
        (&self.shown.line1, &self.shown.line2, &self.shown.link)
    }

    /// What the verdict's link does now.
    pub fn link_act(&self) -> Option<LinkAct> {
        self.shown.act
    }

    /// The text of cell i: "34 %", "↓ 12,4 Mbit/s", or the dash.
    pub fn cell_value(&self, i: usize) -> String {
        self.cells.get(i).map(CellData::value).unwrap_or_default()
    }

    /// The detail text of cell i (right of its label).
    pub fn cell_detail(&self, i: usize) -> &str {
        self.cells.get(i).map_or("", |c| c.detail.as_str())
    }

    /// The samples of cell i's sparkline, oldest first.
    pub fn cell_values(&self, i: usize) -> &[f32] {
        self.cells.get(i).map_or(&[], |c| c.values.as_slice())
    }

    /// The verdict's link rect in the last layout (the text may be shorter than the rect).
    pub fn link_rect(&self) -> RectP {
        self.link_rect
    }

    /// The rect of cell i in the last layout.
    pub fn cell_rect(&self, i: usize) -> RectP {
        self.cell_rects.get(i).copied().unwrap_or(RectP::EMPTY)
    }

    /// The node an F6 into the strip lands on: the verdict's link, else the current cell; None when nothing in the
    /// strip takes the focus.
    pub fn focus_node(&self) -> Option<NodeId> {
        if self.mode == Mode::Closed {
            return None;
        }
        if self.mode == Mode::Full && !self.shown.link.is_empty() {
            return Some(NodeId::new(LINK, 0));
        }
        self.clickable.then(|| NodeId::new(STRIP, 1 + self.cur as u32))
    }

    /// The nodes of the strip that take the focus (the cells and the link and the close button).
    pub fn owns(owner: WidgetId) -> bool {
        owner == STRIP || owner == LINK || owner == CLOSE
    }

    fn cell_node(&self, i: usize) -> NodeId {
        NodeId::new(STRIP, 1 + i as u32)
    }

    fn cell_of(&self, n: NodeId) -> Option<usize> {
        let i = (n.slot() as usize).checked_sub(1)?;
        (n.owner() == STRIP && i < 4).then_some(i)
    }

    fn measure(&mut self, eng: &mut dyn TextEngine, scale: Scale, ts: f32) {
        let fig = eng.font(TypeRole::Figure, None, scale, ts);
        let cap = eng.font(TypeRole::Caption, None, scale, ts);
        for i in 0..4 {
            self.fig_w[i] =
                if self.cells[i].ready { eng.width(&self.cells[i].figure, fig) } else { eng.width(DASH, fig) };
            self.unit_w[i] = if self.cells[i].ready { eng.width(&self.cells[i].unit, cap) } else { 0 };
            self.label_w[i] = eng.width(&self.labels[i], cap);
            self.detail_w[i] = eng.width(&self.cells[i].detail, cap);
        }
    }

    fn names(&mut self, lang: UiLang) {
        if self.built_lang == Some(lang) {
            return;
        }
        self.built_lang = Some(lang);
        let keys = [k::TASKS_STRIP_CPU, k::TASKS_STRIP_MEMORY, k::TASKS_STRIP_DISK, k::TASKS_STRIP_NETWORK];
        for (l, key) in self.labels.iter_mut().zip(keys) {
            *l = t(lang, key).into_owned();
        }
        self.close = None;
        self.dirty = true;
    }

    /// The tooltip of cell i: what it opens and the chord.
    pub fn cell_tip(&self, lang: UiLang, i: usize) -> String {
        let mut tip = oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_OPEN_TIP), &[("name", self.labels[i].as_str())]);
        tip.push_str("  ");
        tip.push_str(&chord_label("Ctrl+2", lang));
        tip
    }

    /// The description of cell i: its tooltip, led by the label and the value where the line draws the value alone.
    pub fn cell_description(&self, lang: UiLang, i: usize) -> String {
        let tip = self.cell_tip(lang, i);
        if self.drawn != Mode::Line || self.labels_shown {
            return tip;
        }
        // A dash, not the kit's middle dot: a tooltip reads what follows the dot as its shortcut.
        format!("{} {} \u{2014} {tip}", self.labels[i], self.cells[i].value())
    }

    fn cell_name(&self, lang: UiLang, i: usize) -> String {
        let c = &self.cells[i];
        let (name, value) = (self.labels[i].as_str(), c.value());
        if c.detail.is_empty() || !c.ready {
            oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_A11Y_CELL), &[("name", name), ("value", value.as_str())])
        } else {
            let args = [("name", name), ("value", value.as_str()), ("detail", c.detail.as_str())];
            oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_A11Y_CELL_DETAIL), &args)
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.dirty = true;
        }
    }

    /// Lays the strip out in rect; returns the height it took.
    fn layout_in(&mut self, cx: &mut LayoutCx, rect: RectP, mode: Mode, clickable: bool) -> i32 {
        let lang = cx.lang();
        self.client_h = cx.scale().logical(rect.b);
        self.clickable = clickable;
        if mode == Mode::Closed || cx.px(height_of(mode)) == 0 {
            self.rect = RectP::EMPTY;
            self.verdict_rect = RectP::EMPTY;
            self.cell_rects = [RectP::EMPTY; 4];
            self.spark_rects = [RectP::EMPTY; 4];
            self.text_rects = [RectP::EMPTY; 4];
            self.drawn = Mode::Closed;
            return 0;
        }
        let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
        self.measure(cx.text(), scale, ts);
        let (l, r) = (rect.l + cx.px(PAD_L), rect.r - cx.px(PAD_R));
        // Full needs room for every label and figure whole; where it has none, the strip lays out as the line.
        let plan = if mode == Mode::Full { self.plan_full(cx.scale(), r - l) } else { None };
        let mode = if mode == Mode::Full && plan.is_none() { Mode::Line } else { mode };
        self.drawn = mode;
        let h = cx.px(height_of(mode));
        let rect = RectP { b: rect.t + h, ..rect };
        self.rect = rect;
        let full = mode == Mode::Full;
        let (top, bot) =
            if full { (rect.t + cx.px(PAD_T), rect.b - cx.px(PAD_B)) } else { (rect.t + cx.px(2), rect.b - cx.px(2)) };
        self.verdict_text = true;
        self.spark_rects = [RectP::EMPTY; 4];
        self.text_rects = [RectP::EMPTY; 4];
        if let (true, Some((vw, widths))) = (full, plan) {
            self.verdict_rect = RectP { l, t: top, r: (l + vw - cx.px(PAD_R)).min(r), b: bot };
            let mut cl = (l + vw).min(r);
            for (i, w) in widths.iter().enumerate() {
                let cr = if i == 3 { r } else { (cl + w).min(r) };
                self.cell_rects[i] = RectP { l: cl, t: top, r: cr, b: bot };
                let inner = RectP {
                    l: cl + cx.px(1) + cx.px(CELL_PAD.2),
                    t: top + cx.px(CELL_PAD.0),
                    r: cr - cx.px(CELL_PAD.1),
                    b: bot,
                };
                self.inner[i] = inner;
                let room = inner.w() - self.fig_w[i] - cx.px(3) - self.unit_w[i];
                let sw = cx.px(SPARK_MAX_W).min(room - cx.px(8));
                if sw >= cx.px(SPARK_MIN_W) {
                    let sr = RectP { l: inner.r - sw, t: inner.b - cx.px(SPARK_H), r: inner.r, b: inner.b };
                    self.spark_rects[i] = sr;
                    self.charts[i].layout(cx, sr);
                }
                let value_w = self.fig_w[i] + if self.unit_w[i] > 0 { cx.px(3) + self.unit_w[i] } else { 0 };
                self.text_rects[i] = RectP { l: inner.l, t: inner.b - cx.px(24), r: inner.l + value_w, b: inner.b };
                self.text_w[i] = value_w;
                cl = cr;
            }
        } else {
            self.layout_line(cx, l, r, top, bot);
        }
        // The nodes, in reading order: the link, the cells, the close button.
        if full && !self.shown.link.is_empty() {
            let lines = cx.px(18) + cx.px(3) + cx.px(16) + cx.px(3) + cx.px(16);
            let y = self.verdict_rect.t + (self.verdict_rect.h() - lines).max(0) / 2;
            let indent = if self.shown.dot { cx.px(INDENT) } else { 0 };
            let y3 = y + cx.px(18) + cx.px(3) + cx.px(16) + cx.px(3);
            self.link.set_label(self.shown.link.clone().into());
            self.link_rect = RectP { l: l + indent, t: y3, r: self.verdict_rect.r, b: y3 + cx.px(16) };
            self.link.layout(cx, self.link_rect);
        } else {
            self.link_rect = RectP::EMPTY;
        }
        self.cur = self.cur.min(3);
        for i in 0..4 {
            let plate = self.plate(cx.px(2), i);
            let name = self.cell_name(lang, i);
            let tip = self.cell_description(lang, i);
            let node = if clickable {
                Node::new(self.cell_node(i), Role::Button, plate)
                    .flags(NodeFlags::HOVER_FADE)
                    .focus(if i == self.cur { Focusable::Tab } else { Focusable::Roving })
                    .label(name.into())
                    .description(tip.into())
                    .actions(Actions::CLICK | Actions::FOCUS)
            } else {
                Node::new(self.cell_node(i), Role::Label, plate).label(name.into())
            };
            cx.push(node);
        }
        if self.close_on {
            let side = cx.px(CLOSE_SIDE);
            let at = RectP::wh(rect.r - cx.px(CLOSE_INSET) - side, rect.t + cx.px(CLOSE_INSET), side, side);
            let tip = t(lang, k::TASKS_STRIP_CLOSE_TIP).into_owned();
            let b = self.close.get_or_insert_with(|| {
                let mut b = IconButton::new(CLOSE, Glyph::Close, tip.into());
                b.set_size(IconSize::Small);
                b
            });
            b.layout(cx, at);
        }
        h
    }

    /// What Full needs: the verdict's width and the cells' widths, or None where a label or a figure would be cut.
    fn plan_full(&self, s: Scale, avail: i32) -> Option<(i32, [i32; 4])> {
        let mut need = [0; 4];
        for (i, n) in need.iter_mut().enumerate() {
            let label = s.px(GLYPH) + s.px(7) + self.label_w[i];
            // The close button takes the right end of the last cell while it shows.
            let label = if i == 3 { label + s.px(CLOSE_SIDE + CLOSE_INSET) - s.px(CELL_PAD.1) } else { label };
            let body = self.fig_w[i] + if self.unit_w[i] > 0 { s.px(3) + self.unit_w[i] } else { 0 };
            *n = s.px(1) + s.px(CELL_PAD.2) + label.max(body) + s.px(CELL_PAD.1);
        }
        let (sum, widest) = (need.iter().sum::<i32>(), need.iter().copied().max().unwrap_or(0));
        let (verdict_min, verdict_max) = (s.px(VERDICT_MIN_W), s.px(VERDICT_W));
        if sum > avail - verdict_min {
            return None;
        }
        let vw = (avail - 4 * widest).clamp(verdict_min, verdict_max);
        let room = avail - vw;
        let widths = if 4 * widest <= room { [room / 4; 4] } else { need.map(|n| n + (room - sum) / 4) };
        Some((vw, widths))
    }

    /// How the next layout draws the strip where it stands, with the figures measured now: the mode asked for, or the
    /// line where Full has no room for them.
    fn drawn_next(&self, s: Scale) -> Mode {
        let avail = (self.rect.r - s.px(PAD_R)) - (self.rect.l + s.px(PAD_L));
        if self.mode == Mode::Full && self.plan_full(s, avail).is_none() {
            Mode::Line
        } else {
            self.mode
        }
    }

    /// The line: each cell as wide as its content, flush right; the verdict takes what is left.
    fn layout_line(&mut self, cx: &mut LayoutCx, l: i32, r: i32, top: i32, bot: i32) {
        let body = cx.font(TypeRole::Body);
        let (lead, sq, gap, after) = (cx.px(CELL_LEAD), cx.px(SQUARE), cx.px(SQUARE_GAP), cx.px(CELL_AFTER));
        let values: Vec<String> = self.cells.iter().map(CellData::value).collect();
        let with_label: Vec<String> = (0..4).map(|i| format!("{} {}", self.labels[i], values[i])).collect();
        let width_of = |cx: &mut LayoutCx, texts: &[String]| -> [i32; 4] {
            let mut w = [0; 4];
            for (i, t) in texts.iter().enumerate() {
                w[i] = cx.text().width(t, body);
            }
            w
        };
        let full_w = width_of(cx, &with_label);
        let total = |tw: &[i32; 4]| -> i32 { tw.iter().map(|w| lead + sq + gap + w + after).sum() };
        self.labels_shown = total(&full_w) <= r - l;
        let (texts, tw) = if self.labels_shown {
            (with_label, full_w)
        } else {
            let tw = width_of(cx, &values);
            (values, tw)
        };
        let cells_l = (r - total(&tw)).max(l);
        let verdict_r = (cells_l - cx.px(8)).max(l);
        self.verdict_rect = RectP { l, t: top, r: verdict_r, b: bot };
        self.verdict_text = self.verdict_rect.w() >= cx.px(VERDICT_HIDE_BELOW);
        let line = cx.px(18);
        let y = top + (bot - top - line) / 2;
        let mut cl = cells_l;
        for i in 0..4 {
            let cr = cl + lead + sq + gap + tw[i] + after;
            self.cell_rects[i] = RectP { l: cl, t: top, r: cr, b: bot };
            self.squares[i] = cl + lead;
            let tl = cl + lead + sq + gap;
            self.text_rects[i] = RectP { l: tl, t: y, r: tl + tw[i], b: y + line };
            self.text_w[i] = tw[i];
            self.line_text[i] = texts[i].clone();
            cl = cr;
        }
    }

    /// The plate of cell i: the cell inset by 2 logical px (the hit area and the hover plate).
    fn plate(&self, d: i32, i: usize) -> RectP {
        self.cell_rects[i].inset(d, d)
    }

    fn paint_in(&self, cx: &mut PaintCx) {
        let rect = self.rect;
        if rect.is_empty() || !cx.visible_ringed(rect) {
            return;
        }
        let c = cx.tokens().color.clone();
        let hc = cx.tokens().high_contrast;
        let full = self.drawn == Mode::Full;
        self.paint_verdict(cx, &c, full);
        let radius = cx.px(PLATE_RADIUS);
        for i in 0..4 {
            let cell = self.cell_rects[i];
            if cell.is_empty() {
                continue;
            }
            let id = self.cell_node(i);
            let plate = self.plate(cx.px(2), i);
            if self.clickable {
                if cx.pressed(id) {
                    cx.fill(plate, radius, c.fill_press);
                } else {
                    let h = cx.hover_t(id);
                    if h > 0.0 {
                        cx.fill(plate, radius, c.fill_hover.faded(h));
                        cx.stroke(plate, radius, cx.px(1).max(1), c.rim_hover.faded(h));
                    }
                }
            }
            if full {
                cx.vline(cell.l, cell.t, cell.b, c.separator);
                self.paint_cell(cx, &c, hc, i);
            } else {
                self.paint_line_cell(cx, &c, hc, i);
            }
            if self.clickable && cx.focused(id) {
                cx.focus_ring(plate, radius, false);
            }
        }
        if full {
            for (i, ch) in self.charts.iter().enumerate() {
                if !self.spark_rects[i].is_empty() && self.cells[i].ready {
                    ch.paint(cx);
                }
            }
        }
        cx.hline(rect.l, rect.r, rect.b - 1, c.separator);
        if self.close_on {
            if let Some(b) = &self.close {
                b.paint(cx);
            }
        }
    }

    fn paint_verdict(&self, cx: &mut PaintCx, c: &oled_ui::ColorTokens, full: bool) {
        let v = &self.shown;
        let r = self.verdict_rect;
        if r.is_empty() || v.line1.is_empty() || r.w() < cx.px(DOT) {
            return;
        }
        let hot = if cx.tokens().high_contrast { c.fg_primary } else { c.fg_hot };
        let dot = cx.px(DOT);
        let indent = if v.dot { cx.px(INDENT) } else { 0 };
        let line1 = cx.px(18);
        let lines = if full { line1 + cx.px(3) + cx.px(16) + cx.px(3) + cx.px(16) } else { line1 };
        let y = r.t + (r.h() - lines).max(0) / 2;
        if v.dot {
            let dy = y + (line1 - dot) / 2;
            cx.fill(RectP::wh(r.l, dy, dot, dot), dot / 2, c.accent_attention);
        }
        if !self.verdict_text {
            return;
        }
        let role = TypeRole::BodyStrong;
        cx.text_in(&v.line1, role, RectP { l: r.l + indent, t: y, r: r.r, b: y + line1 }, Align::Start, Trim::End, hot);
        if full {
            let y2 = y + line1 + cx.px(3);
            let r2 = RectP { l: r.l + indent, t: y2, r: r.r, b: y2 + cx.px(16) };
            cx.text_in(&v.line2, TypeRole::Caption, r2, Align::Start, Trim::End, c.fg_secondary);
            if !v.link.is_empty() {
                self.link.paint(cx);
            }
        }
    }

    fn paint_cell(&self, cx: &mut PaintCx, c: &oled_ui::ColorTokens, hc: bool, i: usize) {
        let inner = self.inner[i];
        if inner.is_empty() {
            return;
        }
        let d = &self.cells[i];
        let (r, g, b) = hue(i);
        let ink = if hc { c.fg_primary } else { Ink::solid(r, g, b) };
        let head_t = inner.t;
        let gl = cx.px(GLYPH);
        cx.glyph(RectP::wh(inner.l, head_t + (cx.px(HEAD_H) - gl) / 2, gl, gl), glyph_of(i, self.wifi), ink);
        let label_l = inner.l + gl + cx.px(7);
        let head_h = cx.px(HEAD_H);
        let head = |l: i32, r: i32| RectP { l, t: head_t, r, b: head_t + head_h };
        let mut right = inner.r;
        if i == 3 && self.close_on {
            right -= cx.px(CLOSE_SIDE + CLOSE_INSET) - cx.px(CELL_PAD.1);
        }
        let room = right - label_l;
        let label_w = self.label_w[i].min(room.max(0));
        cx.text_in(
            &self.labels[i],
            TypeRole::Caption,
            head(label_l, label_l + label_w),
            Align::Start,
            Trim::End,
            c.fg_secondary,
        );
        if d.ready && !d.detail.is_empty() && self.detail_w[i] + cx.px(8) <= room - label_w {
            cx.text_in(
                &d.detail,
                TypeRole::Caption,
                head(right - self.detail_w[i], right),
                Align::End,
                Trim::End,
                c.fg_tertiary,
            );
        }
        let body_b = inner.b;
        let fig = if d.ready { d.figure.as_str() } else { DASH };
        let fg = if d.ready {
            if hc {
                c.fg_primary
            } else {
                c.fg_hot
            }
        } else {
            c.fg_tertiary
        };
        let fr = RectP { l: inner.l, t: body_b - cx.px(24), r: inner.l + self.fig_w[i], b: body_b };
        cx.text_in(fig, TypeRole::Figure, fr, Align::Start, Trim::End, fg);
        if d.ready && !d.unit.is_empty() {
            let ul = fr.r + cx.px(3);
            let ur = RectP {
                l: ul,
                t: body_b - cx.px(16) - cx.px(1),
                r: (ul + self.unit_w[i]).min(inner.r),
                b: body_b - cx.px(1),
            };
            cx.text_in(&d.unit, TypeRole::Caption, ur, Align::Start, Trim::End, c.fg_secondary);
        }
    }

    fn paint_line_cell(&self, cx: &mut PaintCx, c: &oled_ui::ColorTokens, hc: bool, i: usize) {
        let (r, g, b) = hue(i);
        let ink = if hc { c.fg_primary } else { Ink::solid(r, g, b) };
        let sq = cx.px(SQUARE);
        let text = self.text_rects[i];
        cx.fill(RectP::wh(self.squares[i], text.t + (text.h() - sq) / 2, sq, sq), cx.px(2), ink);
        let fg = if self.cells[i].ready { c.fg_primary } else { c.fg_tertiary };
        cx.text_in(&self.line_text[i], TypeRole::Body, text, Align::Start, Trim::End, fg);
    }

    /// Whether the close button should show: the pointer is over the strip, or the focus is in it.
    fn want_close(&self, focus_in: bool) -> bool {
        self.mode != Mode::Closed && !self.rect.is_empty() && (self.hover || focus_in)
    }

    pub fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<StripOut> {
        let target = cx.target()?;
        match target.owner() {
            LINK => self.link.event(cx, ev).map(|_: ButtonOut| StripOut::Link),
            CLOSE => self.close.as_mut()?.event(cx, ev).map(|_: ButtonOut| StripOut::Close),
            _ => {
                let i = self.cell_of(target)?;
                match ev {
                    Event::FocusIn(_) => {
                        if self.cur != i {
                            self.cur = i;
                            cx.relayout();
                        }
                        None
                    }
                    Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => {
                        Some(StripOut::Open(i))
                    }
                    Event::Key { key, down: true, .. } if *key == Key::ENTER => {
                        cx.consume();
                        Some(StripOut::Open(i))
                    }
                    Event::Key { key, down, .. } if *key == Key::SPACE => {
                        cx.consume();
                        (!*down).then_some(StripOut::Open(i))
                    }
                    Event::Key { key, down: true, .. } if *key == Key::LEFT || *key == Key::RIGHT => {
                        let to = if *key == Key::LEFT { i.saturating_sub(1) } else { (i + 1).min(3) };
                        cx.consume();
                        cx.set_focus(self.cell_node(to));
                        None
                    }
                    _ => None,
                }
            }
        }
    }
}

// ---- the screen's hooks

/// Lays the strip out in rect (its top and width); returns the height it took (physical px).
pub fn layout(s: &mut TasksScreen, cx: &mut LayoutCx, rect: RectP) -> i32 {
    let shown_page = s.chrome.page() == Page::Processes;
    let client = cx.scale().logical(rect.b);
    let mode = if shown_page { mode_of(s.deps.options.get().resource_strip, client) } else { Mode::Closed };
    let clickable = pages::entry(Page::Performance).built || s.strip.force_open;
    let lang = cx.lang();
    s.strip.nf = s.deps.nf;
    s.strip.names(lang);
    s.strip.set_mode(mode);
    if s.strip.dirty && mode != Mode::Closed {
        // A mode or a language that came in since the last sample: the texts are built again from the samples held.
        let now = cx.now_ms();
        rebuild(s, lang, now, false);
    }
    s.strip.layout_in(cx, rect, mode, clickable)
}

pub fn paint(s: &TasksScreen, cx: &mut PaintCx) {
    s.strip.paint_in(cx);
}

/// The mode the option, the page and the client height of the last layout give (Full before the first layout).
fn mode_now(s: &TasksScreen) -> Mode {
    if s.chrome.page() != Page::Processes {
        return Mode::Closed;
    }
    let client = if s.strip.client_h == 0 { FULL_FROM_CLIENT_H } else { s.strip.client_h };
    mode_of(s.deps.options.get().resource_strip, client)
}

/// The system readings the strip needs now (the sampler's control inputs).
pub fn cells(s: &TasksScreen) -> StripCells {
    cells_of(mode_now(s))
}

/// The strip option changed: the layout takes the new mode.
pub fn on_option(s: &mut TasksScreen, cx: &mut EventCx) {
    let mode = mode_now(s);
    s.strip.set_mode(mode);
    cx.relayout();
    cx.damage(s.strip.rect);
}

/// The pointer: over the strip it shows the close button.
pub fn on_pointer(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) {
    let over = match ev {
        Event::PointerMove { pos, .. } => s.strip.rect.contains(*pos),
        Event::PointerLeave => false,
        _ => return,
    };
    if s.strip.hover != over {
        s.strip.hover = over;
        sync_close(s, cx);
    }
}

/// The end of a call: the close button follows the pointer and the focus.
pub fn sync_close(s: &mut TasksScreen, cx: &mut EventCx) {
    let focus_in = cx.focused().is_some_and(|f| Strip::owns(f.owner()));
    let want = s.strip.want_close(focus_in);
    if want != s.strip.close_on {
        s.strip.close_on = want;
        cx.relayout();
        cx.damage(s.strip.rect);
    }
}

/// What a click on the strip does.
pub fn on_out(s: &mut TasksScreen, cx: &mut EventCx, out: StripOut) {
    match out {
        StripOut::Close => super::commands::dispatch(s, cx, STRIP_OFF),
        StripOut::Open(i) => {
            super::perf::open_from_cell(s, i);
            super::commands::dispatch(s, cx, PAGE_PERFORMANCE);
        }
        StripOut::Link => match s.strip.shown.act {
            Some(LinkAct::Row(pid)) => {
                super::show::select(s, cx, &Select::Pid(pid));
            }
            Some(LinkAct::SortMemory) => {
                s.v.pin_sort(ColumnId::Memory, true);
                let now = cx.now_ms();
                s.run_pipeline(cx, now);
            }
            Some(LinkAct::None) | None => {}
        },
    }
}

/// What a rebuild changed on screen.
struct Changes {
    relayout: bool,
    damage: Vec<RectP>,
}

/// After every pipeline run: a good frame is a new sample; the cells and the verdict are rebuilt from the samples and
/// what changed is damaged, nothing else.
pub fn sync(s: &mut TasksScreen, cx: &mut EventCx) {
    let g = s.v.gauges();
    let st = &mut s.strip;
    let fresh = g.seq != 0 && g.seq != st.last_seq;
    if fresh {
        st.last_seq = g.seq;
        st.hist.push(s.v.frame(), s.v.paused());
        st.note_nics(s.v.frame());
    }
    if st.mode == Mode::Closed || (!fresh && !st.dirty) {
        return;
    }
    let lang = cx.lang();
    let now = cx.now_ms();
    let ch = rebuild(s, lang, now, fresh);
    for r in ch.damage {
        cx.damage(r);
    }
    // The sparklines take what the figures leave: the layout runs again only when a figure or a unit got wider.
    let before = (s.strip.fig_w, s.strip.unit_w);
    let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
    s.strip.measure(cx.text(), scale, ts);
    if ch.relayout || before != (s.strip.fig_w, s.strip.unit_w) {
        if s.strip.rect.is_empty() || s.strip.drawn_next(scale) != s.strip.drawn {
            // The full strip gives way to the line, or the line to it: everything under the strip moves.
            cx.relayout();
        } else {
            // The cells move inside the strip: its nodes are laid out again and only the strip is repainted.
            cx.relayout_nodes();
            cx.damage(s.strip.rect);
        }
    }
}

fn rebuild(s: &mut TasksScreen, lang: UiLang, now: u64, fresh: bool) -> Changes {
    let nf = s.deps.nf;
    let mem_pct = s.v.gauges().mem_load;
    let st = &mut s.strip;
    st.dirty = false;
    st.nf = nf;
    if fresh {
        // The names are the list's: this runs before the rows are published, while the build's labels are there.
        let (acts, hung) = activity(&s.v, &s.p.grouped);
        for a in &acts {
            st.avg.push(a.id, now, a.cpu);
        }
        st.avg.end_round(now);
        let ids: Vec<u64> = hung.iter().map(|h| proc_id(h.0)).collect();
        verdict::note_hung(&mut st.since, &ids, now);
        let busiest = acts
            .iter()
            .filter_map(|a| st.avg.mean(a.id).map(|m| (a, m)))
            .filter(|(_, m)| *m > 0.0)
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(a, m)| Busiest { name: a.name.clone(), pid: a.pid, cpu: m });
        let mut named: Vec<HungApp> = Vec::new();
        for (k, name) in &hung {
            let t0 = st.since.iter().find(|(i, _)| *i == proc_id(*k)).map_or(now, |(_, t0)| *t0);
            let secs = now.saturating_sub(t0) / 1000;
            match named.iter_mut().find(|h| h.name == *name) {
                Some(h) => h.secs = h.secs.max(secs),
                None => named.push(HungApp { name: name.clone(), pid: k.pid, secs }),
            }
        }
        st.verdict = verdict::strip_verdict(named, mem_pct, busiest);
    }
    let shown = verdict_text(lang, nf, &st.verdict, st.hist.pushes() >= 2);
    let cells = st.build_cells(lang, nf, s.v.frame());
    st.apply(shown, cells, fresh)
}

/// The texts of a verdict.
fn verdict_text(lang: UiLang, nf: NumFmt, v: &StripVerdict, measured: bool) -> Shown {
    match v {
        StripVerdict::Hung(list) => {
            let first = &list[0];
            if list.len() == 1 {
                let secs = first.secs.to_string();
                Shown {
                    dot: true,
                    line1: oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_HUNG_ONE), &[("app", first.name.as_str())]),
                    line2: oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_HUNG_ONE_SUB), &[("s", secs.as_str())]),
                    link: t(lang, k::TASKS_STRIP_SHOW_ROW).into_owned(),
                    act: Some(LinkAct::Row(first.pid)),
                }
            } else {
                let n = list.len().to_string();
                let names: Vec<&str> = list.iter().map(|h| h.name.as_str()).collect();
                Shown {
                    dot: true,
                    line1: oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_HUNG_MANY), &[("n", n.as_str())]),
                    line2: names.join(", "),
                    link: t(lang, k::TASKS_STRIP_SHOW_ROW).into_owned(),
                    act: Some(LinkAct::Row(first.pid)),
                }
            }
        }
        StripVerdict::MemoryFull(p) => {
            let pct = p.to_string();
            Shown {
                dot: true,
                line1: t(lang, k::TASKS_STRIP_MEMORY_FULL).into_owned(),
                line2: oled_sys::i18n::subst(&t(lang, k::TASKS_STRIP_MEMORY_FULL_SUB), &[("pct", pct.as_str())]),
                link: t(lang, k::TASKS_STRIP_SHOW_USERS).into_owned(),
                act: Some(LinkAct::SortMemory),
            }
        }
        StripVerdict::Calm(Some(b)) => {
            let pct = if b.cpu >= 10.0 { format!("{}", b.cpu.round() as i64) } else { three(f64::from(b.cpu), nf) };
            Shown {
                dot: false,
                line1: t(lang, k::TASKS_STRIP_CALM).into_owned(),
                line2: oled_sys::i18n::subst(
                    &t(lang, k::TASKS_STRIP_CALM_SUB),
                    &[("app", b.name.as_str()), ("pct", pct.as_str())],
                ),
                link: t(lang, k::TASKS_STRIP_SHOW_ROW).into_owned(),
                act: Some(LinkAct::Row(b.pid)),
            }
        }
        StripVerdict::Calm(None) => Shown {
            dot: false,
            line1: t(lang, k::TASKS_STRIP_CALM).into_owned(),
            line2: if measured { String::new() } else { t(lang, k::TASKS_STRIP_MEASURING).into_owned() },
            link: String::new(),
            act: None,
        },
    }
}

impl Strip {
    /// The connected adapters of a read that carried a list.
    fn note_nics(&mut self, f: &crate::engine::frame::Frame) {
        let Some(report) = f.sys_extra.as_deref().and_then(|x| x.nics.as_ref()) else { return };
        self.nics = report.adapters.iter().filter(|a| a.connected).map(|a| a.id).collect();
        let top = report.adapters.iter().filter(|a| a.connected).max_by(|a, b| {
            let r = |x: &oled_sysmon::net::Adapter| x.rates.map_or(0.0, |r| r.received_bytes_per_s);
            r(a).total_cmp(&r(b))
        });
        self.wifi = top.is_some_and(|a| a.kind == oled_sysmon::net::AdapterKind::WiFi);
    }

    fn build_cells(&self, lang: UiLang, nf: NumFmt, f: &crate::engine::frame::Frame) -> [CellData; 4] {
        let h = &self.hist;
        let two = h.pushes() >= 2;
        // CPU
        let cpu_ring = h.cpu();
        let cpu = CellData {
            ready: two && !cpu_ring.is_empty(),
            figure: cpu_ring.get(0).map(pct_text).unwrap_or_default(),
            unit: "%".to_string(),
            detail: h.speed().get(0).map(|m| format!("{} GHz", ghz_text(m, nf))).unwrap_or_default(),
            values: values_of(cpu_ring),
        };
        // Memory
        let mem_ring = h.mem();
        let mem = CellData {
            ready: two && !mem_ring.is_empty(),
            figure: mem_ring.get(0).map(pct_text).unwrap_or_default(),
            unit: "%".to_string(),
            detail: f.sys.mem.filter(|m| m.total_phys > 0).map_or_else(String::new, |m| {
                memory_text(lang, nf, m.total_phys.saturating_sub(m.avail_phys), m.total_phys)
            }),
            values: values_of(mem_ring),
        };
        // Disk: the busiest disk's active time, every disk's throughput.
        let top = h
            .disks()
            .iter()
            .filter(|d| !d.active.is_empty())
            .max_by(|a, b| a.active.get(0).unwrap_or(0.0).total_cmp(&b.active.get(0).unwrap_or(0.0)));
        let through: f64 = h.disks().iter().filter_map(|d| d.throughput.get(0)).map(f64::from).sum();
        let disk = CellData {
            ready: top.is_some(),
            figure: top.and_then(|d| d.active.get(0)).map(pct_text).unwrap_or_default(),
            unit: "%".to_string(),
            detail: if top.is_some() { rate_text(through, nf) } else { String::new() },
            values: top.map(|d| values_of(&d.active)).unwrap_or_default(),
        };
        // Network: what the connected adapters receive and send together.
        let series: Vec<&crate::model::history::NicSeries> =
            h.nics().iter().filter(|n| self.nics.contains(&n.id) && !n.received.is_empty()).collect();
        let longest = series.iter().map(|n| n.received.len()).max().unwrap_or(0);
        let received: Vec<f32> =
            (0..longest).rev().map(|b| series.iter().filter_map(|n| n.received.get(b)).sum::<f32>()).collect();
        let sent: f64 = series.iter().filter_map(|n| n.sent.get(0)).map(f64::from).sum();
        let (rx, rx_unit) = bits_text(f64::from(received.last().copied().unwrap_or(0.0)), nf);
        let (tx, tx_unit) = bits_text(sent, nf);
        let net = CellData {
            ready: !series.is_empty(),
            figure: format!("\u{2193} {rx}"),
            unit: rx_unit.to_string(),
            detail: if series.is_empty() { String::new() } else { format!("\u{2191} {tx} {tx_unit}") },
            values: received,
        };
        [cpu, mem, disk, net]
    }

    /// Takes the new texts and samples; reports the cells that changed (every cell with a sparkline when a sample came).
    fn apply(&mut self, shown: Shown, cells: [CellData; 4], fresh: bool) -> Changes {
        let full = self.mode == Mode::Full;
        let link_moved = shown.link != self.shown.link || shown.dot != self.shown.dot;
        let verdict_changed = shown != self.shown;
        self.shown = shown;
        let mut out = Changes { relayout: link_moved || self.rect.is_empty(), damage: Vec::new() };
        for (i, c) in cells.into_iter().enumerate() {
            let text_changed = c.ready != self.cells[i].ready
                || c.figure != self.cells[i].figure
                || c.unit != self.cells[i].unit
                || c.detail != self.cells[i].detail;
            let moved = c.values != self.cells[i].values;
            if full {
                let (r, g, b) = hue(i);
                self.charts[i].set(&[LineSeries::new(&c.values, Ink::solid(r, g, b)).with_area()]);
            }
            self.cells[i] = c;
            if !self.rect.is_empty() && (text_changed || (full && moved && fresh)) {
                out.damage.push(self.cell_rects[i]);
            }
        }
        if verdict_changed && !self.rect.is_empty() {
            out.damage.push(self.verdict_rect);
        }
        out
    }
}

/// Where a click on a node goes: cells open a page, the link acts, the close button closes.
pub fn route(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) {
    if let Some(out) = s.strip.event(cx, ev) {
        on_out(s, cx, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_follows_the_option_and_the_height() {
        assert_eq!(mode_of(StripMode::Auto, 800), Mode::Full);
        assert_eq!(mode_of(StripMode::Auto, 640), Mode::Full);
        assert_eq!(mode_of(StripMode::Auto, 639), Mode::Line);
        assert_eq!(mode_of(StripMode::Line, 1200), Mode::Line);
        assert_eq!(mode_of(StripMode::Off, 1200), Mode::Closed);
        assert_eq!((height_of(Mode::Full), height_of(Mode::Line), height_of(Mode::Closed)), (76, 32, 0));
    }

    #[test]
    fn the_cells_a_mode_shows_are_what_the_sampler_reads() {
        assert!(cells_of(Mode::Full).has(Cell::Cpu) && cells_of(Mode::Full).has(Cell::Network));
        let line = cells_of(Mode::Line);
        assert!(line.has(Cell::Disk) && line.has(Cell::Network) && line.has(Cell::Memory) && !line.has(Cell::Cpu));
        assert!(cells_of(Mode::Closed).is_empty());
    }

    #[test]
    fn three_digits_of_a_number() {
        assert_eq!(three(18.6, NumFmt::EN), "18.6");
        assert_eq!(three(18.6, NumFmt::IT), "18,6");
        assert_eq!(three(9.996, NumFmt::EN), "10.0");
        assert_eq!(three(3.4, NumFmt::EN), "3.40");
        assert_eq!(three(128.0, NumFmt::EN), "128");
    }

    #[test]
    fn rates_and_clocks_read_as_the_spec_says() {
        assert_eq!(ghz_text(3420.0, NumFmt::IT), "3,42");
        assert_eq!(ghz_text(3420.0, NumFmt::EN), "3.42");
        assert_eq!(bits_text(1_550_000.0, NumFmt::IT), ("12,4".to_string(), "Mbit/s"));
        assert_eq!(bits_text(0.0, NumFmt::EN), ("0".to_string(), "Kbit/s"));
        assert_eq!(rate_text(0.0, NumFmt::EN), "0 KB/s");
        assert_eq!(rate_text(48.0 * 1024.0 * 1024.0, NumFmt::IT), "48,0 MB/s");
        assert_eq!(pct_text(33.6), "34");
        assert_eq!(pct_text(-4.0), "0");
    }

    #[test]
    fn the_memory_text_uses_the_unit_of_the_total() {
        let gib = 1024u64 * 1024 * 1024;
        let total = gib * 318 / 10;
        assert_eq!(memory_text(UiLang::IT, NumFmt::IT, gib * 186 / 10, total), "18,6 di 31,8 GB");
        assert_eq!(memory_text(UiLang::EN, NumFmt::EN, gib * 186 / 10, total), "18.6 of 31.8 GB");
    }

    #[test]
    fn a_dash_stands_where_nothing_is_measured() {
        let c = CellData::default();
        assert_eq!(c.value(), "\u{2014}");
        let c = CellData { ready: true, figure: "34".into(), unit: "%".into(), ..CellData::default() };
        assert_eq!(c.value(), "34 %");
        let c = CellData { ready: true, figure: "\u{2193} 12.4".into(), unit: "Mbit/s".into(), ..CellData::default() };
        assert_eq!(c.value(), "\u{2193} 12.4 Mbit/s");
    }

    #[test]
    fn a_new_sample_damages_the_cells_and_nothing_outside_the_strip() {
        let mut st = Strip::new();
        st.rect = RectP::wh(184, 52, 1096, 76);
        st.mode = Mode::Full;
        st.verdict_rect = RectP::wh(204, 58, 220, 60);
        for i in 0..4 {
            st.cell_rects[i] = RectP::wh(440 + 206 * i as i32, 58, 206, 60);
        }
        let cell = |v: f32| CellData {
            ready: true,
            figure: "1".into(),
            unit: "%".into(),
            values: vec![v, v + 1.0],
            ..CellData::default()
        };
        let first = st.apply(Shown::default(), [cell(1.0), cell(2.0), cell(3.0), cell(4.0)], true);
        assert!(first.damage.len() >= 4);
        let next = st.apply(Shown::default(), [cell(2.0), cell(3.0), cell(4.0), cell(5.0)], true);
        assert_eq!(next.damage.len(), 4, "the four sparklines moved");
        assert!(next
            .damage
            .iter()
            .all(|d| d.l >= st.rect.l && d.r <= st.rect.r && d.t >= st.rect.t && d.b <= st.rect.b));
        assert!(!next.relayout, "a sample alone does not lay the strip out again");
        let same = st.apply(Shown::default(), [cell(2.0), cell(3.0), cell(4.0), cell(5.0)], false);
        assert!(same.damage.is_empty(), "nothing changed, nothing to paint");
    }

    #[test]
    fn the_line_damages_only_the_cells_whose_words_changed() {
        let mut st = Strip::new();
        st.rect = RectP::wh(184, 52, 1096, 32);
        st.mode = Mode::Line;
        for i in 0..4 {
            st.cell_rects[i] = RectP::wh(440 + 206 * i as i32, 54, 206, 28);
        }
        let cell = |f: &str| CellData { ready: true, figure: f.into(), unit: "%".into(), ..CellData::default() };
        st.apply(Shown::default(), [cell("1"), cell("2"), cell("3"), cell("4")], true);
        let next = st.apply(Shown::default(), [cell("1"), cell("9"), cell("3"), cell("4")], true);
        assert_eq!(next.damage, vec![st.cell_rects[1]]);
    }
}
