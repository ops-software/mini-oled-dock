//! The Performance page: the resource list (CPU, Memory; the disks and adapters are appended to it later), the page of the
//! chosen resource, its read-out, the "who uses" list and the data copy. The state is here, the geometry in layout.rs, the
//! drawing in paint.rs and the texts in data.rs. The screen only routes: the hooks at the bottom are its calls.

mod layout;
mod paint;

pub mod data;

use std::sync::Arc;

use oled_sysmon::cpuinfo::{CpuFacts, CpuReading};
use oled_sysmon::fmt::NumFmt;
use oled_sysmon::net::AdapterAddresses;
use oled_trust::frame::tasks::Select;
use oled_ui::art::ArtCache;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::widgets::{Button, ButtonOut, ChartStyle, LineChart, LineScale, LineSeries, ScrollBar, SmallMultiples};
use oled_ui::widgets::{MultiCell, ScrollOut};
use oled_ui::{
    A11yAction, CommandId, Event, EventCx, Ink, Key, MouseButton, NodeId, RectP, UiLang, WheelDelta, Widget, WidgetId,
};

use self::data::{Counts, Inputs, ListItem, Res, Who};
use super::commands::{self, COPY_PERF_DATA, PAGE_PROCESSES};
use super::screen::TasksScreen;
use super::strip;
use crate::app::resolver::{Ask, Request};
use crate::engine::sysinfo::SysExtra;
use crate::model::classify::ImagePath;
use crate::model::view::Page;

/// The widgets' ids: the resource list's items (slot 1 + their place), the data copy button, the main chart, the grid of
/// processors, the "who uses" rows (slot 1 + their place), the scroll bar, the pane and the small charts of the list.
pub const LIST: WidgetId = WidgetId(0x60);
pub const COPY: WidgetId = WidgetId(0x61);
pub const CHART: WidgetId = WidgetId(0x62);
pub const CORES: WidgetId = WidgetId(0x63);
pub const WHO: WidgetId = WidgetId(0x64);
pub const SCROLL: WidgetId = WidgetId(0x65);
pub const PANE: WidgetId = WidgetId(0x66);
const SPARK_BASE: u32 = 0x100;

/// VK_C (letters are not named keys of the kit).
const KEY_C: Key = Key(0x43);

/// What a scroll by the wheel moves, logical px per notch.
const WHEEL_STEP: i64 = 48;

/// Whether a widget id is one of the page's.
pub fn owns(id: WidgetId) -> bool {
    [LIST, COPY, CHART, CORES, WHO, SCROLL, PANE].contains(&id) || (id.0 >= SPARK_BASE && id.0 < SPARK_BASE + 64)
}

/// The page's state.
pub struct PerfState {
    sel: Res,
    /// The page was laid out as the current one and is rebuilt by every sample; false while another page shows.
    shown: bool,
    /// What the page says is out of date (another resource, another language).
    dirty: bool,
    items: Vec<ListItem>,
    page: Option<data::Page>,
    /// The icon of each "who uses" row, when the resolver has told it.
    icons: Vec<Option<IconBitmap>>,
    /// The system thread's newest answer, kept across the frames that carry none.
    extra: Option<Arc<SysExtra>>,
    lang: Option<UiLang>,
    chart: LineChart,
    chart_for: Option<(UiLang, Res)>,
    sparks: Vec<LineChart>,
    /// Whether each small chart is a rate chart (an adapter's), to rebuild the one whose item changed kind.
    spark_rate: Vec<bool>,
    /// The adapter whose addresses were read (and whether it was connected then), and the addresses: read when its
    /// page opens, dropped when the page goes, never logged.
    addrs_for: Option<(u64, bool)>,
    addrs: Option<AdapterAddresses>,
    grid: SmallMultiples,
    copy: Option<Button>,
    copy_lang: Option<UiLang>,
    bar: ScrollBar,
    off: i64,
    /// How far the list's items are scrolled, physical px, and the most they can be.
    list_off: i64,
    list_max: i64,
    geo: layout::Geo,
    /// Widths of the texts that decide the layout, at the last layout: a sample that changes them lays out again.
    sig: Vec<i32>,
    /// The "who uses" row that is the tab stop.
    who_cur: usize,
    art: ArtCache,
    tile: Option<(u32, bool, IconBitmap)>,
}

impl Default for PerfState {
    fn default() -> PerfState {
        PerfState::new()
    }
}

fn new_chart(lang: UiLang, nf: NumFmt, res: Res, name: &str) -> LineChart {
    let net = matches!(res, Res::Net(_));
    let scale = if net { LineScale::Rate { floor: data::RATE_FLOOR } } else { LineScale::Percent };
    let mut c = LineChart::new(CHART, name.to_string().into(), ChartStyle::Main, scale);
    c.set_labels(
        move |max| if net { data::rate_label(max) } else { data::percent_label(lang, max) },
        crate::strings::t(lang, crate::strings::k::TASKS_PERF_AGO_OLDEST),
        crate::strings::t(lang, crate::strings::k::TASKS_PERF_NOW),
    );
    c.set_readout(move |age, vals| {
        let at = |i: usize| vals.get(i).copied().filter(|v| !v.is_nan());
        let text = match (net, at(0)) {
            (_, None) => String::new(),
            (true, Some(rx)) => data::net_readout(nf, rx, at(1)),
            (false, Some(v)) => data::percent_label(lang, v),
        };
        (data::age_text(lang, age), text)
    });
    c.set_threshold(match res {
        Res::Memory => Some(data::MEMORY_THRESHOLD),
        _ => None,
    });
    c
}

fn new_spark(i: usize, rate: bool) -> LineChart {
    let scale = if rate { LineScale::Rate { floor: data::RATE_FLOOR } } else { LineScale::Percent };
    LineChart::new(WidgetId(SPARK_BASE + i as u32), "".into(), ChartStyle::Spark, scale)
}

impl PerfState {
    pub fn new() -> PerfState {
        PerfState {
            sel: Res::Cpu,
            shown: false,
            dirty: true,
            items: Vec::new(),
            page: None,
            icons: Vec::new(),
            extra: None,
            lang: None,
            chart: new_chart(UiLang::EN, NumFmt::EN, Res::Cpu, ""),
            chart_for: None,
            sparks: Vec::new(),
            spark_rate: Vec::new(),
            addrs_for: None,
            addrs: None,
            grid: {
                let (r, g, b) = Res::Cpu.hue();
                let mut m = SmallMultiples::new(CORES, Ink::solid(r, g, b), 4);
                m.set_threshold(Some(data::CORE_THRESHOLD));
                m
            },
            copy: None,
            copy_lang: None,
            bar: ScrollBar::new(SCROLL),
            off: 0,
            list_off: 0,
            list_max: 0,
            geo: layout::Geo::default(),
            sig: Vec::new(),
            who_cur: 0,
            art: ArtCache::new(),
            tile: None,
        }
    }

    /// The resource the page shows.
    pub fn selected(&self) -> Res {
        self.sel
    }

    /// The resources in the list, in order.
    pub fn resources(&self) -> Vec<Res> {
        self.items.iter().map(|i| i.res).collect()
    }

    /// The items of the list as last built.
    pub fn items(&self) -> &[ListItem] {
        &self.items
    }

    /// The page as last built.
    pub fn page(&self) -> Option<&data::Page> {
        self.page.as_ref()
    }

    /// Chooses a resource; true when it changed. The list keeps its items and its place: only the page changes.
    pub fn select(&mut self, res: Res) -> bool {
        if self.sel == res {
            return false;
        }
        self.sel = res;
        self.dirty = true;
        self.who_cur = 0;
        self.off = 0;
        true
    }

    /// What "Copy data" would put on the clipboard now.
    pub fn copy_text(&self) -> Option<String> {
        self.page.as_ref().map(data::copy_text)
    }

    /// The main chart's node.
    pub fn chart_node(&self) -> NodeId {
        NodeId::new(CHART, 0)
    }

    /// The age (samples before the newest) the read-out stands on.
    pub fn readout_age(&self) -> Option<usize> {
        self.chart.readout_age()
    }

    /// Shows the read-out at that age, whatever the pointer and the keys do (scenes).
    pub fn pin_readout(&mut self, age: Option<usize>) {
        self.chart.show_readout(age);
    }

    /// The nodes of the list's items, in order.
    pub fn item_node(i: usize) -> NodeId {
        NodeId::new(LIST, 1 + i as u32)
    }

    pub fn who_node(i: usize) -> NodeId {
        NodeId::new(WHO, 1 + i as u32)
    }

    /// The rect of the page's pane and of the list, as laid out.
    pub fn rects(&self) -> (RectP, RectP) {
        (self.geo.list, self.geo.view)
    }

    pub fn chart_rect(&self) -> RectP {
        self.chart.rect()
    }

    pub fn plot_rect(&self) -> RectP {
        self.chart.plot()
    }

    pub fn item_rect(&self, i: usize) -> RectP {
        self.geo.items.get(i).copied().unwrap_or(RectP::EMPTY)
    }

    /// Whether the list drops its small charts (a narrow pane).
    pub fn list_compact(&self) -> bool {
        self.geo.compact
    }

    /// How far the list's items are scrolled, physical px.
    pub fn list_offset(&self) -> i64 {
        self.list_off
    }

    pub fn head_title_rect(&self) -> RectP {
        self.geo.head_title
    }

    pub fn head_spec_rect(&self) -> RectP {
        self.geo.head_spec
    }

    /// The (label, value) rect of each stat.
    pub fn stat_rects(&self) -> &[(RectP, RectP)] {
        &self.geo.stats
    }

    /// The (label, value) text rect of each processor cell.
    pub fn core_cell_rects(&self) -> &[(RectP, RectP)] {
        &self.geo.cores_cells
    }

    pub fn who_title_rect(&self) -> RectP {
        self.geo.who_title
    }

    pub fn facts_title_rect(&self) -> RectP {
        self.geo.facts_title
    }

    pub fn who_rect(&self, i: usize) -> RectP {
        self.geo.who_rows.get(i).copied().unwrap_or(RectP::EMPTY)
    }

    pub fn grid_rect(&self) -> RectP {
        self.geo.grid
    }

    pub fn button_rect(&self) -> RectP {
        self.geo.button
    }

    pub fn offset(&self) -> i64 {
        self.off
    }

    /// The page is not on show any more: the addresses it read go with it.
    pub fn leave(&mut self) {
        self.shown = false;
        self.addrs_for = None;
        self.addrs = None;
    }

    /// Gives the adapter's page these addresses instead of reading them (scenes and tests).
    pub fn set_addresses(&mut self, id: u64, connected: bool, addrs: AdapterAddresses) {
        self.addrs_for = Some((id, connected));
        self.addrs = Some(addrs);
        self.dirty = true;
    }
}

// ---- the data of a sample

/// The processes, threads and handles of the newest frame.
fn counts_of(s: &TasksScreen) -> Counts {
    let rows = &s.v.procs().rows;
    let mut c = Counts::default();
    for r in rows.iter().filter(|r| r.key.pid != 0) {
        c.processes += 1;
        c.threads += u64::from(r.threads);
        c.handles += u64::from(r.handles);
    }
    c
}

/// The apps (or processes) of the frame, ranked for the resource on the page.
fn who_of(s: &TasksScreen, res: Res) -> Vec<Who> {
    let v = &s.v;
    let usage = match res {
        Res::Cpu => {
            let cpu_of = |k: oled_sysmon::ProcKey| v.rates().get(k).filter(|r| r.primed).map_or(0.0, |r| r.cpu_raw);
            strip::usage(v, &s.p.grouped, Some(&s.p.names), &|k| f64::from(cpu_of(k)))
        }
        Res::Memory => {
            let procs = v.procs();
            strip::usage(v, &s.p.grouped, Some(&s.p.names), &|k| {
                procs.index_of(k).map_or(0.0, |i| procs.rows[i].ws_private as f64)
            })
        }
        Res::Disk(_) => {
            let io_of = |k: oled_sysmon::ProcKey| v.rates().get(k).filter(|r| r.primed).map_or(0.0, |r| r.io_bps);
            strip::usage(v, &s.p.grouped, Some(&s.p.names), &|k| f64::from(io_of(k)))
        }
        Res::Net(_) => return Vec::new(),
    };
    data::rank(
        usage.into_iter().map(|u| Who { pid: u.key.pid, identity: u.identity, name: u.name, value: u.value }).collect(),
        data::WHO_ROWS,
    )
}

/// Builds the list and the page from the newest samples, the icons of the "who uses" rows, and gives the charts their series.
fn refresh(s: &mut TasksScreen, lang: UiLang) {
    if let Some(x) = s.v.frame().sys_extra.clone() {
        s.perf.extra = Some(x);
    }
    let extra = s.perf.extra.clone();
    let disks = extra.as_deref().and_then(|x| x.disks.as_ref());
    let nics = extra.as_deref().and_then(|x| x.nics.as_ref());
    // A disk or adapter that has left the report takes its page with it: the page goes back to the first resource.
    let gone = match s.perf.sel {
        Res::Disk(n) => disks.is_some_and(|r| !r.disks.iter().any(|d| d.number == n)),
        Res::Net(id) => nics.is_some_and(|r| !r.adapters.iter().any(|a| a.id == id)),
        _ => false,
    };
    if gone {
        s.perf.select(Res::Cpu);
    }
    let sel = s.perf.sel;
    // The adapter's addresses are read once when its page opens (again if it connects or disconnects).
    match sel {
        Res::Net(id) => {
            let connected = nics.is_some_and(|r| r.adapters.iter().any(|a| a.id == id && a.connected));
            if s.perf.addrs_for != Some((id, connected)) {
                s.perf.addrs = if connected { oled_sysmon::net::adapter_addresses(id) } else { None };
                s.perf.addrs_for = Some((id, connected));
            }
        }
        _ => {
            s.perf.addrs_for = None;
            s.perf.addrs = None;
        }
    }
    let who = who_of(s, sel);
    let counts = counts_of(s);
    let reading: Option<CpuReading> = extra.as_deref().and_then(|x| x.cpu);
    let facts: Option<CpuFacts> = extra.as_deref().and_then(|x| x.cpu_facts);
    let inputs = Inputs {
        lang,
        nf: s.deps.nf,
        hist: s.strip.history(),
        mem: s.v.frame().sys.mem,
        reading,
        facts,
        counts,
        who: &who,
        disks,
        nics,
        addrs: s.perf.addrs.as_ref(),
    };
    let nf = inputs.nf;
    let items = data::list_items(&inputs);
    let page = data::page(&inputs, sel);
    let icons = who_icons(s, &page);
    let st = &mut s.perf;
    st.lang = Some(lang);
    st.dirty = false;
    st.items = items;
    st.icons = icons;
    if st.chart_for != Some((lang, sel)) {
        st.chart = new_chart(lang, nf, sel, &page.title);
        st.chart_for = Some((lang, sel));
    }
    st.chart.set_value_text(page.chart_value.clone().into());
    {
        let (r, g, b) = sel.hue();
        let ink = Ink::solid(r, g, b);
        match &page.chart2 {
            Some(sent) => {
                st.chart.set(&[LineSeries::new(&page.chart, ink).with_area(), LineSeries::new(sent, ink).dashed()])
            }
            None => st.chart.set(&[LineSeries::new(&page.chart, ink).with_area()]),
        }
    }
    st.sparks.truncate(st.items.len());
    st.spark_rate.truncate(st.items.len());
    for (i, item) in st.items.iter().enumerate() {
        if st.sparks.len() <= i {
            st.sparks.push(new_spark(i, item.rate));
            st.spark_rate.push(item.rate);
        } else if st.spark_rate[i] != item.rate {
            st.sparks[i] = new_spark(i, item.rate);
            st.spark_rate[i] = item.rate;
        }
        let (r, g, b) = item.res.hue();
        st.sparks[i].set(&[LineSeries::new(&item.values, Ink::solid(r, g, b)).with_area()]);
    }
    if let Some(cores) = &page.cores {
        st.grid.set(
            cores
                .cells
                .iter()
                .map(|c| MultiCell {
                    label: c.label.clone().into(),
                    value: c.value.clone().into(),
                    values: c.values.clone(),
                    name: c.name.clone().into(),
                })
                .collect(),
        );
    } else {
        st.grid.set(Vec::new());
    }
    st.page = Some(page);
}

/// The icons the resolver has for the ranked rows; the ones it has not are asked for, once.
fn who_icons(s: &mut TasksScreen, page: &data::Page) -> Vec<Option<IconBitmap>> {
    let px = 32u16;
    let mut out = Vec::new();
    for row in &page.who {
        let frame = s.v.frame();
        let key = s.v.procs().rows.iter().find(|r| r.key.pid == row.pid).map(|r| r.key);
        let path = key.and_then(|k| match frame.paths.get(k) {
            Some(ImagePath::Path(p)) => Some(p.to_string()),
            _ => None,
        });
        let identity = row.identity.or_else(|| {
            path.as_deref()
                .map(|p| crate::model::group::IdentityId(s.v.intern(&oled_shellmodel::identity::key_from_exe_path(p))))
        });
        if let (Some(id), Some(path), Some(resolver)) = (identity, path, s.deps.resolver.as_ref()) {
            s.p.names.ask(resolver, Ask::Icon(id), || Request::Icon { identity: id, exe: path, aumid: None, px }, true);
        }
        out.push(identity.and_then(|id| s.p.names.icon_of(id).cloned()));
    }
    out
}

// ---- the screen's hooks

/// After every pipeline run: the page follows the newest sample while it shows.
pub fn sync(s: &mut TasksScreen, cx: &mut EventCx) {
    if let Some(x) = s.v.frame().sys_extra.clone() {
        s.perf.extra = Some(x);
    }
    if s.chrome.page() != Page::Performance || !s.perf.shown {
        return;
    }
    let lang = cx.lang();
    refresh(s, lang);
    let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
    let sig = match &s.perf.page {
        Some(p) => layout::signature(cx.text(), scale, ts, p),
        None => Vec::new(),
    };
    if sig != s.perf.sig {
        // The pane's contents move inside the page, which the list and the view below cover: its nodes are laid out
        // again and nothing else is repainted.
        cx.relayout_nodes();
    }
    let (list, view) = s.perf.rects();
    cx.damage(list);
    cx.damage(view);
}

/// A strip cell was chosen: its resource is the page's, when the page has it.
pub fn open_from_cell(s: &mut TasksScreen, i: usize) {
    let res = match i {
        2 => busiest_disk(s),
        3 => busiest_adapter(s),
        _ => Res::of_cell(i),
    };
    s.perf.select(res);
}

/// The disk with the highest active time now (the lowest number among equals); the first resource when there is none.
fn busiest_disk(s: &TasksScreen) -> Res {
    s.strip
        .history()
        .disks()
        .iter()
        .map(|d| (d.number, d.active.get(0).unwrap_or(-1.0)))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(Res::Cpu, |(n, _)| Res::Disk(n))
}

/// The connected adapter with the most traffic now (received plus sent; the first in the list among equals); the
/// first resource when there is none.
fn busiest_adapter(s: &TasksScreen) -> Res {
    let hist = s.strip.history();
    let report = s.perf.extra.as_deref().and_then(|x| x.nics.as_ref());
    let mut best: Option<(u64, f32)> = None;
    for a in report.map_or(&[][..], |r| r.adapters.as_slice()) {
        let traffic = if a.connected {
            hist.nic(a.id).map_or(0.0, |n| n.received.get(0).unwrap_or(0.0) + n.sent.get(0).unwrap_or(0.0))
        } else {
            -1.0
        };
        if best.is_none_or(|b| traffic > b.1) {
            best = Some((a.id, traffic));
        }
    }
    best.map_or(Res::Cpu, |(id, _)| Res::Net(id))
}

/// Ctrl+C on the page, and the F6 regions of the page: the left bar, the list, the pane.
pub fn on_key(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) -> bool {
    if s.chrome.page() != Page::Performance {
        return false;
    }
    let Event::Key { key, down: true, mods, .. } = ev else { return false };
    if *key == KEY_C && mods.ctrl() && !mods.alt() && !mods.shift() && !mods.win() {
        commands::dispatch(s, cx, COPY_PERF_DATA);
        return true;
    }
    if *key == Key::F6 && !mods.ctrl() && !mods.alt() && !mods.win() {
        let focus = cx.focused().map(|f| f.owner());
        let region = |o: Option<WidgetId>| match o {
            Some(super::rail::RAIL | super::rail::RAIL_TOGGLE_BUTTON) => 0,
            Some(LIST) => 1,
            _ => 2,
        };
        let here = region(focus);
        let to = if mods.shift() { (here + 2) % 3 } else { (here + 1) % 3 };
        let node = match to {
            0 => s.chrome.rail_node(),
            1 => PerfState::item_node(s.perf.items.iter().position(|i| i.res == s.perf.sel).unwrap_or(0)),
            _ => s.perf.chart_node(),
        };
        cx.set_focus(node);
        return true;
    }
    false
}

/// A pointer move: the read-out that follows the pointer goes when the pointer is off the chart.
pub fn on_pointer(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) {
    if s.chrome.page() != Page::Performance {
        return;
    }
    if let Event::PointerMove { pos, .. } = ev {
        let chart = s.perf.chart.rect();
        let keyed = cx.focused() == Some(s.perf.chart_node());
        if !chart.is_empty() && !chart.contains(*pos) && !keyed && s.perf.chart.readout_age().is_some() {
            s.perf.chart.show_readout(None);
            cx.damage(chart);
        }
    }
}

/// COPY_PERF_DATA: the page's figures and facts as text on the clipboard.
pub fn on_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    if id != COPY_PERF_DATA || s.chrome.page() != Page::Performance {
        return;
    }
    if let Some(text) = s.perf.copy_text() {
        cx.clipboard().set_text(&text);
    }
}

/// Selects a resource of the list and moves the focus to its item when it had it.
fn choose(s: &mut TasksScreen, cx: &mut EventCx, i: usize, focus: bool) {
    let Some(res) = s.perf.items.get(i).map(|it| it.res) else { return };
    if s.perf.select(res) {
        let lang = cx.lang();
        refresh(s, lang);
        cx.relayout();
        let (list, view) = s.perf.rects();
        cx.damage(list);
        cx.damage(view);
    }
    if focus {
        cx.set_focus(PerfState::item_node(i));
    }
}

/// A "who uses" row was chosen: Processes opens with that app's row selected.
fn open_in_processes(s: &mut TasksScreen, cx: &mut EventCx, pid: u32) {
    commands::dispatch(s, cx, PAGE_PROCESSES);
    let now = cx.now_ms();
    s.run_pipeline(cx, now);
    super::show::select(s, cx, &Select::Pid(pid));
}

/// Scrolls the pane by whole px (positive = down) and lays it out again when it moved.
fn scroll_pane(s: &mut TasksScreen, cx: &mut EventCx, by: i64) {
    if let Some(ScrollOut::Scrolled(off)) = s.perf.bar.scroll_by(cx, by) {
        s.perf.off = off;
        cx.relayout();
        cx.damage(s.perf.geo.view);
    }
}

/// Scrolls the list's items by whole px (positive = down) and lays it out again when it moved.
fn scroll_list(s: &mut TasksScreen, cx: &mut EventCx, by: i64) {
    let to = (s.perf.list_off + by).clamp(0, s.perf.list_max);
    if to != s.perf.list_off {
        s.perf.list_off = to;
        cx.relayout();
        cx.damage(s.perf.geo.list);
    }
}

/// Scrolls the list so that item i shows whole (as far as the list allows).
fn reveal_item(s: &mut TasksScreen, cx: &mut EventCx, i: usize) {
    let (list, r) = (s.perf.geo.list, s.perf.item_rect(i));
    if r.is_empty() || list.is_empty() {
        return;
    }
    let edge = cx.px(8);
    let by = if r.t < list.t + edge {
        i64::from(r.t - list.t - edge)
    } else if r.b > list.b - edge {
        i64::from(r.b - list.b + edge)
    } else {
        0
    };
    if by != 0 {
        scroll_list(s, cx, by);
    }
}

/// Scrolls the pane so that a focused part of it shows whole (as far as the view allows).
fn reveal(s: &mut TasksScreen, cx: &mut EventCx, r: RectP) {
    let view = s.perf.geo.view;
    if r.is_empty() || view.is_empty() {
        return;
    }
    let by = if r.t < view.t {
        i64::from(r.t - view.t)
    } else if r.b > view.b {
        i64::from((r.b - view.b).min(r.t - view.t))
    } else {
        0
    };
    if by != 0 {
        scroll_pane(s, cx, by);
    }
}

/// An event for one of the page's nodes.
pub fn route(s: &mut TasksScreen, cx: &mut EventCx, ev: &Event) {
    let Some(target) = cx.target() else { return };
    if let Event::Wheel { pos, delta, mods, horizontal: false } = ev {
        if !mods.ctrl() {
            let step = i64::from(cx.px(WHEEL_STEP as i32));
            let by = match delta {
                WheelDelta::Lines(n) => -(f64::from(*n) * step as f64),
                WheelDelta::Pixels(p) => -f64::from(*p),
            };
            // Over a list that overflows the wheel scrolls its items, elsewhere the pane.
            if s.perf.list_max > 0 && s.perf.geo.list.contains(*pos) {
                scroll_list(s, cx, by.round() as i64);
            } else {
                scroll_pane(s, cx, by.round() as i64);
            }
            cx.consume();
            return;
        }
    }
    if let Event::Key { key, down: true, mods, .. } = ev {
        let paging = (*key == Key::PAGE_UP || *key == Key::PAGE_DOWN) && !mods.ctrl() && !mods.alt();
        if paging && target.owner() != LIST && target.owner() != CHART {
            let page = i64::from(s.perf.geo.view.h()) * 9 / 10;
            scroll_pane(s, cx, if *key == Key::PAGE_UP { -page } else { page });
            cx.consume();
            return;
        }
    }
    if matches!(ev, Event::FocusIn(_)) {
        match target.owner() {
            COPY => reveal(s, cx, s.perf.geo.button),
            LIST => reveal_item(s, cx, (target.slot() as usize).saturating_sub(1)),
            CHART => reveal(s, cx, s.perf.chart.rect()),
            _ => {}
        }
    }
    match target.owner() {
        LIST => {
            let i = (target.slot() as usize).saturating_sub(1);
            let last = s.perf.items.len().saturating_sub(1);
            match ev {
                Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => {
                    choose(s, cx, i, false);
                }
                Event::Key { key, down: true, .. } => {
                    let to = match *key {
                        Key::UP => Some(i.saturating_sub(1)),
                        Key::DOWN => Some((i + 1).min(last)),
                        Key::HOME => Some(0),
                        Key::END => Some(last),
                        _ => None,
                    };
                    if let Some(to) = to {
                        cx.consume();
                        choose(s, cx, to, true);
                    }
                }
                _ => {}
            }
        }
        COPY => {
            let out = s.perf.copy.as_mut().and_then(|b| b.event(cx, ev));
            if let Some(ButtonOut::Clicked) = out {
                commands::dispatch(s, cx, COPY_PERF_DATA);
            }
        }
        CHART => {
            s.perf.chart.event(cx, ev);
        }
        SCROLL => {
            if let Some(ScrollOut::Scrolled(off)) = s.perf.bar.event(cx, ev) {
                s.perf.off = off;
                cx.relayout();
                cx.damage(s.perf.geo.view);
            }
        }
        WHO => {
            let i = (target.slot() as usize).saturating_sub(1);
            let n = s.perf.page.as_ref().map_or(0, |p| p.who.len());
            let pid = s.perf.page.as_ref().and_then(|p| p.who.get(i)).map(|w| w.pid);
            match ev {
                Event::FocusIn(_) => {
                    let row = s.perf.geo.who_rows.get(i).copied().unwrap_or(RectP::EMPTY);
                    reveal(s, cx, row);
                    if s.perf.who_cur != i {
                        s.perf.who_cur = i;
                        cx.relayout();
                    }
                }
                Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => {
                    if let Some(pid) = pid {
                        open_in_processes(s, cx, pid);
                    }
                }
                Event::Key { key, down: true, .. } if *key == Key::ENTER => {
                    cx.consume();
                    if let Some(pid) = pid {
                        open_in_processes(s, cx, pid);
                    }
                }
                Event::Key { key, down, .. } if *key == Key::SPACE => {
                    cx.consume();
                    if let (false, Some(pid)) = (*down, pid) {
                        open_in_processes(s, cx, pid);
                    }
                }
                Event::Key { key, down: true, .. } if *key == Key::UP || *key == Key::DOWN => {
                    let to = if *key == Key::UP { i.saturating_sub(1) } else { (i + 1).min(n.saturating_sub(1)) };
                    cx.consume();
                    cx.set_focus(PerfState::who_node(to));
                }
                _ => {}
            }
        }
        _ => {}
    }
}

pub fn layout(s: &mut TasksScreen, cx: &mut oled_ui::LayoutCx, area: RectP) {
    layout::layout(s, cx, area);
}

pub fn paint(s: &TasksScreen, cx: &mut oled_ui::PaintCx) {
    paint::paint(&s.perf, cx);
}