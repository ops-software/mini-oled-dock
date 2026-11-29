//! The rows of the table: one RowEntry per visible line (section, group, process, the hardware row, a ghost), their
//! stable keys and the TableModel the kit draws them through (rows are never widgets). The types and the keys are
//! TF0's; the model's cells are filled by TA-T1a (T1.2).
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use oled_sys::i18n::S;
use oled_sysmon::fmt::{self, NumFmt, Tone, Unit};
use oled_sysmon::heat::HeatStep;
use oled_sysmon::ProcKey;
use oled_ui::art::{Art, ArtCache};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::IconRef;
use oled_ui::model::{
    Align, CellKind, CellOut, ColId, Column, FgRole, HeatStep as KitHeat, ListModel, RowKey, RowMotion, RowOut,
    SortDir, TableModel, TreeInfo,
};
use oled_ui::node::Text;
use oled_ui::text::Trim;
use oled_ui::theme::HcColors;
use oled_ui::tokens::{RES_CPU, RES_DISK, RES_MEM};
use oled_ui::{Glyph, Ink, UiLang};

use super::band::{level_name, Level};
use super::list::ROLE_GAP;
use crate::app::resolver::IconState;
use crate::model::group::{AppKey, IdentityId};
use crate::model::view::{ColumnId, Section};
use crate::strings::{k, t};

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Section(Section),
    Group(AppKey),
    Proc(ProcKey),
    Hardware,
    /// An ended process kept in place for a while; its key is its process's.
    Ghost(ProcKey),
}

/// A row's values; None until measured ("—").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowVals {
    pub cpu: Option<f32>,
    pub mem: Option<u64>,
    pub io: Option<f32>,
    pub pid: Option<u32>,
    /// CPU, Memory, I/O.
    pub heat: [HeatStep; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowEntry {
    pub key: RowKey,
    pub kind: RowKind,
    pub section: Option<Section>,
    /// The row it sorts under: a section row for groups, a group row for members, the parent process in Tree; None at
    /// top level and in List.
    pub parent: Option<RowKey>,
    pub depth: u16,
    pub vals: RowVals,
    pub out: RowOut,
    /// (dy, opacity), (0, 255) at rest; written in paint by TA-T2M.
    pub motion: Cell<(i16, u8)>,
    pub expandable: bool,
    pub expanded: bool,
}

impl RowEntry {
    /// Section and Hardware rows are anchors: order::apply never moves them.
    pub fn is_anchor(&self) -> bool {
        matches!(self.kind, RowKind::Section(_) | RowKind::Hardware)
    }
}

/// FNV-1a 64 of a tag byte and the fields' little-endian bytes.
fn fnv(tag: u8, fields: &[u64]) -> RowKey {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    eat(tag);
    for f in fields {
        for b in f.to_le_bytes() {
            eat(b);
        }
    }
    RowKey(h)
}

/// 1 + the section.
pub fn section_key(s: Section) -> RowKey {
    let n = match s {
        Section::Apps => 0,
        Section::Background => 1,
        Section::Windows => 2,
    };
    fnv(1, &[n])
}

/// 2 + the AppKey's discriminant and id.
pub fn group_key(a: AppKey) -> RowKey {
    match a {
        AppKey::App(id) => fnv(2, &[0, u64::from(id.0)]),
        AppKey::Exe(id) => fnv(2, &[1, u64::from(id.0)]),
        AppKey::Image(id) => fnv(2, &[2, u64::from(id.0)]),
        AppKey::Single(k) => fnv(2, &[3, u64::from(k.pid), k.created]),
    }
}

/// 3 + pid and create time; a ghost keeps its process's key.
pub fn proc_key(k: ProcKey) -> RowKey {
    fnv(3, &[u64::from(k.pid), k.created])
}

/// 4.
pub fn hardware_key() -> RowKey {
    fnv(4, &[])
}

/// The column ids of the table: the beta's five columns.
pub const COL_NAME: ColId = ColId(0);
pub const COL_CPU: ColId = ColId(1);
pub const COL_MEMORY: ColId = ColId(2);
pub const COL_IO: ColId = ColId(3);
pub const COL_PID: ColId = ColId(4);
pub const COL_STATUS: ColId = ColId(5);
/// The columns only the Details page has.
pub const COL_USER: ColId = ColId(6);
pub const COL_IMAGE: ColId = ColId(7);
pub const COL_PRIORITY: ColId = ColId(8);
pub const COL_THREADS: ColId = ColId(9);
pub const COL_HANDLES: ColId = ColId(10);
pub const COL_SESSION: ColId = ColId(11);
pub const COL_COMMAND_LINE: ColId = ColId(12);
pub const COL_PATH: ColId = ColId(13);

/// The table column of a model column; None for a column the beta does not draw.
pub fn col_id(c: ColumnId) -> Option<ColId> {
    match c {
        ColumnId::Name => Some(COL_NAME),
        ColumnId::Cpu => Some(COL_CPU),
        ColumnId::Memory => Some(COL_MEMORY),
        ColumnId::Io => Some(COL_IO),
        ColumnId::Pid => Some(COL_PID),
        ColumnId::Status => Some(COL_STATUS),
        ColumnId::User => Some(COL_USER),
        ColumnId::Image => Some(COL_IMAGE),
        ColumnId::Priority => Some(COL_PRIORITY),
        ColumnId::Threads => Some(COL_THREADS),
        ColumnId::Handles => Some(COL_HANDLES),
        ColumnId::Session => Some(COL_SESSION),
        ColumnId::CommandLine => Some(COL_COMMAND_LINE),
        ColumnId::Path => Some(COL_PATH),
        _ => None,
    }
}

/// The model column of a table column; None for the spacer.
pub fn column_of(id: ColId) -> Option<ColumnId> {
    match id {
        COL_NAME => Some(ColumnId::Name),
        COL_CPU => Some(ColumnId::Cpu),
        COL_MEMORY => Some(ColumnId::Memory),
        COL_IO => Some(ColumnId::Io),
        COL_PID => Some(ColumnId::Pid),
        COL_STATUS => Some(ColumnId::Status),
        COL_USER => Some(ColumnId::User),
        COL_IMAGE => Some(ColumnId::Image),
        COL_PRIORITY => Some(ColumnId::Priority),
        COL_THREADS => Some(ColumnId::Threads),
        COL_HANDLES => Some(ColumnId::Handles),
        COL_SESSION => Some(ColumnId::Session),
        COL_COMMAND_LINE => Some(ColumnId::CommandLine),
        COL_PATH => Some(ColumnId::Path),
        _ => None,
    }
}

/// The table's columns (Name, Status, CPU, Memory, I/O, and PID in List mode) with the titles and descriptions in
/// `lang`: the widths of the kit's list (Name flexible from 240, Status 124, CPU 92, Memory 116, I/O 100).
pub fn columns(lang: UiLang) -> Vec<Column> {
    columns_with(lang, false)
}

/// columns, with the PID column shown or hidden.
pub fn columns_with(lang: UiLang, show_pid: bool) -> Vec<Column> {
    let col = |id, title: Text, width, min, flex, align, desc: Option<Text>| Column {
        id,
        title,
        width,
        min,
        flex,
        align,
        sort: None,
        first_sort: if flex { SortDir::Asc } else { SortDir::Desc },
        visible: true,
        hideable: false,
        tip: desc,
    };
    let mut pid = col(COL_PID, t(lang, k::TASKS_COL_PID), 64, 48, false, Align::End, None);
    pid.visible = show_pid;
    vec![
        col(COL_NAME, t(lang, k::TASKS_COL_NAME), 240, 240, true, Align::Start, None),
        col(COL_STATUS, t(lang, k::TASKS_COL_STATUS), 124, 96, false, Align::Start, None),
        col(COL_CPU, t(lang, k::TASKS_COL_CPU), 92, 48, false, Align::Decimal, Some(t(lang, k::TASKS_COL_CPU_DESC))),
        col(
            COL_MEMORY,
            t(lang, k::TASKS_COL_MEMORY),
            116,
            48,
            false,
            Align::Decimal,
            Some(t(lang, k::TASKS_COL_MEMORY_DESC)),
        ),
        col(COL_IO, t(lang, k::TASKS_COL_IO), 100, 48, false, Align::Decimal, Some(t(lang, k::TASKS_COL_IO_DESC))),
        pid,
    ]
}

/// The step of the kit's heat in the column's hue: S0..S4 are 0..=4 (the first two are the figure's ink only, the
/// others a plate in the hue).
fn kit_heat(h: HeatStep) -> KitHeat {
    KitHeat(match h {
        HeatStep::S0 => 0,
        HeatStep::S1 => 1,
        HeatStep::S2 => 2,
        HeatStep::S3 => 3,
        HeatStep::S4 => 4,
    })
}

/// The hue of the CPU, Memory and I/O columns.
const HUES: [Ink; 3] = [
    Ink::solid(RES_CPU.0, RES_CPU.1, RES_CPU.2),
    Ink::solid(RES_MEM.0, RES_MEM.1, RES_MEM.2),
    Ink::solid(RES_DISK.0, RES_DISK.1, RES_DISK.2),
];

/// The icon refs of the model's own pieces of art; real icons are ICON_BASE plus their identity.
const ART_ORDER: [Art; 5] = [Art::ProcPending, Art::Program, Art::ProcWindows, Art::ProcService, Art::ProcHardware];
const ICON_BASE: u32 = 16;
/// The most real icons the model holds (a scroll through a long list; the visible rows ask again).
const MAX_MODEL_ICONS: usize = 600;

fn art_ref(a: Art) -> IconRef {
    IconRef(ART_ORDER.iter().position(|x| *x == a).unwrap_or(1) as u32)
}

/// What a row's icon is until the resolver says otherwise, and what it falls back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowIcon {
    /// The program's icon in the name book, when the row has one to ask for.
    pub identity: Option<IdentityId>,
    /// What the row shows when there is no icon.
    pub art: Art,
    /// The row's image is not known yet: the pending tile stays.
    pub pending: bool,
}

/// The text colour of a figure at a heat step (SPEC-tasks 5.3.4).
fn heat_fg(h: HeatStep) -> FgRole {
    match h {
        HeatStep::S0 => FgRole::Tertiary,
        HeatStep::S1 => FgRole::Secondary,
        HeatStep::S2 | HeatStep::S3 => FgRole::Primary,
        HeatStep::S4 => FgRole::Hot,
    }
}

/// CPU: "—" before the first rate, else one decimal.
pub fn cpu_cell(v: Option<f32>, nf: NumFmt) -> fmt::Cell {
    match v {
        None => fmt::Cell::unavailable(),
        Some(x) => {
            let mut c = fmt::Cell::EMPTY;
            fmt::percent(x, nf, &mut c);
            c
        }
    }
}

/// Memory: three significant digits and a unit.
pub fn mem_cell(v: Option<u64>, nf: NumFmt) -> fmt::Cell {
    match v {
        None => fmt::Cell::unavailable(),
        Some(x) => {
            let mut c = fmt::Cell::EMPTY;
            fmt::bytes(x, nf, &mut c);
            c
        }
    }
}

/// I/O: "—" before the first rate, zero draws nothing.
pub fn io_cell(v: Option<f32>, nf: NumFmt) -> fmt::Cell {
    match v {
        None => fmt::Cell::unavailable(),
        Some(x) => {
            let mut c = fmt::Cell::EMPTY;
            fmt::rate(if x.is_finite() && x > 0.0 { x as u64 } else { 0 }, nf, &mut c);
            c
        }
    }
}

/// One row's three metric cells, in column order.
pub fn metric_cells(v: &RowVals, nf: NumFmt) -> [fmt::Cell; 3] {
    [cpu_cell(v.cpu, nf), mem_cell(v.mem, nf), io_cell(v.io, nf)]
}

/// The row's signature: what a repaint of the row would change (the cells, the heat, the row look, the dim).
pub fn row_signature(e: &RowEntry, nf: NumFmt, dim: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |x: u64| {
        for b in x.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (i, c) in metric_cells(&e.vals, nf).iter().enumerate() {
        mix(c.signature());
        mix(e.vals.heat[i] as u64);
    }
    mix(e.vals.pid.map_or(u64::MAX, u64::from));
    let o = e.out;
    let flags = [o.section, o.ghost, o.busy, o.error, o.fresh, o.disabled, dim, e.expandable, e.expanded];
    mix(flags.iter().fold(0u64, |a, f| (a << 1) | u64::from(*f)));
    mix(u64::from(e.depth));
    h
}

/// What a row's name cell shows beyond its default label: the head of the label (empty: the default one, the image or
/// section name), the tertiary tail after it (a count, a friendly name, a pid) and the "Not responding" note. Written
/// by the build of the mode each frame; the model keeps the last published set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decor {
    pub head: String,
    pub tail: String,
    pub hung: bool,
}

/// What an action shows on a row (T3.8, written by actions::decorate every pass through View::set_act): a note in
/// the status slot, over "Not responding" and "Ended", and the inline action the kit shows on hover.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowAct {
    pub note: Option<(Text, FgRole)>,
    pub action: Option<oled_ui::model::RowAction>,
    /// This session put the process (or a member) in efficiency mode: the Status column says so.
    pub eco: bool,
}

/// The glyph of an inline action: the window or the task, by what the action does.
fn action_glyph(command: oled_ui::CommandId, label: &Text, lang: UiLang) -> Option<Glyph> {
    use super::commands::{CLOSE_OR_END, END_NOW};
    use oled_ui::verbs::Verb;
    match command {
        c if c == CLOSE_OR_END && *label == Verb::Close.label(lang) => Some(Glyph::CmdCloseWindow),
        c if c == CLOSE_OR_END || c == END_NOW => Some(Glyph::CmdEndTask),
        _ => None,
    }
}

/// A fact the process-facts reader may not have given yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fact {
    /// Asked and not answered yet (or not asked): the cell stays empty.
    #[default]
    Pending,
    /// Windows would not say: the cell shows a dash.
    Unknown,
    Is(Arc<str>),
}

impl Fact {
    fn weight(&self) -> u64 {
        match self {
            Fact::Pending => 0,
            Fact::Unknown => 1,
            Fact::Is(s) => 2 + s.len() as u64,
        }
    }
}

/// What a process row shows beyond the sample: the Details page's columns, the efficiency mode the reader found, and
/// the role of a member of an app. Written by details::extras every pass; the model keeps the last published set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    pub image: String,
    pub user: Fact,
    pub command_line: Fact,
    pub path: Option<Arc<str>>,
    pub level: Option<Level>,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    /// Efficiency mode as the reader last saw it; None: it has not said (the session's own book speaks).
    pub eco: Option<bool>,
    /// The role of a member of an app, a key of the app's strings.
    pub role: Option<S>,
}

impl Extra {
    /// What a repaint of the row would change.
    fn signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(self.image.len() as u64);
        mix(self.user.weight());
        mix(self.command_line.weight());
        mix(self.path.as_ref().map_or(0, |p| 1 + p.len() as u64));
        mix(match self.level {
            None => 0,
            Some(Level::Realtime) => 1,
            Some(Level::Set(c)) => 2 + c as u64,
        });
        mix(u64::from(self.threads));
        mix(u64::from(self.handles));
        mix(u64::from(self.session));
        mix(self.eco.map_or(0, |b| 1 + u64::from(b)));
        mix(self.role.map_or(0, |s| s.0));
        h
    }
}

/// The role a row's name carries after it: two spaces and the words, unless the label already has a tail.
fn role_tail(extra: Option<&Extra>, decor: Option<&Decor>, lang: UiLang) -> Option<String> {
    let role = extra?.role?;
    decor.is_none_or(|d| d.tail.is_empty()).then(|| format!("{ROLE_GAP}{}", t(lang, role)))
}

/// The signature of a row nobody asked for: a row that comes into the window compares as changed once.
const SIG_OUTSIDE: u64 = u64::MAX;

/// The value a column sorts by; None sorts last. The System Idle Process (pid 0) is the unused processor, not a
/// workload: it never sorts among the processes by a measure.
pub fn sort_value(r: &RowEntry, c: ColumnId) -> Option<f64> {
    let idle = matches!(r.kind, RowKind::Proc(k) | RowKind::Ghost(k) if k.pid == 0);
    match c {
        ColumnId::Cpu if !idle => r.vals.cpu.map(f64::from),
        ColumnId::Memory if !idle => r.vals.mem.map(|m| m as f64),
        ColumnId::Io if !idle => r.vals.io.map(f64::from),
        ColumnId::Pid => r.vals.pid.map(f64::from),
        _ => None,
    }
}

/// The table model: the published rows, their labels and an index by key.
pub struct TasksTable {
    pub rows: Vec<RowEntry>,
    index: HashMap<RowKey, usize>,
    generation: u64,
    names: Vec<String>,
    sigs: Vec<u64>,
    sigs_next: Vec<u64>,
    changed: Vec<usize>,
    nf: NumFmt,
    lang: UiLang,
    dim: bool,
    /// The labels were written in another language than `lang`: the next install writes them again.
    names_stale: bool,
    /// The labels and notes of the rows that have more than their image name.
    decor: HashMap<RowKey, Decor>,
    /// The notes and inline actions of the rows an action touched, and the inline actions of the rest.
    acts: HashMap<RowKey, RowAct>,
    /// How many cells were asked for (the tests read it: only the visible rows are formatted).
    cell_calls: Cell<u64>,
    /// How many row signatures were computed (each formats the row's three metric cells).
    sig_calls: u64,
    /// The icon each row on screen has (written by the resolver's asks).
    row_icons: HashMap<RowKey, RowIcon>,
    /// The icons the name book has, by identity (None: the program has none).
    icons: HashMap<u32, Option<IconBitmap>>,
    /// The tiles of ART_ORDER at the size `art_key` says, and the cache they come from.
    art_cache: ArtCache,
    art_tiles: Vec<IconBitmap>,
    art_key: (u32, bool),
    /// List mode: no row has an expander.
    flat: bool,
    /// The facts the Details columns, the Status column and the role words read.
    extras: HashMap<RowKey, Extra>,
    /// Which rows carry a role, and which: the labels are written again only when this changes.
    role_sig: u64,
    /// The command line shows as a column: a row's tooltip is its whole text.
    row_tips: bool,
}

impl Default for TasksTable {
    fn default() -> TasksTable {
        TasksTable {
            rows: Vec::new(),
            index: HashMap::new(),
            generation: 0,
            names: Vec::new(),
            sigs: Vec::new(),
            sigs_next: Vec::new(),
            changed: Vec::new(),
            nf: NumFmt::EN,
            lang: UiLang::EN,
            dim: false,
            names_stale: false,
            decor: HashMap::new(),
            acts: HashMap::new(),
            cell_calls: Cell::new(0),
            sig_calls: 0,
            row_icons: HashMap::new(),
            icons: HashMap::new(),
            art_cache: ArtCache::new(),
            art_tiles: Vec::new(),
            art_key: (0, false),
            flat: false,
            extras: HashMap::new(),
            role_sig: 0,
            row_tips: false,
        }
    }
}

impl TasksTable {
    /// The language and number format the cells are written in.
    pub fn configure(&mut self, lang: UiLang, nf: NumFmt) {
        self.names_stale |= self.lang != lang;
        self.lang = lang;
        self.nf = nf;
    }

    /// Swaps in the labels of the rows about to be installed (`next` gets the old set back, to be cleared and filled
    /// again). true when they differ from the published ones: the next install writes every label again.
    pub fn set_decor(&mut self, next: &mut HashMap<RowKey, Decor>) -> bool {
        if self.decor == *next {
            return false;
        }
        std::mem::swap(&mut self.decor, next);
        self.names_stale = true;
        true
    }

    /// Swaps in the notes and inline actions of the rows about to be installed, as set_decor; true when they differ
    /// (the next install lays the table out anew).
    pub fn set_acts(&mut self, next: &mut HashMap<RowKey, RowAct>) -> bool {
        if self.acts == *next {
            return false;
        }
        std::mem::swap(&mut self.acts, next);
        self.names_stale = true;
        true
    }

    /// Swaps in the facts of the rows about to be installed, as set_decor (`next` gets the old set back, to be cleared
    /// and filled again). true when they differ. The labels are written again only when a role changed; a row whose
    /// facts changed repaints through its signature.
    pub fn set_extras(&mut self, next: &mut HashMap<RowKey, Extra>) -> bool {
        if self.extras == *next {
            return false;
        }
        let role_sig = next.iter().fold(0u64, |a, (k, x)| a ^ x.role.map_or(0, |s| s.0.wrapping_mul(k.0 | 1)));
        std::mem::swap(&mut self.extras, next);
        if std::mem::replace(&mut self.role_sig, role_sig) != role_sig {
            self.names_stale = true;
        }
        true
    }

    /// Whether a row's tooltip is its whole command line (the page shows that column: a cell cuts it in the middle).
    pub fn set_row_tips(&mut self, on: bool) {
        self.row_tips = on;
    }

    /// The facts of a row, when it has any.
    pub fn extra(&self, key: RowKey) -> Option<&Extra> {
        self.extras.get(&key)
    }

    /// The text of every value cell dims to FG_SECONDARY while a snapshot fails; true when this changed it.
    pub fn set_dim(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.dim, on) != on
    }

    /// The size (device px) and look of the placeholder tiles. The cache is cleared when either changes (DPI,
    /// high contrast); true when they did.
    pub fn set_art(&mut self, device_px: u32, hc: Option<HcColors>) -> bool {
        let key = (device_px, hc.is_some());
        if key == self.art_key && !self.art_tiles.is_empty() {
            return false;
        }
        self.art_cache.clear();
        self.art_tiles = ART_ORDER.iter().map(|a| self.art_cache.get(*a, device_px, hc.as_ref()).clone()).collect();
        self.art_key = key;
        true
    }

    /// List mode has no expanders (and so no room for them).
    pub fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
    }

    /// What the row of `key` shows until the name book answers; true when that changed.
    pub fn set_row_icon(&mut self, key: RowKey, icon: RowIcon) -> bool {
        self.row_icons.insert(key, icon) != Some(icon)
    }

    /// Takes in the name book's word on an icon: the bitmap, none (the program has none), or still pending. true when
    /// that changed what a row shows.
    pub fn note_icon(&mut self, id: IdentityId, state: IconState, bitmap: Option<&IconBitmap>) -> bool {
        match (state, bitmap) {
            (IconState::Ready, Some(b)) => {
                if self.icons.len() >= MAX_MODEL_ICONS {
                    self.icons.clear();
                }
                self.icons.insert(id.0, Some(b.clone())).as_ref().and_then(Option::as_ref) != Some(b)
            }
            (IconState::None, _) => self.icons.insert(id.0, None) != Some(None),
            _ => self.icons.remove(&id.0).is_some(),
        }
    }

    /// Forgets the rows' icons (the rows that scrolled away ask again).
    pub fn forget_row_icons(&mut self, keep: &dyn Fn(RowKey) -> bool) {
        self.row_icons.retain(|k, _| keep(*k));
    }

    /// The icon of a row: the program's own, else the placeholder its kind has; the pending tile before the row has been
    /// asked for.
    pub(crate) fn icon_ref(&self, e: &RowEntry) -> Option<IconRef> {
        match e.kind {
            RowKind::Section(_) => None,
            RowKind::Hardware => Some(art_ref(Art::ProcHardware)),
            _ => Some(match self.row_icons.get(&e.key) {
                None => art_ref(Art::ProcPending),
                Some(ri) if ri.pending => art_ref(Art::ProcPending),
                Some(ri) => match ri.identity.map(|id| self.icons.get(&id.0)) {
                    Some(Some(Some(_))) => IconRef(ICON_BASE + ri.identity.map_or(0, |i| i.0)),
                    Some(None) => art_ref(Art::ProcPending),
                    _ => art_ref(ri.art),
                },
            }),
        }
    }

    pub fn number_format(&self) -> NumFmt {
        self.nf
    }

    /// The cells asked for since the model was made.
    pub fn cell_calls(&self) -> u64 {
        self.cell_calls.get()
    }

    /// The row signatures computed since the model was made (three formatted cells each).
    pub fn signature_calls(&self) -> u64 {
        self.sig_calls
    }

    /// The rows that changed in the last install (empty after a structure change: every row is new).
    pub fn changed_rows(&self) -> &[usize] {
        &self.changed
    }

    /// Takes `rows` (the caller keeps the old rows' storage), writes each row's label with `name_of` when the keys or
    /// their order changed (or the language did), and compares the signature of each row of `window` (the rows on
    /// screen) with the one it had; a row outside the window keeps a sentinel, so it counts as changed once, when it
    /// scrolls in. Returns true when the keys or their order changed, or the labels were written again (the language
    /// changed): the table lays out anew. The generation moves whenever anything visible
    /// changed.
    pub fn install(
        &mut self,
        rows: &mut Vec<RowEntry>,
        window: Range<usize>,
        name_of: &mut dyn FnMut(&RowEntry, &mut String),
    ) -> bool {
        let same = self.rows.len() == rows.len() && self.rows.iter().zip(rows.iter()).all(|(a, b)| a.key == b.key);
        let (nf, dim) = (self.nf, self.dim);
        self.sigs_next.clear();
        for (i, e) in rows.iter().enumerate() {
            if window.contains(&i) {
                self.sig_calls += 1;
                let icon = self.icon_ref(e).map_or(0, |i| u64::from(i.0) + 1);
                let extra = self.extras.get(&e.key).map_or(0, Extra::signature);
                self.sigs_next
                    .push(row_signature(e, nf, dim) ^ icon.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ extra.rotate_left(17));
            } else {
                self.sigs_next.push(SIG_OUTSIDE);
            }
        }
        self.changed.clear();
        if same && self.sigs.len() == self.sigs_next.len() {
            for (i, (a, b)) in self.sigs.iter().zip(&self.sigs_next).enumerate() {
                if a != b {
                    self.changed.push(i);
                }
            }
        }
        std::mem::swap(&mut self.rows, rows);
        std::mem::swap(&mut self.sigs, &mut self.sigs_next);
        let rename = !same || std::mem::take(&mut self.names_stale);
        if !same {
            self.index.clear();
            self.index.extend(self.rows.iter().enumerate().map(|(i, r)| (r.key, i)));
        }
        if rename {
            self.names.resize_with(self.rows.len(), String::new);
            for (e, s) in self.rows.iter().zip(self.names.iter_mut()) {
                s.clear();
                match self.decor.get(&e.key) {
                    Some(d) if !d.head.is_empty() => s.push_str(&d.head),
                    _ => name_of(e, s),
                }
                // A section's count is drawn apart from its name.
                if let (Some(d), false) = (self.decor.get(&e.key), e.out.section) {
                    s.push_str(&d.tail);
                }
                if !e.out.section {
                    if let Some(role) = role_tail(self.extras.get(&e.key), self.decor.get(&e.key), self.lang) {
                        s.push_str(&role);
                    }
                }
            }
        }
        if rename || !self.changed.is_empty() {
            self.generation += 1;
        }
        rename
    }

    /// The plain name of a row, as its first cell shows it.
    pub fn name(&self, row: usize) -> &str {
        self.names.get(row).map_or("", String::as_str)
    }

    /// The row's label for a screen reader: "{name}, CPU 12.0 %, memory 3.10 GB, I/O 1.50 MB/s" ("not measured yet"
    /// for a figure that has none), and for a section its title, its number of items and its state.
    fn spoken(&self, row: usize) -> String {
        let name = self.name(row);
        let Some(e) = self.rows.get(row) else { return name.to_string() };
        let lang = self.lang;
        if let RowKind::Section(s) = e.kind {
            let title = t(
                lang,
                match s {
                    Section::Apps => k::TASKS_SECTION_APPS,
                    Section::Background => k::TASKS_SECTION_BACKGROUND,
                    Section::Windows => k::TASKS_SECTION_WINDOWS,
                },
            );
            let n = self.decor.get(&e.key).map_or("", |d| d.tail.trim().trim_matches(|c| c == '(' || c == ')'));
            let state = t(lang, if e.expanded { k::TASKS_A11Y_EXPANDED } else { k::TASKS_A11Y_COLLAPSED });
            return oled_sys::i18n::subst(
                &t(lang, k::TASKS_A11Y_SECTION),
                &[("section", title.as_ref()), ("n", n), ("state", state.as_ref())],
            );
        }
        let say = |c: &fmt::Cell, percent: bool| -> String {
            if c.text() == "\u{2014}" {
                return t(lang, k::TASKS_A11Y_UNMEASURED).into_owned();
            }
            let mut s = if c.is_empty() { "0".to_string() } else { c.text().to_string() };
            if c.unit() != Unit::None {
                s.push(' ');
                s.push_str(c.unit().as_str());
            }
            if percent {
                s.push_str(" %");
            }
            s
        };
        let cells = metric_cells(&e.vals, self.nf);
        if e.kind == RowKind::Hardware {
            return oled_sys::i18n::subst(
                &t(lang, k::TASKS_A11Y_ROW_CPU),
                &[("name", name), ("cpu", &say(&cells[0], true))],
            );
        }
        oled_sys::i18n::subst(
            &t(lang, k::TASKS_A11Y_ROW),
            &[
                ("name", name),
                ("cpu", &say(&cells[0], true)),
                ("mem", &say(&cells[1], false)),
                ("io", &say(&cells[2], false)),
            ],
        )
    }

    /// Efficiency mode: the reader's word when it has said one, else this session's book.
    fn eco_of(&self, e: &RowEntry) -> bool {
        match self.extras.get(&e.key).and_then(|x| x.eco) {
            Some(on) => on,
            None => self.acts.get(&e.key).is_some_and(|a| a.eco),
        }
    }

    /// A text cell: Body, `fg`, the tooltip the full text when the cell may cut it.
    fn text_cell(out: &mut CellOut, s: &str, fg: FgRole, trim: Trim) {
        out.set_text(CellKind::Text, s);
        out.fg = fg;
        out.trim = trim;
    }

    /// A fact of the reader: its text, a dash when Windows would not say, nothing while it is on its way.
    fn fact_cell(out: &mut CellOut, f: &Fact, trim: Trim) {
        match f {
            Fact::Pending => {}
            Fact::Unknown => Self::text_cell(out, "\u{2014}", FgRole::Tertiary, Trim::None),
            Fact::Is(s) => Self::text_cell(out, s, FgRole::Primary, trim),
        }
    }

    /// The Details page's own columns.
    fn detail_cell(&self, e: &RowEntry, col: ColId, out: &mut CellOut) {
        let Some(x) = self.extras.get(&e.key) else { return };
        if !matches!(e.kind, RowKind::Proc(_)) {
            return;
        }
        let number = |out: &mut CellOut, n: u32| {
            out.set_text(CellKind::Num, &n.to_string());
            out.align = Align::End;
            out.fg = FgRole::Secondary;
        };
        match col {
            COL_USER => Self::fact_cell(out, &x.user, Trim::End),
            COL_IMAGE => Self::text_cell(out, &x.image, FgRole::Secondary, Trim::End),
            COL_PRIORITY => {
                if let Some(l) = x.level {
                    Self::text_cell(out, &level_name(l, self.lang), FgRole::Secondary, Trim::End);
                }
            }
            COL_THREADS => number(out, x.threads),
            COL_HANDLES => number(out, x.handles),
            COL_SESSION => number(out, x.session),
            COL_COMMAND_LINE => Self::fact_cell(out, &x.command_line, Trim::Middle { tail: 24 }),
            COL_PATH => match &x.path {
                Some(p) => Self::text_cell(out, p, FgRole::Secondary, Trim::Middle { tail: 24 }),
                None => Self::text_cell(out, "\u{2014}", FgRole::Tertiary, Trim::None),
            },
            _ => {}
        }
        if self.dim && out.fg != FgRole::Tertiary {
            out.fg = FgRole::Secondary;
        }
    }

    /// Writes the three metric cells of `e` for column `col`.
    fn metric(&self, e: &RowEntry, which: usize, out: &mut CellOut) {
        // The hardware row has the interrupt and driver time only: no memory, no I/O.
        if e.kind == RowKind::Hardware && which != 0 {
            return;
        }
        let cell = metric_cells(&e.vals, self.nf)[which];
        let kind = match which {
            0 => CellKind::Percent,
            1 => CellKind::Bytes,
            _ => CellKind::Num,
        };
        out.align = Align::Decimal;
        out.kind = kind;
        if cell.text() == "\u{2014}" {
            out.set_text(kind, cell.text());
            out.fg = FgRole::Tertiary;
            out.tip = Some(t(self.lang, k::TASKS_UNAVAILABLE_WAIT));
            return;
        }
        let unit = cell.unit();
        out.set_text(kind, cell.text());
        if unit != Unit::None {
            out.text.push(' ');
            let start = out.text.len() as u32;
            out.text.push_str(unit.as_str());
            let end = out.text.len() as u32;
            // The unit sits in its own cell in FG_TERTIARY (the digit atlas draws the tail in the unit ink as well).
            out.push_span(start, end, FgRole::Tertiary);
        }
        let step = e.vals.heat[which];
        // Section and hardware rows are totals, not workloads: no plate.
        out.heat_hue = Some(HUES[which]);
        out.heat = (!e.out.section && e.kind != RowKind::Hardware).then(|| kit_heat(step));
        let ink = if cell.tone() == Tone::Tertiary { FgRole::Tertiary } else { heat_fg(step) };
        // Dimmed text is capped, never lifted: tertiary stays tertiary, every brighter ink becomes secondary.
        out.fg = if self.dim && ink != FgRole::Tertiary { FgRole::Secondary } else { ink };
        // An ended row keeps its last values, quiet: no heat, the disabled ink.
        if matches!(e.kind, RowKind::Ghost(_)) {
            out.heat = None;
            out.fg = FgRole::Disabled;
        }
    }
}

impl ListModel for TasksTable {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, row: usize) -> RowKey {
        self.rows.get(row).map_or(RowKey(0), |r| r.key)
    }

    fn row_of(&self, key: RowKey) -> Option<usize> {
        self.index.get(&key).copied()
    }

    /// What a screen reader says (T5.7): the name and the figures, or a section's state. It starts with the name, so
    /// type-ahead still finds a row by it; `name` is the plain name.
    fn label(&self, row: usize) -> Cow<'_, str> {
        Cow::Owned(self.spoken(row))
    }

    fn generation(&self) -> u64 {
        self.generation
    }
}

impl TableModel for TasksTable {
    fn cell(&self, row: usize, col: ColId, out: &mut CellOut) {
        out.clear();
        self.cell_calls.set(self.cell_calls.get() + 1);
        let Some(e) = self.rows.get(row) else { return };
        match col {
            COL_NAME => {
                out.set_text(CellKind::Text, self.names.get(row).map_or("", String::as_str));
                out.role = oled_ui::theme::TypeRole::Body;
                out.icon = self.icon_ref(e);
                out.fg = if matches!(e.kind, RowKind::Ghost(_)) {
                    FgRole::Disabled
                } else if self.dim {
                    FgRole::Secondary
                } else {
                    FgRole::Primary
                };
                if let Some(d) = self.decor.get(&e.key) {
                    let end = out.text.len() as u32;
                    if e.out.section {
                        // The count: Caption, Ink 3, after the name.
                        let n = d.tail.trim().trim_matches(|c| c == '(' || c == ')');
                        if !n.is_empty() {
                            out.note = Some((Text::Owned(n.to_string()), FgRole::Tertiary));
                        }
                    } else if !d.tail.is_empty() && d.tail.len() < out.text.len() {
                        out.push_span(end - d.tail.len() as u32, end, FgRole::Tertiary);
                    }
                }
                // A member's role: the words after the name, Ink 3.
                if !e.out.section {
                    if let Some(role) = role_tail(self.extras.get(&e.key), self.decor.get(&e.key), self.lang) {
                        let end = out.text.len() as u32;
                        if role.len() < out.text.len() {
                            out.push_span(end - role.len() as u32, end, FgRole::Tertiary);
                        }
                    }
                }
                // An ended row says so, whatever its label said while it ran.
                if matches!(e.kind, RowKind::Ghost(_)) {
                    out.note = Some((t(self.lang, k::TASKS_ROW_ENDED), FgRole::Disabled));
                }
                // What an action says of the row, and its inline action.
                if let Some(a) = self.acts.get(&e.key) {
                    if a.note.is_some() {
                        out.note.clone_from(&a.note);
                    }
                    out.action.clone_from(&a.action);
                    out.action_glyph = a.action.as_ref().and_then(|x| action_glyph(x.command, &x.label, self.lang));
                }
            }
            COL_STATUS => {
                // "Not responding": the attention dot and the word. An ended row says so in the name cell's slot.
                if self.decor.get(&e.key).is_some_and(|d| d.hung) && !matches!(e.kind, RowKind::Ghost(_)) {
                    out.set_text(CellKind::Text, &t(self.lang, k::TASKS_ROW_NOT_RESPONDING));
                    out.role = oled_ui::theme::TypeRole::Caption;
                    out.fg = FgRole::Attention;
                    out.lead_dot = Some(FgRole::Attention);
                } else if self.eco_of(e) && !matches!(e.kind, RowKind::Ghost(_)) {
                    // Efficiency mode: Caption, Ink 3.
                    out.set_text(CellKind::Text, &t(self.lang, k::TASKS_ROW_EFFICIENCY));
                    out.role = oled_ui::theme::TypeRole::Caption;
                    out.fg = FgRole::Tertiary;
                    out.lead_glyph = Some(oled_ui::glyph::Glyph::CmdEfficiency);
                }
            }
            COL_CPU => self.metric(e, 0, out),
            COL_MEMORY => self.metric(e, 1, out),
            COL_IO => self.metric(e, 2, out),
            COL_USER | COL_IMAGE | COL_PRIORITY | COL_THREADS | COL_HANDLES | COL_SESSION | COL_COMMAND_LINE
            | COL_PATH => self.detail_cell(e, col, out),
            COL_PID => {
                if let Some(pid) = e.vals.pid {
                    out.set_text(CellKind::Num, &pid.to_string());
                    out.align = Align::End;
                    out.fg = FgRole::Secondary;
                }
            }
            _ => {}
        }
    }

    fn row(&self, row: usize, out: &mut RowOut) {
        if let Some(e) = self.rows.get(row) {
            *out = e.out;
        }
    }

    fn icon(&self, icon: IconRef, _px: i32) -> Option<&IconBitmap> {
        match icon.0.checked_sub(ICON_BASE) {
            Some(id) => self.icons.get(&id).and_then(Option::as_ref),
            None => self.art_tiles.get(icon.0 as usize),
        }
    }

    fn tree(&self, row: usize) -> Option<TreeInfo> {
        let e = self.rows.get(row)?;
        // Grouped and Tree keep the room of the expander on every row, so the icons line up; List is flat.
        (!self.flat || e.depth > 0 || e.expandable).then_some(TreeInfo {
            depth: e.depth,
            expandable: e.expandable,
            expanded: e.expanded,
        })
    }

    fn motion(&self, row: usize) -> RowMotion {
        self.rows.get(row).map_or(RowMotion::NONE, |e| RowMotion { dy: e.motion.get().0, opacity: e.motion.get().1 })
    }

    fn row_tip(&self, row: usize) -> Option<Text> {
        if !self.row_tips {
            return None;
        }
        match &self.extras.get(&self.rows.get(row)?.key)?.command_line {
            Fact::Is(s) => Some(Text::Owned(s.to_string())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::group::{ExeId, IdentityId, ImageId};

    fn proc(pid: u32, cpu: Option<f32>, mem: u64, io: Option<f32>) -> RowEntry {
        let key = ProcKey { pid, created: 1 };
        RowEntry {
            key: proc_key(key),
            kind: RowKind::Proc(key),
            section: None,
            parent: None,
            depth: 0,
            vals: RowVals { cpu, mem: Some(mem), io, pid: Some(pid), heat: [HeatStep::S0; 3] },
            out: RowOut::default(),
            motion: Cell::new((0, 255)),
            expandable: false,
            expanded: false,
        }
    }

    fn install(t: &mut TasksTable, mut rows: Vec<RowEntry>) -> bool {
        let all = 0..rows.len();
        t.install(&mut rows, all, &mut |e, out| out.push_str(&format!("p{}", e.key.0 % 1000)))
    }

    fn text(t: &TasksTable, row: usize, col: ColId) -> (String, FgRole) {
        let mut out = CellOut::default();
        t.cell(row, col, &mut out);
        (out.text.clone(), out.fg)
    }

    #[test]
    fn cell_formats() {
        let mut t = TasksTable::default();
        let rows = vec![
            proc(1, Some(12.04), 3_328_180_224, Some(0.0)),
            proc(2, Some(0.0), 612 << 20, Some(1.5 * 1_048_576.0)),
            proc(3, Some(0.03), 1 << 20, None),
            proc(4, Some(100.0), 5 << 10, Some(64.0 * 1024.0)),
        ];
        install(&mut t, rows);
        assert_eq!(text(&t, 0, COL_CPU).0, "12.0");
        assert_eq!(text(&t, 1, COL_CPU).0, "", "an exact zero draws nothing");
        assert_eq!(
            text(&t, 2, COL_CPU),
            ("0.0".to_string(), FgRole::Tertiary),
            "a trace of CPU is \"0.0\" in tertiary"
        );
        assert_eq!(text(&t, 3, COL_CPU).0, "100");
        let mut out = CellOut::default();
        t.cell(0, COL_MEMORY, &mut out);
        assert_eq!(out.text, "3.10 GB");
        assert_eq!((out.spans[0].start, out.spans[0].end, out.spans[0].fg), (5, 7, FgRole::Tertiary));
        assert_eq!(out.n_spans, 1, "the unit is the one span");
        assert_eq!(text(&t, 0, COL_IO).0, "", "zero I/O draws nothing");
        assert_eq!(text(&t, 1, COL_IO).0, "1.50 MB/s");
        assert_eq!(text(&t, 3, COL_IO).0, "64.0 KB/s");
        assert_eq!(text(&t, 2, COL_IO).0, "\u{2014}", "no rate yet: the dash");
        // Italian: the decimal comma.
        t.configure(UiLang::IT, NumFmt::IT);
        assert_eq!(text(&t, 0, COL_MEMORY).0, "3,10 GB");
        assert_eq!(text(&t, 0, COL_CPU).0, "12,0");
    }

    #[test]
    fn dim_caps_the_ink_and_never_lifts_it() {
        let mut t = TasksTable::default();
        let mut hot = proc(1, Some(30.0), 1 << 30, Some(1.0));
        hot.vals.heat = [HeatStep::S4, HeatStep::S2, HeatStep::S0];
        let calm = proc(2, Some(1.0), 1 << 30, Some(1.0));
        install(&mut t, vec![hot, calm]);
        assert_eq!(text(&t, 1, COL_CPU).1, FgRole::Tertiary, "S0 figure at rest");
        assert_eq!(text(&t, 0, COL_CPU).1, FgRole::Hot);
        assert_eq!(text(&t, 0, COL_MEMORY).1, FgRole::Primary);
        t.set_dim(true);
        assert_eq!(text(&t, 1, COL_CPU).1, FgRole::Tertiary, "a tertiary figure stays tertiary while dimmed");
        assert_eq!(text(&t, 1, COL_MEMORY).1, FgRole::Tertiary);
        assert_eq!(text(&t, 0, COL_MEMORY).1, FgRole::Secondary, "a primary figure becomes secondary");
        assert_eq!(text(&t, 0, COL_CPU).1, FgRole::Secondary, "and a hot one");
    }

    #[test]
    fn only_the_window_is_signed() {
        let mut t = TasksTable::default();
        let rows = || (0..300).map(|i| proc(10 + i, Some(1.0 + i as f32), 50 << 20, Some(0.0))).collect::<Vec<_>>();
        let go = |t: &mut TasksTable, w: Range<usize>, mut r: Vec<RowEntry>| {
            t.install(&mut r, w, &mut |_, out| out.push('x'))
        };
        go(&mut t, 0..12, rows());
        assert_eq!(t.signature_calls(), 12, "twelve rows on screen, twelve signatures");
        let mut r = rows();
        r[3].vals.cpu = Some(99.0);
        r[200].vals.cpu = Some(99.0);
        go(&mut t, 0..12, r);
        assert_eq!(t.signature_calls(), 24);
        assert_eq!(t.changed_rows(), [3], "a change below the window is not looked at");
        // Scrolled to row 200: it comes in as changed once, then it is quiet.
        go(&mut t, 195..207, rows());
        assert!(t.changed_rows().contains(&200));
        go(&mut t, 195..207, rows());
        assert!(t.changed_rows().is_empty());
    }

    #[test]
    fn a_new_language_writes_the_labels_again() {
        let mut t = TasksTable::default();
        let words = |lang: UiLang, t: &mut TasksTable| {
            let mut rows = vec![proc(1, Some(1.0), 1 << 20, None)];
            let n = rows.len();
            t.install(&mut rows, 0..n, &mut |_, out| out.push_str(if lang.italian { "ciao" } else { "hello" }))
        };
        assert!(words(UiLang::EN, &mut t));
        assert_eq!(t.name(0), "hello");
        assert!(!words(UiLang::EN, &mut t), "nothing changed");
        t.configure(UiLang::IT, NumFmt::IT);
        assert!(words(UiLang::IT, &mut t), "a language switch lays the table out again");
        assert_eq!(t.name(0), "ciao");
        assert!(!words(UiLang::IT, &mut t));
    }

    #[test]
    fn the_label_says_the_name_and_the_figures() {
        let mut t = TasksTable::default();
        let rows = vec![proc(1, Some(12.04), 3_328_180_224, Some(1.5 * 1_048_576.0)), proc(2, None, 1 << 20, None)];
        install(&mut t, rows);
        let (n0, n1) = (t.name(0).to_string(), t.name(1).to_string());
        assert_eq!(t.label(0), format!("{n0}, CPU 12.0 %, memory 3.10 GB, I/O 1.50 MB/s"));
        assert_eq!(t.label(1), format!("{n1}, CPU not measured yet, memory 1.00 MB, I/O not measured yet"));
        t.configure(UiLang::IT, NumFmt::IT);
        assert_eq!(t.label(0), format!("{n0}, CPU 12,0 %, memoria 3,10 GB, I/O 1,50 MB/s"));
    }

    #[test]
    fn the_idle_process_sorts_last_by_every_measure() {
        let idle = ProcKey { pid: 0, created: 0 };
        let mut e = proc(0, Some(94.0), 0, Some(5.0));
        e.kind = RowKind::Proc(idle);
        let p = proc(7, Some(0.5), 1 << 20, Some(1.0));
        for c in [ColumnId::Cpu, ColumnId::Memory, ColumnId::Io] {
            assert_eq!(sort_value(&e, c), None);
            assert!(sort_value(&p, c).is_some());
        }
        assert_eq!(sort_value(&e, ColumnId::Pid), Some(0.0));
    }

    #[test]
    fn the_readers_word_on_efficiency_beats_the_sessions_book() {
        let mut t = TasksTable::default();
        install(&mut t, vec![proc(1, Some(1.0), 1 << 20, None), proc(2, Some(1.0), 1 << 20, None)]);
        let (a, b) = (t.rows[0].key, t.rows[1].key);
        let mut acts = HashMap::from([(a, RowAct { eco: true, ..RowAct::default() })]);
        t.set_acts(&mut acts);
        assert_eq!(text(&t, 0, COL_STATUS).0, "Efficiency", "the book alone says it");
        let mut extras = HashMap::from([
            (a, Extra { eco: Some(false), ..Extra::default() }),
            (b, Extra { eco: Some(true), ..Extra::default() }),
        ]);
        assert!(t.set_extras(&mut extras));
        assert_eq!(text(&t, 0, COL_STATUS).0, "", "the reader says it is off now");
        assert_eq!(text(&t, 1, COL_STATUS).0, "Efficiency", "and on for a process the book never saw");
    }

    #[test]
    fn the_efficiency_status_has_its_leaf() {
        let mut t = TasksTable::default();
        install(&mut t, vec![proc(1, Some(1.0), 1 << 20, None), proc(2, Some(1.0), 1 << 20, None)]);
        let a = t.rows[0].key;
        let mut acts = HashMap::from([(a, RowAct { eco: true, ..RowAct::default() })]);
        t.set_acts(&mut acts);
        let leaf = |row: usize| {
            let mut out = CellOut::default();
            t.cell(row, COL_STATUS, &mut out);
            out.lead_glyph
        };
        assert_eq!(leaf(0), Some(oled_ui::glyph::Glyph::CmdEfficiency));
        assert_eq!(leaf(1), None, "no leaf on a row that is not in the mode");
    }

    #[test]
    fn a_role_follows_the_name_and_never_a_label_that_has_a_tail() {
        let mut t = TasksTable::default();
        let rows = vec![proc(1, Some(1.0), 1 << 20, None), proc(2, Some(1.0), 1 << 20, None)];
        install(&mut t, rows);
        let (a, b) = (t.rows[0].key, t.rows[1].key);
        let mut decor =
            HashMap::from([(b, Decor { head: "host".into(), tail: "  Local Service Host".into(), hung: false })]);
        t.set_decor(&mut decor);
        let role = |s: S| Extra { role: Some(s), ..Extra::default() };
        let mut extras = HashMap::from([(a, role(k::TASKS_ROLE_RENDERER)), (b, role(k::TASKS_ROLE_UTILITY))]);
        assert!(t.set_extras(&mut extras));
        let mut rows = t.rows.clone();
        let n = rows.len();
        t.install(&mut rows, 0..n, &mut |_, out| out.push_str("app"));
        assert_eq!(t.name(0), "app  web pages");
        assert_eq!(t.name(1), "host  Local Service Host", "a service host keeps its own words");
        let mut out = CellOut::default();
        t.cell(0, COL_NAME, &mut out);
        assert_eq!((out.n_spans, out.spans[0].start, out.spans[0].fg), (1, 3, FgRole::Tertiary), "the role is Ink 3");
    }

    #[test]
    fn the_details_cells_say_what_they_know() {
        let mut t = TasksTable::default();
        install(&mut t, vec![proc(1, Some(1.0), 1 << 20, None)]);
        let a = t.rows[0].key;
        let mut extras = HashMap::from([(
            a,
            Extra {
                image: "quill.exe".into(),
                user: Fact::Unknown,
                command_line: Fact::Pending,
                level: Some(Level::Realtime),
                threads: 7,
                ..Extra::default()
            },
        )]);
        t.set_extras(&mut extras);
        assert_eq!(text(&t, 0, COL_USER), ("\u{2014}".to_string(), FgRole::Tertiary));
        assert_eq!(text(&t, 0, COL_COMMAND_LINE).0, "", "on its way: empty");
        assert_eq!(text(&t, 0, COL_PRIORITY).0, "Realtime");
        assert_eq!(text(&t, 0, COL_THREADS).0, "7");
        assert_eq!(text(&t, 0, COL_PATH), ("\u{2014}".to_string(), FgRole::Tertiary), "no path: a dash");
        assert_eq!(text(&t, 0, COL_IMAGE).0, "quill.exe");
    }

    #[test]
    fn heat_sets_the_plate_and_the_ink() {
        let mut t = TasksTable::default();
        let mut hot = proc(1, Some(30.0), 1 << 30, Some(1.0));
        hot.vals.heat = [HeatStep::S4, HeatStep::S2, HeatStep::S0];
        install(&mut t, vec![hot]);
        let mut out = CellOut::default();
        t.cell(0, COL_CPU, &mut out);
        assert_eq!((out.heat, out.fg), (Some(KitHeat(4)), FgRole::Hot));
        t.cell(0, COL_MEMORY, &mut out);
        assert_eq!((out.heat, out.fg), (Some(KitHeat(2)), FgRole::Primary));
        t.cell(0, COL_IO, &mut out);
        assert_eq!((out.heat, out.fg), (Some(KitHeat(0)), FgRole::Tertiary));
        assert_eq!(out.heat_hue, Some(HUES[2]), "the I/O column's hue");
        t.cell(0, COL_CPU, &mut out);
        assert_eq!(out.heat_hue, Some(HUES[0]), "the CPU column's hue");
    }

    #[test]
    fn unchanged_tick_damages_nothing() {
        let mut t = TasksTable::default();
        let rows = || (0..5).map(|i| proc(10 + i, Some(1.0 + i as f32), 50 << 20, Some(0.0))).collect::<Vec<_>>();
        assert!(install(&mut t, rows()), "the first install is a structure change");
        let generation = t.generation();
        assert!(!install(&mut t, rows()), "the same rows: no structure change");
        assert!(t.changed_rows().is_empty(), "no row repaints");
        assert_eq!(t.generation(), generation, "and the generation stays");
    }

    #[test]
    fn one_changed_value_damages_one_row() {
        let mut t = TasksTable::default();
        let mut rows: Vec<RowEntry> = (0..5).map(|i| proc(10 + i, Some(1.0), 50 << 20, Some(0.0))).collect();
        install(&mut t, rows.clone());
        let generation = t.generation();
        rows[3].vals.cpu = Some(2.5);
        assert!(!install(&mut t, rows.clone()));
        assert_eq!(t.changed_rows(), [3]);
        assert_eq!(t.generation(), generation + 1);
        // A heat step alone repaints the row too.
        rows[1].vals.heat[0] = HeatStep::S1;
        install(&mut t, rows.clone());
        assert_eq!(t.changed_rows(), [1]);
        // A reorder is a structure change.
        rows.swap(0, 4);
        assert!(install(&mut t, rows));
        assert_eq!(t.row_of(proc_key(ProcKey { pid: 14, created: 1 })), Some(0));
    }

    #[test]
    fn keys_differ_by_kind_and_fields() {
        let p = ProcKey { pid: 7, created: 9 };
        let keys = [
            section_key(Section::Apps),
            section_key(Section::Background),
            section_key(Section::Windows),
            group_key(AppKey::App(IdentityId(1))),
            group_key(AppKey::Exe(ExeId(1))),
            group_key(AppKey::Image(ImageId(1))),
            group_key(AppKey::Single(p)),
            proc_key(p),
            proc_key(ProcKey { pid: 7, created: 10 }),
            hardware_key(),
        ];
        let set: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(set.len(), keys.len());
        assert_eq!(proc_key(p), proc_key(ProcKey { pid: 7, created: 9 }), "stable");
        assert_eq!(hardware_key(), fnv(4, &[]));
    }
}
