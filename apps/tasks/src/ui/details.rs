//! The Details page: the same table as Processes, flat, with the columns of a task manager's details list (user,
//! image, priority, threads, handles, session, command line, path) and a chooser for them. This file holds the page's
//! columns and their saved form, the facts the rows show beyond the sample (the reader's answers, the roles of an
//! app's members), the sort by those columns, the hand-over between the two pages and the chooser menu. The routing
//! stays in screen.rs.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use oled_shellmodel::identity::key_from_exe_path;
use oled_sys::i18n::S;
use oled_sysmon::ProcKey;
use oled_ui::model::{Align, ColId, Column, ListModel, RowKey, ScrollTo, Selection, SortDir};
use oled_ui::tokens::{COL_MIN_W, RES_CPU, RES_MEM};
use oled_ui::{Anchor, CommandId, EventCx, Ink, MenuItem, RectP, UiLang};

use super::band::{self, Level};
use super::commands::{self, PAGE_DETAILS, PAGE_PROCESSES};
use super::list;
use super::order;
use super::rows::{
    self, Extra, Fact, RowEntry, RowKind, TasksTable, COL_COMMAND_LINE, COL_CPU, COL_HANDLES, COL_IMAGE, COL_MEMORY,
    COL_NAME, COL_PATH, COL_PID, COL_PRIORITY, COL_SESSION, COL_STATUS, COL_THREADS, COL_USER,
};
use super::screen::TasksScreen;
use super::search;
use super::view::{SortState, View};
use crate::app::exec::tune::{Class, PriorityClass};
use crate::app::options::ColumnPref;
use crate::app::procinfo::{Facts, Job, Known, ProcInfo, ProcInfoBook};
use crate::app::resolver::NameBook;
use crate::model::classify::ImagePath;
use crate::model::group::IdentityId;
use crate::model::view::{ColumnId, Page, ViewMode};
use crate::strings::{k, t};

/// One column of the page: its saved id, its place in the table and its sizes (logical px).
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub id: &'static str,
    pub col: ColId,
    pub title: S,
    pub desc: Option<S>,
    pub width: i32,
    pub min: i32,
    pub visible: bool,
    pub flex: bool,
    pub align: Align,
    /// The first click on the header sorts this way.
    pub first: SortDir,
}

const fn spec(id: &'static str, col: ColId, title: S, width: i32, min: i32, visible: bool, align: Align) -> Spec {
    Spec { id, col, title, desc: None, width, min, visible, flex: false, align, first: SortDir::Asc }
}

/// Every column, in the order of a first start: the shown ones, then the ones the chooser can add.
pub const SPECS: [Spec; 13] = [
    Spec { flex: true, ..spec("name", COL_NAME, k::TASKS_COL_NAME, 200, 200, true, Align::Start) },
    Spec { first: SortDir::Desc, ..spec("pid", COL_PID, k::TASKS_COL_PID, 72, 48, true, Align::End) },
    spec("status", COL_STATUS, k::TASKS_COL_STATUS, 124, 96, true, Align::Start),
    Spec {
        desc: Some(k::TASKS_COL_USER_DESC),
        ..spec("user", COL_USER, k::TASKS_COL_USER, 140, 60, true, Align::Start)
    },
    Spec {
        first: SortDir::Desc,
        desc: Some(k::TASKS_COL_CPU_DESC),
        ..spec("cpu", COL_CPU, k::TASKS_COL_CPU, 80, 48, true, Align::Decimal)
    },
    Spec {
        first: SortDir::Desc,
        desc: Some(k::TASKS_COL_MEMORY_DESC),
        ..spec("memory", COL_MEMORY, k::TASKS_COL_MEMORY, 100, 48, true, Align::Decimal)
    },
    Spec {
        desc: Some(k::TASKS_COL_IMAGE_DESC),
        ..spec("image", COL_IMAGE, k::TASKS_COL_IMAGE, 160, 80, true, Align::Start)
    },
    Spec {
        first: SortDir::Desc,
        ..spec("priority", COL_PRIORITY, k::TASKS_COL_PRIORITY, 110, 60, false, Align::Start)
    },
    Spec { first: SortDir::Desc, ..spec("threads", COL_THREADS, k::TASKS_COL_THREADS, 72, 48, false, Align::End) },
    Spec { first: SortDir::Desc, ..spec("handles", COL_HANDLES, k::TASKS_COL_HANDLES, 80, 48, false, Align::End) },
    Spec { first: SortDir::Desc, ..spec("session", COL_SESSION, k::TASKS_COL_SESSION, 72, 48, false, Align::End) },
    spec("command_line", COL_COMMAND_LINE, k::TASKS_COL_COMMAND_LINE, 320, 100, false, Align::Start),
    spec("path", COL_PATH, k::TASKS_COL_PATH, 280, 100, false, Align::Start),
];

/// The widest a column may be saved.
const MAX_WIDTH: i32 = 2000;

/// The first of the commands that switch one column of the chooser (SPECS order; the name has none).
pub const COLUMN_TOGGLE_BASE: u32 = 100;

/// The command of the chooser's entry for `SPECS[i]`.
pub fn toggle_command(i: usize) -> CommandId {
    CommandId(COLUMN_TOGGLE_BASE + i as u32)
}

/// The place of a chooser command in SPECS.
pub fn toggle_index(id: CommandId) -> Option<usize> {
    let i = id.0.checked_sub(COLUMN_TOGGLE_BASE)? as usize;
    (i > 0 && i < SPECS.len()).then_some(i)
}

fn spec_of_col(c: ColId) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.col == c)
}

fn column_of_spec(s: &Spec, lang: UiLang, width: i32, visible: bool) -> Column {
    Column {
        id: s.col,
        title: t(lang, s.title),
        width: width.clamp(s.min, MAX_WIDTH),
        min: s.min,
        flex: s.flex,
        align: s.align,
        sort: None,
        first_sort: s.first,
        visible: visible || s.col == COL_NAME,
        hideable: s.col != COL_NAME,
        tip: s.desc.map(|d| t(lang, d)),
    }
}

/// The page's columns from the saved ones: the saved order first (an unknown id and a repeated one are ignored), then
/// every column the file did not name, as a first start has it. The name is always shown.
pub fn columns(lang: UiLang, prefs: &[ColumnPref]) -> Vec<Column> {
    let mut out: Vec<Column> = Vec::with_capacity(SPECS.len());
    for p in prefs {
        let Some(s) = SPECS.iter().find(|s| s.id == p.id) else { continue };
        if out.iter().any(|c| c.id == s.col) {
            continue;
        }
        out.push(column_of_spec(s, lang, p.width, p.visible));
    }
    for s in &SPECS {
        if !out.iter().any(|c| c.id == s.col) {
            out.push(column_of_spec(s, lang, s.width, s.visible));
        }
    }
    out
}

/// Narrows the columns so that they fit `total` logical px: the others toward their minimum, then the name toward the
/// least it may have, then every column to the kit's floor. Widens the name's minimum back when there is room. True when
/// a column changed. The table has no horizontal scroll, so a column that does not fit would be cut at the edge.
pub fn fit_columns(cols: &mut [Column], total: i32) -> bool {
    let before: Vec<(i32, i32)> = cols.iter().map(|c| (c.width, c.min)).collect();
    let floor = |c: &Column| c.min.max(COL_MIN_W);
    let name_min = SPECS[0].min;
    if let Some(f) = cols.iter_mut().find(|c| c.visible && c.flex) {
        f.min = name_min;
    }
    // The widest columns give first: every column is cut to one level, as low as the room asks (never under its own
    // minimum), so the figures keep the width they need while a command line or a path narrows.
    let budget = total - name_min;
    let at = |cols: &[Column], level: i32| -> i32 {
        cols.iter().filter(|c| c.visible && !c.flex).map(|c| c.width.min(level).max(floor(c))).sum()
    };
    let widest = cols.iter().filter(|c| c.visible && !c.flex).map(|c| c.width).max().unwrap_or(0);
    let (mut lo, mut hi) = (0, widest);
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if at(cols, mid) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    for c in cols.iter_mut().filter(|c| c.visible && !c.flex) {
        c.width = c.width.min(lo).max(c.min.max(COL_MIN_W));
    }
    // Every column is at its floor and still too wide: the name gives what is left of its own minimum.
    let over = at(cols, widest) + name_min - total;
    if over > 0 {
        if let Some(f) = cols.iter_mut().find(|c| c.visible && c.flex) {
            f.min = (f.min - over).max(COL_MIN_W);
        }
    }
    before != cols.iter().map(|c| (c.width, c.min)).collect::<Vec<_>>()
}

/// Fits the shown columns to the width the list has now (a column just added, a window made narrower).
pub fn refit(s: &mut TasksScreen, cx: &mut EventCx) {
    let total = cx.scale().logical(s.table.viewport().w());
    if s.chrome.page() != Page::Details || total <= 0 {
        return;
    }
    let mut cols = s.table.columns().to_vec();
    if fit_columns(&mut cols, total) {
        s.table.set_columns(cx, cols);
        cx.relayout();
    }
}

/// The saved form of the table's columns.
pub fn prefs_of(cols: &[Column]) -> Vec<ColumnPref> {
    cols.iter()
        .filter_map(|c| {
            let s = spec_of_col(c.id)?;
            Some(ColumnPref { id: s.id.to_string(), width: c.width, visible: c.visible })
        })
        .collect()
}

/// The hue squares of the header: CPU and Memory.
fn legends() -> Vec<(ColId, Ink)> {
    vec![
        (COL_CPU, Ink::solid(RES_CPU.0, RES_CPU.1, RES_CPU.2)),
        (COL_MEMORY, Ink::solid(RES_MEM.0, RES_MEM.1, RES_MEM.2)),
    ]
}

// ------------------------------------------------------------------ the roles of an app's members

/// The role words of the processes of a browser-like app, by the value of their "--type=" switch; nothing else is
/// guessed.
const ROLES: [(&str, S); 4] = [
    ("gpu-process", k::TASKS_ROLE_GPU),
    ("renderer", k::TASKS_ROLE_RENDERER),
    ("utility", k::TASKS_ROLE_UTILITY),
    ("crashpad-handler", k::TASKS_ROLE_CRASHPAD),
];

/// The role a command line names: its "--type=" switch, when its value is one of the four known.
pub fn role_of(command_line: &str) -> Option<S> {
    let value = command_line.split_whitespace().find_map(|w| w.strip_prefix("--type="))?;
    let value = value.trim_matches('"');
    ROLES.iter().find(|(v, _)| *v == value).map(|(_, s)| *s)
}

// ------------------------------------------------------------------ the facts of the rows

/// The level a priority class stands for.
pub fn level_of_class(c: Class) -> Level {
    match c {
        Class::Level(l) => Level::Set(l),
        Class::Realtime => Level::Realtime,
    }
}

/// The place of a level in the order of priority (the sort).
fn rank(l: Level) -> u64 {
    match l {
        Level::Set(PriorityClass::Idle) => 1,
        Level::Set(PriorityClass::BelowNormal) => 2,
        Level::Set(PriorityClass::Normal) => 3,
        Level::Set(PriorityClass::AboveNormal) => 4,
        Level::Set(PriorityClass::High) => 5,
        Level::Realtime => 6,
    }
}

fn fact_of(known: Option<&Known>, pick: impl Fn(&Facts) -> Option<Arc<str>>) -> Fact {
    match known {
        Some(Known::Facts(f)) => pick(f).map_or(Fact::Unknown, Fact::Is),
        Some(Known::NotAvailable) => Fact::Unknown,
        _ => Fact::Pending,
    }
}

/// The facts of the process rows. On Processes only what the Status column and the role words need, and only for a row
/// that has some; on Details everything the columns show, for every process row.
pub fn fill_extras(v: &View, book: &ProcInfoBook, rows: &[RowEntry], page: Page, out: &mut HashMap<RowKey, Extra>) {
    out.clear();
    let details = page == Page::Details;
    for e in rows {
        let RowKind::Proc(pk) = e.kind else { continue };
        let known = book.get(pk);
        let eco = book.efficiency(pk);
        let command_line = fact_of(known, |f| f.command_line.as_deref().map(Arc::from));
        let member = v.mode() != ViewMode::Grouped || e.depth > 0;
        let role = if details || !member {
            None
        } else {
            match &command_line {
                Fact::Is(c) => role_of(c),
                _ => None,
            }
        };
        if !details {
            if eco.is_some() || role.is_some() {
                out.insert(e.key, Extra { eco, role, ..Extra::default() });
            }
            continue;
        }
        let row = v.procs().find(pk);
        let mut image = String::new();
        if pk.pid != 0 {
            v.proc_name(pk, &mut image);
        }
        let path = match v.frame().paths.get(pk) {
            Some(ImagePath::Path(p)) => Some(p.clone()),
            _ => None,
        };
        let level = book.class(pk).map(level_of_class).or_else(|| row.and_then(|r| band::level_of(r.base_prio)));
        out.insert(
            e.key,
            Extra {
                image,
                user: fact_of(known, |f| f.user.clone()),
                command_line,
                path,
                level,
                threads: row.map_or(0, |r| r.threads),
                handles: row.map_or(0, |r| r.handles),
                session: row.map_or(0, |r| r.session),
                eco,
                role: None,
            },
        );
    }
}

// ------------------------------------------------------------------ the rows of the page

/// What a column sorts by: a number, or a text compared without case.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Num(u64),
    Text(String),
}

fn sort_key(c: ColumnId, x: &Extra) -> Option<SortKey> {
    let text = |s: &str| (!s.is_empty()).then(|| SortKey::Text(s.to_lowercase()));
    let fact = |f: &Fact| match f {
        Fact::Is(s) => text(s),
        _ => None,
    };
    match c {
        ColumnId::User => fact(&x.user),
        ColumnId::CommandLine => fact(&x.command_line),
        ColumnId::Image => text(&x.image),
        ColumnId::Path => x.path.as_deref().and_then(text),
        ColumnId::Priority => x.level.map(|l| SortKey::Num(rank(l))),
        ColumnId::Threads => Some(SortKey::Num(u64::from(x.threads))),
        ColumnId::Handles => Some(SortKey::Num(u64::from(x.handles))),
        ColumnId::Session => Some(SortKey::Num(u64::from(x.session))),
        _ => None,
    }
}

/// Whether the page itself sorts by `c` (the others are the list's).
fn is_detail_sort(c: ColumnId) -> bool {
    matches!(
        c,
        ColumnId::User
            | ColumnId::CommandLine
            | ColumnId::Image
            | ColumnId::Path
            | ColumnId::Priority
            | ColumnId::Threads
            | ColumnId::Handles
            | ColumnId::Session
    )
}

/// A stable sort of `rows` by one of the page's own columns; a row with no value goes last, whatever the direction.
fn sort_by_extra(rows: &mut [RowEntry], extras: &HashMap<RowKey, Extra>, c: ColumnId, descending: bool) {
    let mut keyed: Vec<(Option<SortKey>, usize)> =
        rows.iter().enumerate().map(|(i, r)| (extras.get(&r.key).and_then(|x| sort_key(c, x)), i)).collect();
    keyed.sort_by(|a, b| match (&a.0, &b.0) {
        (Some(x), Some(y)) => {
            let o = x.cmp(y);
            (if descending { o.reverse() } else { o }).then(a.1.cmp(&b.1))
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    });
    let mut taken: Vec<Option<RowEntry>> = rows.iter().cloned().map(Some).collect();
    for (slot, (_, i)) in rows.iter_mut().zip(keyed) {
        if let Some(r) = taken[i].take() {
            *slot = r;
        }
    }
}

/// The name of the app a process shows a window for, as its group is named on Processes; None for a process with no
/// window or an app the resolver has not named yet.
fn app_name(v: &View, names: &NameBook, pk: ProcKey) -> Option<String> {
    let frame = v.frame();
    let w = frame.windows.iter().find(|w| w.owner == pk)?;
    let key = match names.identity(w.hwnd, w.owner.pid) {
        Some(i) => i.key.clone(),
        None => match frame.paths.get(pk) {
            Some(ImagePath::Path(p)) => key_from_exe_path(p),
            _ => return None,
        },
    };
    let id = IdentityId(v.intern(&key));
    names.name_of_identity(id, &key).map(str::to_string)
}

/// The rows of the page: every process of the newest frame, flat, with the name of its program and no tail, in the
/// order of the sort.
pub fn build(v: &View, names: &NameBook, book: &ProcInfoBook, rows: &mut Vec<RowEntry>) {
    v.clear_decor();
    let start = rows.len();
    let hung = list::hung_owners(v);
    for (i, p) in v.procs().rows.iter().enumerate() {
        let e = v.proc_entry(p);
        let mut decor = list::named_decor(v, names, i, p, &hung);
        decor.tail.clear();
        if let Some(app) = app_name(v, names, p.key) {
            decor.head = app;
        }
        v.set_decor(e.key, decor);
        rows.push(e);
    }
    let sort = v.sort();
    let slice = rows.get_mut(start..).unwrap_or(&mut []);
    list::sort_rows(v, slice);
    if is_detail_sort(sort.column) {
        let mut extras = HashMap::new();
        fill_extras(v, book, slice, Page::Details, &mut extras);
        sort_by_extra(slice, &extras, sort.column, sort.descending);
    }
}

// ------------------------------------------------------------------ what the reader is asked

/// The processes of the rows of `window` (the ones on screen), never the idle process.
pub fn visible_keys(model: &TasksTable, window: Range<usize>) -> Vec<ProcKey> {
    let end = window.end.min(model.rows.len());
    model.rows[window.start.min(end)..end]
        .iter()
        .filter_map(|r| match r.kind {
            RowKind::Proc(pk) if pk.pid != 0 => Some(pk),
            _ => None,
        })
        .collect()
}

/// Asks the reader for the rows on screen (it sends only what it does not know, visible rows first); nothing on a page
/// that shows no process rows, nothing before the reader started.
pub fn ask(book: &mut ProcInfoBook, reader: Option<&ProcInfo>, keys: &[ProcKey], page: Page, now: Instant) {
    let Some(reader) = reader else { return };
    if !matches!(page, Page::Processes | Page::Details) || keys.is_empty() {
        return;
    }
    let jobs: Vec<Job> = book.jobs_for(keys, true, now);
    let dropped = reader.request(&jobs, true);
    book.not_waiting(&dropped);
}

// ------------------------------------------------------------------ the pages

/// The state of the page.
pub struct DetailsState {
    /// The facts of the rows, as the last pass built them.
    pub extras: HashMap<RowKey, Extra>,
    /// The sort of the page that is not shown (each page keeps its own).
    other_sort: SortState,
    /// The Processes view while Details is shown (Details is a flat list).
    saved_mode: ViewMode,
    /// The Altro button's plate, where the chooser opens.
    more: RectP,
}

impl Default for DetailsState {
    fn default() -> DetailsState {
        DetailsState {
            extras: HashMap::new(),
            other_sort: SortState { column: ColumnId::Cpu, descending: true, auto: false },
            saved_mode: ViewMode::Grouped,
            more: RectP::EMPTY,
        }
    }
}

impl DetailsState {
    /// Where the band's Altro button is (the chooser opens under it).
    pub fn set_more(&mut self, r: RectP) {
        self.more = r;
    }
}

/// Shows `to`: the head, the columns, the view and the sort of that page, then the rows.
pub fn switch_page(s: &mut TasksScreen, cx: &mut EventCx, to: Page) {
    let from = s.chrome.page();
    if from == to {
        return;
    }
    s.chrome.set_page(cx, to);
    s.chrome.head_mut().set_view_choice(to == Page::Processes);
    let flat = to == Page::Details;
    if flat != (from == Page::Details) {
        let mine = s.v.sort();
        s.v.pin_sort(s.p.details.other_sort.column, s.p.details.other_sort.descending);
        s.p.details.other_sort = mine;
        if flat {
            s.p.details.saved_mode = s.v.mode();
            s.v.set_mode(ViewMode::List);
        } else {
            s.v.set_mode(s.p.details.saved_mode);
        }
        s.v.set_fixed_columns(flat);
        apply_columns(s, cx, flat);
    }
    // The other page's held and remembered order is not this page's: the rows come in the order of the sort.
    s.p.order = order::OrderGlue::default();
    let now = cx.now_ms();
    s.run_pipeline(cx, now);
}

fn apply_columns(s: &mut TasksScreen, cx: &mut EventCx, details: bool) {
    let lang = s.deps.lang;
    if details {
        let cols = columns(lang, &s.deps.options.get().details_columns);
        s.table.set_columns(cx, cols);
        s.table.set_legends(legends());
    } else {
        s.table.set_columns(cx, rows::columns(lang));
        let mut l = legends();
        l.push((
            rows::COL_IO,
            Ink::solid(oled_ui::tokens::RES_DISK.0, oled_ui::tokens::RES_DISK.1, oled_ui::tokens::RES_DISK.2),
        ));
        s.table.set_legends(l);
    }
    cx.relayout();
}

/// PAGE_PROCESSES and PAGE_DETAILS (Performance has no page yet).
pub fn on_page_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    let to = match id {
        PAGE_PROCESSES => Page::Processes,
        PAGE_DETAILS => Page::Details,
        _ => return,
    };
    if super::pages::entry(to).built {
        switch_page(s, cx, to);
    }
}

/// Ctrl+Tab and Ctrl+Shift+Tab: the next or previous built page.
pub fn cycle_page(s: &mut TasksScreen, cx: &mut EventCx, back: bool) {
    let to = super::pages::cycle(&super::pages::built(), s.chrome.page(), back);
    switch_page(s, cx, to);
}

/// The process a row of Processes stands for when it is opened on the Details page: the one owning a window, else the
/// first of its members.
pub fn main_of(s: &TasksScreen, members: &[ProcKey]) -> Option<ProcKey> {
    let first = members.first().copied()?;
    Some(s.v.frame().windows.iter().find(|w| members.contains(&w.owner)).map_or(first, |w| w.owner))
}

/// "Go to details": the Details page with `target` selected and in view. A search that hides the process is cleared.
pub fn go_to(s: &mut TasksScreen, cx: &mut EventCx, target: Option<ProcKey>) {
    switch_page(s, cx, Page::Details);
    let Some(pk) = target else { return };
    let key = rows::proc_key(pk);
    if s.table.model().row_of(key).is_none() && search::query_stands(&s.p.search) {
        search::clear(cx, &mut s.p.search, &mut s.chrome);
        order::note_query(&mut s.p.order);
        let now = cx.now_ms();
        s.run_pipeline(cx, now);
    }
    if s.table.model().row_of(key).is_some() {
        s.table.set_selection(cx, Selection::Single(key));
        s.table.set_focused(cx, key, ScrollTo::Center);
    }
}

// ------------------------------------------------------------------ the chooser and the saved columns

/// Writes the table's columns to tasks.json (the order, the widths, what is shown).
pub fn save_columns(s: &TasksScreen) {
    let prefs = prefs_of(s.table.columns());
    super::more_menu::set_option(s, move |o| o.details_columns = prefs.clone());
}

/// The table says its columns changed (a resize, a move, the header menu): on this page they are saved.
pub fn on_columns_changed(s: &mut TasksScreen) {
    if s.chrome.page() == Page::Details {
        save_columns(s);
    }
}

/// The chooser's entries: every column but the name, checked while shown; the last one shown cannot be hidden.
pub fn chooser_items(cols: &[Column], lang: UiLang) -> Vec<MenuItem> {
    let shown = cols.iter().filter(|c| c.visible).count();
    SPECS
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.col != COL_NAME)
        .map(|(i, sp)| {
            let on = cols.iter().find(|c| c.id == sp.col).is_some_and(|c| c.visible);
            MenuItem::Custom {
                id: toggle_command(i),
                label: t(lang, sp.title),
                glyph: None,
                chord: None,
                enabled: !(on && shown <= 1),
                checked: Some(on),
                note: None,
                danger: false,
            }
        })
        .collect()
}

/// The band's "Columns...": the chooser under the Altro button.
pub fn open_chooser(s: &mut TasksScreen, cx: &mut EventCx) {
    if s.chrome.page() != Page::Details {
        return;
    }
    let items = chooser_items(s.table.columns(), cx.lang());
    order::note_menu_open(&mut s.p.order);
    // The Altro button's plate; before it was ever opened (a scene, a test) the list's top left.
    let anchor = if s.p.details.more.is_empty() {
        let vp = s.table.viewport();
        Anchor::Point(oled_ui::PointP { x: vp.l, y: vp.t })
    } else {
        Anchor::Below(s.p.details.more)
    };
    cx.open_menu(items, anchor);
}

/// A chooser entry was picked: that column is shown or hidden, and the columns are saved.
pub fn toggle_column(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    let Some(i) = toggle_index(id) else { return };
    let col = SPECS[i].col;
    let mut cols = s.table.columns().to_vec();
    let shown = cols.iter().filter(|c| c.visible).count();
    let Some(c) = cols.iter_mut().find(|c| c.id == col) else { return };
    if c.visible && shown <= 1 {
        return;
    }
    c.visible = !c.visible;
    let total = cx.scale().logical(s.table.viewport().w());
    if total > 0 {
        fit_columns(&mut cols, total);
    }
    s.table.set_columns(cx, cols);
    cx.relayout();
    save_columns(s);
}

/// COLUMNS and the chooser's entries.
pub fn on_command(s: &mut TasksScreen, cx: &mut EventCx, id: CommandId) {
    if id == commands::COLUMNS {
        open_chooser(s, cx);
    } else {
        toggle_column(s, cx, id);
    }
}

/// Whether a page shows the command band.
pub fn hosts_band(page: Page) -> bool {
    matches!(page, Page::Processes | Page::Details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::UiLang;

    fn pref(id: &str, width: i32, visible: bool) -> ColumnPref {
        ColumnPref { id: id.to_string(), width, visible }
    }

    fn ids(cols: &[Column]) -> Vec<&'static str> {
        cols.iter().filter_map(|c| spec_of_col(c.id)).map(|s| s.id).collect()
    }

    #[test]
    fn the_columns_fit_a_width_and_the_widest_give_first() {
        let mut cols = columns(UiLang::EN, &[]);
        for c in cols.iter_mut().filter(|c| matches!(c.id, COL_PRIORITY | COL_COMMAND_LINE | COL_PATH)) {
            c.visible = true;
        }
        let width_of = |cols: &[Column], id| cols.iter().find(|c| c.id == id).map_or(0, |c| c.width);
        let total_of = |cols: &[Column]| -> i32 {
            cols.iter().filter(|c| c.visible).map(|c| if c.flex { c.min } else { c.width.max(c.min) }).sum()
        };
        assert!(total_of(&cols) > 1000);
        let (cpu, pid) = (width_of(&cols, COL_CPU), width_of(&cols, COL_PID));
        assert!(fit_columns(&mut cols, 1000));
        assert!(total_of(&cols) <= 1000, "{}", total_of(&cols));
        assert_eq!((width_of(&cols, COL_CPU), width_of(&cols, COL_PID)), (cpu, pid), "the figures keep their width");
        assert!(width_of(&cols, COL_PATH) < 280 && width_of(&cols, COL_COMMAND_LINE) < 320);
        // Room again: nothing changes, and the name has its minimum back.
        assert!(!fit_columns(&mut cols, 2000));
        // Hopelessly narrow: every column at its floor, the name below its own minimum, nothing drawn past the edge.
        assert!(fit_columns(&mut cols, 520));
        let at_floor = cols.iter().filter(|c| c.visible && !c.flex).all(|c| c.width <= c.min.max(COL_MIN_W));
        assert!(total_of(&cols) <= 520 || at_floor);
    }

    #[test]
    fn a_first_start_has_the_designed_columns() {
        let cols = columns(UiLang::EN, &[]);
        assert_eq!(
            ids(&cols),
            [
                "name",
                "pid",
                "status",
                "user",
                "cpu",
                "memory",
                "image",
                "priority",
                "threads",
                "handles",
                "session",
                "command_line",
                "path"
            ]
        );
        let shown: Vec<_> = cols.iter().filter(|c| c.visible).map(|c| c.width).collect();
        assert_eq!(shown, [200, 72, 124, 140, 80, 100, 160]);
        let hidden: Vec<_> = cols.iter().filter(|c| !c.visible).map(|c| c.width).collect();
        assert_eq!(hidden, [110, 72, 80, 72, 320, 280]);
        assert!(cols[0].flex && cols[0].min == 200 && !cols[0].hideable);
        assert!(cols[1..].iter().all(|c| c.hideable && !c.flex));
    }

    #[test]
    fn saved_columns_come_back_as_they_were_saved() {
        let first = columns(UiLang::EN, &[]);
        assert_eq!(columns(UiLang::EN, &prefs_of(&first)), first, "what a first start saves reads back the same");
        let mut moved = first.clone();
        moved.swap(1, 6);
        moved[7].visible = true;
        moved[2].width = 150;
        let prefs = prefs_of(&moved);
        let back = columns(UiLang::EN, &prefs);
        assert_eq!(back, moved);
        assert_eq!(ids(&back)[..2], ["name", "image"]);
    }

    #[test]
    fn what_the_file_gets_wrong_is_ignored() {
        let prefs = [
            pref("path", 300, true),
            pref("from-a-later-version", 10, true),
            pref("path", 999, false),
            pref("name", 5, false),
            pref("user", 100_000, true),
        ];
        let cols = columns(UiLang::EN, &prefs);
        assert_eq!(cols.len(), SPECS.len(), "every column once");
        assert_eq!(ids(&cols)[..3], ["path", "name", "user"], "the saved order first");
        assert_eq!((cols[0].width, cols[0].visible), (300, true), "the first entry of a repeated id wins");
        assert!(cols[1].visible, "the name is always shown");
        assert_eq!(cols[1].width, 200, "and never narrower than its minimum");
        assert_eq!(cols[2].width, MAX_WIDTH);
        assert!(
            cols.iter().find(|c| c.id == COL_IMAGE).is_some_and(|c| c.visible),
            "a column the file does not name has its default"
        );
    }

    #[test]
    fn roles_are_read_only_from_a_type_switch_and_only_the_four() {
        let words = |c: &str| role_of(c).map(|s| t(UiLang::EN, s).to_string());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            words("\"C:\\Apps\\Quill\\quill.exe\" --type=gpu-process --field-trial-handle=1"),
            some("GPU process")
        );
        assert_eq!(words("quill.exe --type=renderer --lang=it"), some("web pages"));
        assert_eq!(words("quill.exe --type=utility --utility-sub-type=network.mojom.NetworkService"), some("service"));
        assert_eq!(words("quill.exe --type=crashpad-handler /prefetch:7"), some("error reporting"));
        assert_eq!(words("quill.exe --type=zygote"), None, "an unknown value is not guessed");
        assert_eq!(words("quill.exe --renderer --utility"), None, "no type switch, no role");
        assert_eq!(words("quill.exe"), None);
        assert_eq!(words("quill.exe --subtype=renderer"), None, "only the switch itself");
    }

    #[test]
    fn the_chooser_lists_every_column_but_the_name() {
        let cols = columns(UiLang::EN, &[]);
        let items = chooser_items(&cols, UiLang::EN);
        assert_eq!(items.len(), SPECS.len() - 1);
        let checked: Vec<bool> = items
            .iter()
            .filter_map(|m| match m {
                MenuItem::Custom { checked, .. } => *checked,
                _ => None,
            })
            .collect();
        assert_eq!(checked.iter().filter(|c| **c).count(), 6, "the shown ones, the name apart");
        for (n, sp) in SPECS.iter().enumerate().skip(1) {
            assert_eq!(toggle_index(toggle_command(n)), Some(n), "{}", sp.id);
        }
        assert_eq!(toggle_index(toggle_command(0)), None);
        assert_eq!(toggle_index(CommandId(99)), None);
    }

    #[test]
    fn the_last_shown_column_cannot_be_hidden() {
        let mut cols = columns(UiLang::EN, &[]);
        for c in cols.iter_mut().skip(1) {
            c.visible = false;
        }
        let items = chooser_items(&cols, UiLang::EN);
        let all_off = items.iter().all(|m| matches!(m, MenuItem::Custom { enabled: true, checked: Some(false), .. }));
        assert!(all_off, "with only the name shown every entry can be switched on");
        cols[3].visible = true;
        cols[0].visible = false;
        let only = chooser_items(&cols, UiLang::EN);
        assert!(only.iter().any(|m| matches!(m, MenuItem::Custom { enabled: false, checked: Some(true), .. })));
    }
}
