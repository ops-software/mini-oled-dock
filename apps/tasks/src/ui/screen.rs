//! The window's screen (F-T5): the layout, the paint, the hook table in its order and the pipeline. It only routes:
//! every callee is the stub or the body of its owner's file, so no group edits this file to plug itself in.

use std::cell::Cell;
use std::time::Instant;

use oled_ui::host::AppMsg;
use oled_ui::model::{ListModel, SelectionMode, SortDir, TableOut, TableStyle};
use oled_ui::widgets::VirtualTable;
use oled_ui::theme::HcColors;
use oled_ui::tokens::{RES_CPU, RES_DISK, RES_MEM};
use oled_ui::{
    CommandTable, Event, EventCx, Ink, Key, LayoutCx, NodeId, PaintCx, RectP, Reply, Screen, SizeP, TimerId, Widget,
    WidgetId,
};

use super::chrome::{self, Chrome, ChromeOut, Totals};
use super::notice::Notices;
use super::order::PointerGate;
use super::rows::{RowEntry, TasksTable};
use super::strip::{self, Strip};
use super::view::View;
use super::{
    actions, ask, band, commands, details, grouped, keys, list, more_menu, order, perf, rows, run, search, selection,
    show, tree,
};
use crate::app::exec::tune::TuneDone;
use crate::app::exec::ActionDone;
use crate::app::presence::{DisplayPower, PresenceMsg};
use crate::app::procinfo::{self, ProcInfoBook, ProcInfoDone};
use crate::app::resolver::{self, NameBook, ResolverDone};
use crate::app::sampling::{self, ControlInputs, Sampling};
use crate::app::state::{self, StateDirty};
use crate::app::updated::{self, UpdState};
use crate::app::Deps;
use crate::engine::frame::Frame;
use crate::model::view::{Page, Section, ViewMode};

/// One-shot timers of the window (no periodic timer exists).
pub const TIMER_SNAPSHOT_B: TimerId = TimerId(1);
pub const TIMER_STATE: TimerId = TimerId(2);
pub const TIMER_HOLD: TimerId = TimerId(3);
pub const TIMER_FRESH: TimerId = TimerId(4);
pub const TIMER_CLOSE_CHECK: TimerId = TimerId(5);
pub const TIMER_NOTES: TimerId = TimerId(6);

/// Heights of the bands, logical px: the error band (in the verdict slot) and the status line (the notice line takes
/// its place while a notice shows). The page head, the strip and the command band have their own files.
pub const VERDICT_H: i32 = 40;
pub const STATUS_H: i32 = 28;

/// The widgets' ids.
pub const CHROME: WidgetId = WidgetId(1);
pub const TABLE: WidgetId = WidgetId(3);
pub const NOTICES: WidgetId = WidgetId(4);

/// AppMsg: the sampler has a new frame.
pub struct FrameReady;
/// AppMsg: a frame for scenes and Harness tests (in-process only).
pub struct InjectFrame(pub Frame);
/// AppMsg: a command as if a menu item had chosen it, for scenes and Harness tests (in-process only; the Harness
/// has no way to pick a menu item).
pub struct InjectCommand(pub oled_ui::CommandId);

/// The state of every part, each a Default struct in its owner's file.
#[derive(Default)]
pub struct Parts {
    pub names: NameBook,
    pub grouped: grouped::GroupedState,
    pub tree: tree::TreeState,
    pub search: search::Matcher,
    pub order: order::OrderGlue,
    pub actions: actions::ActionState,
    pub keys: keys::KeyState,
    pub show: show::ShowState,
    pub updated: UpdState,
    pub band: band::BandState,
    /// What the process-facts reader has told, by process.
    pub facts: ProcInfoBook,
    pub details: details::DetailsState,
    /// Run new task's sheet.
    pub run: run::RunState,
}

pub struct TasksScreen {
    pub(crate) v: View,
    pub(crate) p: Parts,
    pub(crate) table: VirtualTable<TasksTable>,
    pub(crate) chrome: Chrome,
    pub(crate) strip: Strip,
    pub(crate) perf: perf::PerfState,
    pub(crate) notices: Notices,
    pub(crate) cmds: CommandTable,
    pub(crate) deps: Deps,
    pub(crate) ctl: ControlInputs,
    first_paint: Cell<Option<u32>>,
    first_paint_done: bool,
    rows: Vec<RowEntry>,
    /// The rows the resolver was last asked about.
    asked_window: std::ops::Range<usize>,
}

impl TasksScreen {
    pub fn new(deps: Deps) -> TasksScreen {
        let cmds = commands::table(deps.lang).unwrap_or_else(|e| {
            oled_sys::log!("tasks: the command table was refused: {e}");
            CommandTable::new()
        });
        let mut v = View::default();
        v.set_mode(grouped::initial_mode(&deps.state));
        let columns = rows::columns(deps.lang);
        let table =
            VirtualTable::new(TABLE, TasksTable::default(), columns, SelectionMode::Multi, TableStyle::TASKS_LIST);
        let mut table = table;
        table.set_legends(vec![
            (rows::COL_CPU, Ink::solid(RES_CPU.0, RES_CPU.1, RES_CPU.2)),
            (rows::COL_MEMORY, Ink::solid(RES_MEM.0, RES_MEM.1, RES_MEM.2)),
            (rows::COL_IO, Ink::solid(RES_DISK.0, RES_DISK.1, RES_DISK.2)),
        ]);
        let ctl = ControlInputs { active: true, mode: v.mode(), ..ControlInputs::default() };
        TasksScreen {
            v,
            p: Parts::default(),
            table,
            chrome: Chrome::default(),
            strip: Strip::new(),
            perf: perf::PerfState::new(),
            notices: Notices::default(),
            cmds,
            deps,
            ctl,
            first_paint: Cell::new(None),
            first_paint_done: false,
            rows: Vec::new(),
            asked_window: 0..0,
        }
    }

    /// What the screen runs on (tests read the stores, the sampler's control and the recorders through it).
    pub fn deps(&self) -> &Deps {
        &self.deps
    }

    /// The sampler's inputs as the screen last set them.
    pub fn control_inputs(&self) -> &ControlInputs {
        &self.ctl
    }

    /// True while the notice line shows.
    pub fn notices_shown(&self) -> bool {
        self.notices.line_shown()
    }

    pub fn view(&self) -> &View {
        &self.v
    }

    /// The state of every part (tests read the groups of the last build through it).
    pub fn parts(&self) -> &Parts {
        &self.p
    }

    pub fn chrome(&self) -> &Chrome {
        &self.chrome
    }

    pub fn strip(&self) -> &Strip {
        &self.strip
    }

    pub fn perf(&self) -> &perf::PerfState {
        &self.perf
    }

    pub fn table(&self) -> &VirtualTable<TasksTable> {
        &self.table
    }

    // ---- the hook table of F-T5, in its order

    /// The slots, top to bottom, right of the left bar: the page head, the error band while a snapshot fails, the strip, the
    /// command band, the table (the rest) and the status line (the notice line takes its place while a notice shows);
    /// toasts sit above the window's bottom.
    fn layout_parts(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        let w = avail.w;
        let saved = self.deps.options.get().rail;
        let cmds = &self.cmds;
        let pane_l = self.chrome.layout_rail(cx, (w, avail.h), saved, &|id| cmds.get(id).and_then(|c| c.chord));
        let pane_w = (w - pane_l).max(0);
        let mut y = 0;
        y += self.chrome.layout_head(cx, RectP::wh(pane_l, y, pane_w, avail.h), self.v.mode());
        if self.v.read_error().is_some() {
            let band = cx.px(VERDICT_H);
            self.notices.error_band(cx, RectP::wh(pane_l, y, pane_w, band));
            y += band;
        }
        y += strip::layout(self, cx, RectP::wh(pane_l, y, pane_w, avail.h - y));
        y += band::layout(self, cx, RectP::wh(pane_l, y, pane_w, avail.h - y));
        let line = cx.px(STATUS_H);
        let rest = (avail.h - y - line).max(0);
        if self.chrome.page() == Page::Performance {
            // The page has its own panes: the table is not laid out, so it has no nodes.
            perf::layout(self, cx, RectP::wh(pane_l, y, pane_w, rest));
        } else {
            self.perf.leave();
            // The placeholder tiles at this size and look (composed again only when either changed).
            let hc = cx.tokens().high_contrast.then(|| {
                let c = &cx.tokens().color;
                HcColors {
                    window: c.bg.rgb,
                    window_text: c.fg_primary.rgb,
                    highlight: c.fill_selected.rgb,
                    highlight_text: c.fg_hot.rgb,
                    gray_text: c.fg_disabled.rgb,
                }
            });
            let px = cx.px(16).max(1) as u32;
            self.table.model_mut().set_art(px, hc);
            self.table.layout(cx, RectP::wh(pane_l, y, pane_w, rest));
            // Rows that came into view with the layout (the first one, a resize) ask too; the paint follows.
            if self.table.visible_rows() != self.asked_window {
                self.ask_rows(cx.px(16).clamp(16, 64) as u16);
            }
            let empty = self.table.model().len() == 0 && search::query_stands(&self.p.search);
            search::layout_empty(&mut self.p.search, cx, self.table.viewport(), empty);
        }
        let status = RectP::wh(pane_l, y + rest, pane_w, line);
        if self.notices.line_shown() {
            self.notices.line(cx, status);
        } else {
            self.chrome.layout_status(cx, status);
        }
        cx.set_toast_baseline(avail.h);
        // A modal dialog (About, the key sheet) covers the whole client and is laid out last.
        self.notices.layout_dialog(cx, RectP::wh(0, 0, w, avail.h));
        run::layout(self, cx, RectP::wh(0, 0, w, avail.h));
        avail
    }

    fn paint_parts(&self, cx: &mut PaintCx) {
        self.chrome.paint(cx);
        if self.v.read_error().is_some() {
            self.notices.paint_error_band(cx);
        }
        strip::paint(self, cx);
        band::paint(self, cx);
        order::on_paint_anim(&self.p.order, cx, self.table.model(), self.deps.options.get().density);
        if self.chrome.page() == Page::Performance {
            perf::paint(self, cx);
        } else {
            self.table.paint(cx);
            if self.table.model().len() == 0 && search::query_stands(&self.p.search) {
                search::paint_empty(&self.p.search, cx);
            }
        }
        if self.notices.line_shown() {
            self.notices.paint_line(cx);
        } else {
            self.chrome.paint_status(cx);
        }
        if self.chrome.page() != Page::Performance {
            order::paint_flash(&self.p.order, cx, &self.table);
        }
        self.notices.paint_dialog(cx);
        run::paint(self, cx);
        // The end of the first paint: the first-frame time.
        if self.first_paint.get().is_none() {
            self.first_paint.set(Some(sampling::ms_since_start()));
        }
    }

    /// The start of every event and data call: the density the options name, then (once, after the first paint) the
    /// first-frame time.
    fn begin_call(&mut self, cx: &mut EventCx) {
        more_menu::apply_density(self, cx);
        if self.first_paint_done {
            return;
        }
        let Some(ms) = self.first_paint.get() else {
            return;
        };
        self.first_paint_done = true;
        sampling::on_first_paint(cx, &self.deps.sampling, ms, self.table.model().len());
        show::on_first_paint(cx, &mut self.p.show, &self.deps.show);
    }

    fn route_event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        let now = cx.now_ms();
        // An open dialog takes every input first and keeps it from the window behind it.
        if self.notices.dialog_open() && (is_input(ev) || matches!(ev, Event::A11y(..))) {
            if let Some(id) = self.notices.dialog_event(cx, ev) {
                commands::dispatch(self, cx, id);
            }
            cx.consume();
            return Reply::None;
        }
        // Run new task's sheet takes every input while it is open, and what its list sends.
        if run::takes(self, ev) {
            run::event(self, cx, ev);
            cx.consume();
            return Reply::None;
        }
        if is_input(ev) {
            sampling::on_input(&self.deps.sampling, &mut self.ctl, now);
        }
        strip::on_pointer(self, cx, ev);
        perf::on_pointer(self, cx, ev);
        // Whether a menu was open when this event came (the command that opens one arrives as an event too).
        let menu_was_open = order::menu_open(&self.p.order);
        // Commands and timers of the app; keys and text the app takes before the widgets.
        let mut to_widgets = true;
        // Chords and the wheel the widgets would take for themselves (density; keys.rs).
        let list = if self.chrome.page() == Page::Performance { RectP::EMPTY } else { self.table.viewport() };
        let own = keys::own_command(ev, table_has_focus(cx), list);
        match ev {
            _ if own.is_some() => {
                cx.consume();
                if let Some(id) = own {
                    commands::dispatch(self, cx, id);
                }
            }
            Event::Command(id) if !id.is_kit() => {
                to_widgets = false;
                commands::dispatch(self, cx, *id);
            }
            Event::Timer(id) if !id.is_kit() => {
                to_widgets = false;
                match *id {
                    TIMER_SNAPSHOT_B => sampling::on_timer(cx, &self.deps.sampling, *id),
                    TIMER_STATE => state::on_timer(&self.deps.state),
                    TIMER_HOLD | TIMER_FRESH => {
                        order::on_timer(cx, &mut self.p.order, *id);
                        self.run_pipeline(cx, now);
                    }
                    TIMER_CLOSE_CHECK | TIMER_NOTES => {
                        actions::on_timer(cx, &mut self.p.actions, *id);
                        self.run_pipeline(cx, now);
                    }
                    show::TIMER_SHOW_FRONT => self.p.show.on_front_timer(),
                    _ => {}
                }
            }
            Event::Key { .. } if keys::page_chord(ev).is_some() => {
                cx.consume();
                if let Some(back) = keys::page_chord(ev) {
                    details::cycle_page(self, cx, back);
                }
            }
            Event::Key { key, down: true, .. } if *key == Key::ESC => {
                // The Esc cascade: the search, then the multi-selection; then the kit's (esc_closes).
                if search::on_esc(cx, &mut self.p.search, &mut self.chrome) {
                    order::note_query(&mut self.p.order);
                    self.run_pipeline(cx, now);
                    cx.consume();
                } else if self.chrome.field_focused(cx) && !self.notices.line_shown() {
                    // A second Esc in the empty field returns to the list (a notice takes its Esc first).
                    cx.set_focus(NodeId::new(TABLE, 0));
                    cx.consume();
                } else if selection::on_esc(cx, &mut self.table) {
                    cx.consume();
                }
            }
            Event::Key { .. } if perf::on_key(self, cx, ev) => cx.consume(),
            Event::Key { key, down, mods, .. } => {
                order::note_mods(&mut self.p.order, *mods);
                let to_table = table_has_focus(cx);
                let band_node = band::focus_node(self);
                let strip_node = self.strip.focus_node();
                if keys::on_key(cx, &mut self.p.keys, ev, &mut self.table, &self.chrome, strip_node, band_node) {
                    cx.consume();
                } else if *down && to_table && is_navigation(*key) {
                    order::note_list_key(&mut self.p.order, now);
                } else if let Some(out) = keys::space_out(cx, ev, &self.table) {
                    // Space does what Enter does on a section or a group: expand or collapse.
                    if grouped::on_table_out(cx, &mut self.p.grouped, &out, &self.deps.state) {
                        self.run_pipeline(cx, now);
                    }
                    cx.consume();
                }
            }
            Event::Text(c) if table_has_focus(cx) => {
                let before = self.p.search.query().to_string();
                if search::on_list_text(cx, &mut self.p.search, &mut self.chrome, *c) {
                    // A character that started a search filters at once; "/" only moved the focus.
                    if self.p.search.query() != before {
                        order::note_query(&mut self.p.order);
                        self.run_pipeline(cx, now);
                        // The new rows may take the focus back to the table: the field keeps it.
                        self.chrome.focus_field(cx);
                    }
                    cx.consume();
                }
            }
            _ => {}
        }
        if to_widgets && !cx.consumed() {
            // The notice line: its timer, Esc and its action.
            if let Some(id) = self.notices.line_event(cx, ev) {
                commands::dispatch(self, cx, id);
            }
        }
        if to_widgets && !cx.consumed() {
            // A pointer inside the table's viewport passes the click guard first.
            let gate = match ev {
                _ if order::swallows(&mut self.p.order, ev) => PointerGate::Swallow,
                Event::PointerMove { pos, .. } | Event::PointerDown { pos, .. } | Event::PointerUp { pos, .. }
                    if self.chrome.page() != Page::Performance && self.table.viewport().contains(*pos) =>
                {
                    order::on_pointer(cx, &mut self.p.order, ev, &self.table, now)
                }
                _ => PointerGate::Pass,
            };
            if gate == PointerGate::Swallow {
                cx.consume();
            } else {
                match cx.target().map(|t| t.owner()) {
                    Some(frame) if chrome::is_frame(frame) => match self.chrome.event(cx, ev) {
                        Some(ChromeOut::Command(id)) => commands::dispatch(self, cx, id),
                        Some(ChromeOut::ViewMenu(r)) => grouped::header_menu(cx, chrome::below(r), self.v.mode()),
                        Some(ChromeOut::Query(q)) => {
                            search::on_query(&mut self.p.search, &q);
                            order::note_query(&mut self.p.order);
                            self.run_pipeline(cx, now);
                        }
                        None => {}
                    },
                    Some(band::BAND) => {
                        if let Some(out) = self.p.band.event(cx, ev) {
                            band::on_out(self, cx, out);
                        }
                    }
                    Some(owner) if Strip::owns(owner) => strip::route(self, cx, ev),
                    Some(owner) if perf::owns(owner) => perf::route(self, cx, ev),
                    Some(NOTICES) => {
                        if self.notices.event(cx, ev).is_some() {
                            commands::dispatch(self, cx, commands::OPEN_WINDOWS_TM);
                        }
                    }
                    Some(search::CLEAR) => {
                        if search::on_clear_event(&mut self.p.search, cx, ev) {
                            search::clear(cx, &mut self.p.search, &mut self.chrome);
                            order::note_query(&mut self.p.order);
                            self.run_pipeline(cx, now);
                        }
                    }
                    Some(TABLE) => {
                        if let Some(out) = self.table.event(cx, ev) {
                            if let TableOut::SortRequested(col, dir) = &out {
                                if let Some(c) =
                                    rows::column_of(*col).filter(|c| *c != crate::model::view::ColumnId::Status)
                                {
                                    self.v.pin_sort(c, *dir == SortDir::Desc);
                                    self.run_pipeline(cx, now);
                                }
                            }
                            order::on_table_out(&mut self.p.order, &out, now);
                            if grouped::on_table_out(cx, &mut self.p.grouped, &out, &self.deps.state) {
                                self.run_pipeline(cx, now);
                            }
                            if out == TableOut::ColumnsChanged {
                                details::on_columns_changed(self);
                            }
                            actions::on_table_out(cx, &mut self.p.actions, &out, &self.table, &self.v, &self.deps);
                            selection::on_table_out(cx, &out, &mut self.table);
                        }
                    }
                    _ => {}
                }
            }
        }
        match ev {
            Event::WindowActive(on) => {
                self.ctl.active = *on;
                if !*on {
                    order::on_deactivate(&mut self.p.order);
                }
            }
            Event::PointerUp { .. } => order::note_button_up(&mut self.p.order),
            // Every menu ends with a pick or a close.
            Event::Command(_) | Event::ListPicked { .. } | Event::MenuClosed(_) if menu_was_open => {
                order::on_menu_closed(&mut self.p.order);
                self.p.band.on_menu_closed(cx);
            }
            Event::CloseRequested => return Reply::Close,
            _ => {}
        }
        Reply::None
    }

    fn route_data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        let now = cx.now_ms();
        let msg = match msg.downcast::<FrameReady>() {
            Ok(_) => {
                if self.v.pull(&self.deps.sampling) {
                    self.run_pipeline(cx, now);
                }
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<InjectFrame>() {
            Ok(f) => {
                self.v.push_frame(f.0);
                self.run_pipeline(cx, now);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<InjectCommand>() {
            Ok(c) => {
                commands::dispatch(self, cx, c.0);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<PresenceMsg>() {
            Ok(p) => {
                self.ctl.minimised = p.minimised;
                self.ctl.cloaked = p.cloaked;
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<DisplayPower>() {
            Ok(d) => {
                self.ctl.display_off = !d.0;
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<ResolverDone>() {
            Ok(m) => {
                if resolver::on_done(&mut self.p.names, *m) {
                    self.run_pipeline(cx, now);
                }
                return Reply::None;
            }
            Err(m) => m,
        };
        // The resolver starts once the window has its proxy (app::main, step 13); the screen keeps and stops it.
        let msg = match msg.downcast::<resolver::Started>() {
            Ok(s) => {
                if let Some(old) = self.deps.resolver.replace(s.0) {
                    old.stop();
                }
                self.ask_visible(cx);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<ProcInfoDone>() {
            Ok(_) => {
                // Without a reader (scenes) the book was set by hand: the rows are built again all the same.
                let changed = self.deps.procinfo.as_ref().is_none_or(|r| self.p.facts.take_from(r, Instant::now()));
                if changed {
                    self.p.band.note_facts();
                    self.run_pipeline(cx, now);
                }
                return Reply::None;
            }
            Err(m) => m,
        };
        // The reader starts with the resolver (app::main, step 13); the screen keeps and stops it.
        let msg = match msg.downcast::<procinfo::Started>() {
            Ok(s) => {
                if let Some(old) = self.deps.procinfo.replace(s.0) {
                    old.stop();
                }
                self.ask_visible(cx);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<ActionDone>() {
            Ok(m) => {
                actions::on_done(cx, &mut self.p.actions, *m);
                self.run_pipeline(cx, now);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<crate::app::launch::LaunchFailed>() {
            Ok(m) => {
                band::open_failed(self, cx, m.0);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<crate::app::launch::BrowseDone>() {
            Ok(m) => {
                run::on_browsed(self, cx, m.0);
                return Reply::None;
            }
            Err(m) => m,
        };
        let msg = match msg.downcast::<TuneDone>() {
            Ok(m) => {
                band::on_tune_done(self, cx, *m);
                self.run_pipeline(cx, now);
                return Reply::None;
            }
            Err(m) => m,
        };
        if msg.downcast::<StateDirty>().is_ok() {
            state::on_dirty(cx, &self.deps.state);
        }
        Reply::None
    }

    /// The end of every event and data call: the sampler's control, the toolbar's status, the held look.
    fn end_call(&mut self, cx: &mut EventCx) {
        show::pump(self, cx);
        let now = cx.now_ms();
        self.ctl.paused = self.v.paused();
        self.ctl.mode = self.v.mode();
        self.ctl.page = self.chrome.page();
        self.ctl.cells = strip::cells(self);
        self.ctl.machine_cpu_pct = self.v.machine_cpu_pct();
        self.ctl.windows_rows_visible = grouped::windows_rows_visible(&self.p.grouped, &self.v);
        let options = self.deps.options.get();
        if let Some(c) = sampling::sync(&self.deps.sampling, &self.ctl, &options, now) {
            self.chrome.set_status(cx, sampling::status(&c, self.deps.sampling.stats().slow));
        }
        // The table's inline action and context menu act here, with the whole screen; the order holds while a row is
        // in flight.
        actions::end_call(self, cx, now);
        band::sync(self, cx);
        if self.table.visible_rows() != self.asked_window {
            self.ask_visible(cx);
        }
        order::sync(cx, &mut self.p.order, now);
        let held = order::is_held(&self.p.order, now);
        self.chrome.set_held(cx, held);
        strip::sync_close(self, cx);
    }

    /// The processes and threads of the newest frame, and the apps while the grouped list is built.
    fn totals(&self) -> Totals {
        let rows = &self.v.procs().rows;
        let apps = (self.v.mode() == ViewMode::Grouped)
            .then(|| self.p.grouped.grouping().groups.iter().filter(|g| g.section == Section::Apps).count());
        Totals {
            apps,
            procs: rows.iter().filter(|r| r.key.pid != 0).count(),
            threads: rows.iter().map(|r| u64::from(r.threads)).sum(),
        }
    }

    /// Gives the window another way to reach the dock (a test's recorder).
    pub fn set_dock(&mut self, dock: std::sync::Arc<dyn crate::app::dock::DockLink>) {
        self.deps.dock = dock;
    }

    /// The sort the header shows: the chevron on the sorted column, in its direction.
    fn sync_sort_marks(&mut self, cx: &mut EventCx) {
        let s = self.v.sort();
        let dir = if s.descending { SortDir::Desc } else { SortDir::Asc };
        let marks = |c: &oled_ui::model::Column| (rows::column_of(c.id) == Some(s.column)).then_some(dir);
        if self.table.columns().iter().all(|c| c.sort == marks(c)) {
            return;
        }
        let mut cols = self.table.columns().to_vec();
        for c in &mut cols {
            c.sort = marks(c);
        }
        self.table.set_columns(cx, cols);
    }

    /// The rows on screen ask the resolver for their names and icons (visible first, each key once) and show what it
    /// has told them; a row whose icon arrived repaints.
    pub(crate) fn ask_visible(&mut self, cx: &mut EventCx) {
        let px = cx.px(16).clamp(16, 64) as u16;
        if self.ask_rows(px) {
            cx.damage(self.table.viewport());
        }
    }

    /// ask_visible without the repaint: true when a row's icon changed.
    fn ask_rows(&mut self, px: u16) -> bool {
        let window = self.table.visible_rows();
        self.asked_window = window.clone();
        // The rows on screen ask the process-facts reader too (the Status column, the roles, the Details columns).
        let keys = details::visible_keys(self.table.model(), window.clone());
        details::ask(&mut self.p.facts, self.deps.procinfo.as_ref(), &keys, self.chrome.page(), Instant::now());
        ask::visible(
            &self.v,
            self.p.grouped.grouping(),
            &mut self.p.names,
            self.table.model_mut(),
            window,
            self.deps.resolver.as_ref(),
            px,
        )
    }

    /// Rows from the view, in this order: merge, build by mode, filter, order, decorate, publish; then the parts that
    /// show the view's numbers.
    pub(crate) fn run_pipeline(&mut self, cx: &mut EventCx, now: u64) {
        self.rows.clear();
        self.v.merge(&self.deps);
        // While a query stands, Grouped and Tree are built open, so the filter finds every process as a row.
        let searching = search::query_stands(&self.p.search);
        self.p.grouped.set_query_open(searching);
        self.p.tree.set_query_open(searching);
        search::prepare(&self.v, &self.p.names, &mut self.p.search);
        // A process that left the snapshot leaves the reader's book.
        {
            let procs = self.v.procs();
            self.p.facts.retain_live(|k| procs.find(k).is_some());
        }
        if self.chrome.page() == Page::Details {
            details::build(&self.v, &self.p.names, &self.p.facts, &mut self.rows);
        } else {
            match self.v.mode() {
                ViewMode::List => list::build(&self.v, &self.p.names, &mut self.rows),
                ViewMode::Grouped => grouped::build(&self.v, &self.p.names, &mut self.p.grouped, &mut self.rows),
                ViewMode::Tree => tree::build(&self.v, &self.p.names, &mut self.p.tree, &mut self.rows),
            }
        }
        search::filter(&self.v, &mut self.p.search, &mut self.rows);
        self.chrome.set_count(cx, search::count(&self.p.search));
        search::sync_empty(&mut self.p.search, cx);
        self.chrome.set_totals(cx, self.totals());
        order::apply(&self.v, &mut self.p.order, &mut self.rows, now);
        self.v.set_ended(order::ghost_names(&self.p.order));
        self.p.actions.set_flat(self.chrome.page() == Page::Details);
        actions::note_groups(&mut self.p.actions, self.p.grouped.grouping());
        actions::decorate(&self.v, &mut self.p.actions, &mut self.rows, now);
        details::refit(self, cx);
        strip::sync(self, cx);
        perf::sync(self, cx);
        // The facts the rows show beyond the sample, published with them.
        let mut extras = std::mem::take(&mut self.p.details.extras);
        details::fill_extras(&self.v, &self.p.facts, &self.rows, self.chrome.page(), &mut extras);
        self.table.model_mut().set_extras(&mut extras);
        let cmd_shown = self.table.columns().iter().any(|c| c.id == rows::COL_COMMAND_LINE && c.visible);
        self.table.model_mut().set_row_tips(cmd_shown);
        extras.clear();
        self.p.details.extras = extras;
        self.v.publish(cx, &mut self.table, &mut self.rows);
        self.sync_sort_marks(cx);
        self.ask_visible(cx);
        selection::keep_one_section(cx, &mut self.table);
        self.notices.set_error(cx, self.v.read_error());
    }
}

impl Screen for TasksScreen {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.layout_parts(cx, avail)
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.paint_parts(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.begin_call(cx);
        let reply = self.route_event(cx, ev);
        self.end_call(cx);
        reply
    }

    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        self.begin_call(cx);
        let reply = self.route_data(cx, msg);
        self.end_call(cx);
        reply
    }

    fn copy_data(&mut self, cx: &mut EventCx, tag: usize, bytes: &[u8]) -> bool {
        self.begin_call(cx);
        let taken = show::on_copy_data(cx, &mut self.p.show, &mut self.table, &self.v, tag, bytes);
        self.end_call(cx);
        taken
    }

    fn app_message(&mut self, cx: &mut EventCx, msg: u32, wparam: usize, lparam: isize) -> Reply {
        let _ = lparam;
        self.begin_call(cx);
        let reply = updated::on_message(cx, &mut self.p.updated, &mut self.notices, msg, wparam);
        self.end_call(cx);
        reply
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

impl Drop for TasksScreen {
    /// Stops the sampler and the resolver and writes the state.
    fn drop(&mut self) {
        std::mem::replace(&mut self.deps.sampling, Sampling::inert()).stop();
        if let Some(r) = self.deps.resolver.take() {
            r.stop();
        }
        if let Some(r) = self.deps.procinfo.take() {
            r.stop();
        }
        self.deps.state.flush();
    }
}

/// A pointer, key, text, input method or wheel input (the idle rule's last input).
pub(super) fn is_input(ev: &Event) -> bool {
    matches!(
        ev,
        Event::PointerMove { .. }
            | Event::PointerDown { .. }
            | Event::PointerUp { .. }
            | Event::Click { .. }
            | Event::DragStart { .. }
            | Event::DragMove { .. }
            | Event::DragEnd { .. }
            | Event::Wheel { .. }
            | Event::Key { .. }
            | Event::Text(_)
            | Event::Ime(_)
    )
}

/// Up, Down, PgUp, PgDn, Home, End.
fn is_navigation(k: Key) -> bool {
    [Key::UP, Key::DOWN, Key::PAGE_UP, Key::PAGE_DOWN, Key::HOME, Key::END].contains(&k)
}

fn table_has_focus(cx: &EventCx) -> bool {
    cx.focused().is_some_and(|f| f.owner() == TABLE)
}
